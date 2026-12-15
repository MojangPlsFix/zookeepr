//! FakeCore (TEST-PLAN §2.3): feeds a scenario's fixture state into the real `RootView`.
//!
//! What a real core can hold is held by a REAL one: per data base (`fixtures/base-*.toml`) the harness starts one
//! `zookeepr` core under a temp `ZOOKEEPR_HOME` and a fake `HOME`, and seeds the selected environment through the
//! wire as a user would. A git project is a real repository ([`git_fixture`]): its main checkout, its linked
//! worktrees, and each worktree's dirty/ahead/behind state as real commits against an upstream, added with
//! `project.add`; the core lists its worktrees from `git worktree list --porcelain` and their counters from
//! `git status`. Icons and colours (`project.rename`), groups (`group.create`, `worktree.move`), aliases
//! (`worktree.rename`) and the fixture's order (`worktree.update`) follow. The selected worktree's tabs open in it
//! (`terminal.new` with the fixture title); each runs a `/bin/sh` program that prints its screen
//! (`fixtures/screens/<screen>.vt`) and prints it again on every `SIGWINCH`, the way a full-screen program redraws,
//! so the attach repaint and every resize show the fixture text through the app's real protocol, attach and mirror
//! code. The core lives as long as the test process: a reaper blocked on a pipe that only this process holds open
//! kills it once the process is gone.
//!
//! Fixture ids (`p_zookeepr`, `w_ui_mockups`, `g_experiments`) map to the core's ids ([`real_id`]): `p_`/`w_` and
//! eight hex digits, and `<project id>/<name>` for a group (D31: groups are keyed by name).
//!
//! A scenario on `app-root` connects its root to that core ([`connect`]): the fixture's folded projects and groups
//! are restored, the fixture's current worktree is opened once listed, and [`settle`] waits until the app shows the
//! seeded state; one app is connected at a time, so attaches and resizes never interleave. States a core cannot
//! hold before M3–M4 (agents, attention, usage, other environments) stay in the base files for their milestones.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use gpui::Entity;
use serde::Deserialize;
use serde_json::{Value, json};
use zookeepr_app::{
    conn::{Inbox, Item, Launch, Link},
    ui::{root::RootView, window::environments},
    vm::conn_state::Phase,
};
use zookeepr_proto::{
    handshake::Role,
    msg::{DaemonMsg, Reply, Settings},
};

use super::{
    git_fixture::{self, Checkout, Git},
    render::Driver,
    ui_dir, zookeepr_bin,
};

/// Deadline for core start-up, seeding and the app's first paint.
const PATIENCE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(5);
/// Polls in a row that must see the same screen before a capture (a redraw is one write, but may be in flight).
const STABLE_POLLS: usize = 3;

/// `fixtures/<base>.toml`: the parts FakeCore seeds. Unknown keys are data for later milestones.
#[derive(Debug, Deserialize)]
struct Base {
    app: App,
    project: Vec<Project>,
    #[serde(default)]
    worktree: Vec<FixtureWorktree>,
    #[serde(default)]
    group: Vec<Group>,
    #[serde(default)]
    tab: Vec<Tab>,
}

#[derive(Debug, Deserialize)]
struct App {
    selected_env: String,
    selected: HashMap<String, Selected>,
}

#[derive(Debug, Deserialize)]
struct Selected {
    worktree: String,
    project: String,
}

fn open() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct Project {
    env: String,
    id: String,
    name: String,
    path: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default = "open")]
    open: bool,
    /// Worktree and group ids in tree order.
    #[serde(default)]
    order: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct FixtureWorktree {
    id: String,
    project: String,
    name: String,
    #[serde(default)]
    branch: Option<String>,
    path: String,
    #[serde(default)]
    main: bool,
    #[serde(default)]
    alias: bool,
    #[serde(default)]
    git: git_fixture::State,
}

#[derive(Debug, Deserialize)]
struct Group {
    id: String,
    project: String,
    name: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default = "open")]
    open: bool,
    #[serde(default)]
    order: Vec<String>,
}

/// A curated icon name as the wire stores it: the Material Design glyph name (`owl` → `md-owl`).
fn glyph_name(icon: &str) -> String {
    format!("md-{icon}")
}

#[derive(Debug, Deserialize)]
struct Tab {
    worktree: String,
    title: String,
    screen: String,
}

fn base_path(base: &str) -> PathBuf {
    ui_dir().join("fixtures").join(format!("{base}.toml"))
}

fn screen_path(screen: &str) -> PathBuf {
    ui_dir().join("fixtures/screens").join(format!("{screen}.vt"))
}

/// The printable text of a VT screen, one entry per line with trailing blanks removed: what the mirror must show.
fn screen_lines(vt: &str) -> Vec<String> {
    let mut text = String::new();
    let mut chars = vt.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // CSI: parameters and intermediates up to the final byte.
            '\x1b' if chars.peek() == Some(&'[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            '\r' => {}
            c => text.push(c),
        }
    }
    text.lines().map(|l| l.trim_end().to_owned()).collect()
}

/// `sh -c` program of a tab: print the screen, and print it again on every resize.
const SCREEN_PROGRAM: &str =
    r#"trap 'cat "$1"' WINCH; cat "$1"; while :; do sleep 3600 & wait $!; kill $! 2>/dev/null; done"#;

/// The seeded state the app must show once connected.
struct Expect {
    projects: usize,
    /// Worktrees of the selected environment, and how many of them carry git counters.
    worktrees: usize,
    with_status: usize,
    /// The core's id of the fixture's current worktree.
    current: Option<String>,
    /// Folded projects and groups (`open = false`), by their tree keys.
    collapsed: Vec<String>,
    tabs: usize,
    /// The first tab's screen text (the visible tab).
    screen: Vec<String>,
}

/// One real core holding a data base's state.
pub struct FakeCore {
    launch: Launch,
    expect: Expect,
    /// Fixture id → the core's id (or a group's tree key).
    ids: HashMap<String, String>,
}

/// Cores by base id, started on first use.
static CORES: LazyLock<Mutex<HashMap<String, Arc<FakeCore>>>> = LazyLock::new(Mutex::default);
/// One connected app at a time: attaches and resizes of two apps would fight over the same terminals.
static APP: Mutex<()> = Mutex::new(());
/// The reapers, whose piped stdin stays open while this process lives.
static REAPERS: Mutex<Vec<Child>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeCore {
    /// The core of `base`, seeded on first use.
    pub fn get(base: &str) -> Arc<FakeCore> {
        let mut cores = lock(&CORES);
        cores
            .entry(base.to_owned())
            .or_insert_with(|| Arc::new(FakeCore::start(base)))
            .clone()
    }

    fn start(base_id: &str) -> FakeCore {
        let path = base_path(base_id);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let base: Base = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // Short, for the socket path limit.
        let home = std::env::temp_dir().join(format!("zkfc-{}-{base_id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let user_home = home.join("home");
        let expand = |p: &str| match p.strip_prefix("~/") {
            Some(rest) => user_home.join(rest),
            None => panic!("{base_id}: path {p:?} is not under ~/"),
        };
        let mut launch = Launch::native(zookeepr_bin());
        launch.env = vec![
            ("ZOOKEEPR_HOME".into(), home.clone().into()),
            ("HOME".into(), user_home.clone().into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("SHELL".into(), "/bin/sh".into()),
            ("TERM".into(), "xterm-256color".into()),
        ];
        launch.clear_env = true;

        let env = base.app.selected_env.as_str();
        let selected = base
            .app
            .selected
            .get(env)
            .unwrap_or_else(|| panic!("{base_id}: no selection for {env}"));
        let projects: Vec<&Project> = base.project.iter().filter(|p| p.env == env).collect();
        assert!(
            projects.iter().any(|p| p.id == selected.project),
            "{base_id}: selected project {} is not in {env}",
            selected.project
        );
        let current = base
            .worktree
            .iter()
            .find(|w| w.id == selected.worktree)
            .unwrap_or_else(|| panic!("{base_id}: no worktree {}", selected.worktree));
        let tabs: Vec<&Tab> = base.tab.iter().filter(|t| t.worktree == selected.worktree).collect();
        let first = tabs
            .first()
            .unwrap_or_else(|| panic!("{base_id}: the selected worktree has no tabs"));
        let vt = std::fs::read_to_string(screen_path(&first.screen))
            .unwrap_or_else(|e| panic!("screen {}: {e}", first.screen));

        let mut client = Client::open(&launch);
        reap_at_exit(client.pid, &home);
        let mut seed = Seed {
            base: &base,
            git: Git::new(&user_home),
            origins: home.join("origins"),
            expand: &expand,
            ids: HashMap::new(),
            collapsed: Vec::new(),
        };
        for project in &projects {
            seed.project(&mut client, project);
        }
        let worktrees: Vec<&FixtureWorktree> = base
            .worktree
            .iter()
            .filter(|w| projects.iter().any(|p| p.id == w.project))
            .collect();
        let with_status = worktrees
            .iter()
            .filter(|w| {
                projects
                    .iter()
                    .any(|p| p.id == w.project && p.kind.as_deref() == Some("git"))
            })
            .count();
        let cwd = expand(&current.path);
        for tab in &tabs {
            let screen = screen_path(&tab.screen);
            assert!(screen.is_file(), "{base_id}: no screen {}", screen.display());
            client.call(
                "terminal.new",
                json!({
                    "cwd": cwd, "title": tab.title,
                    "argv": ["/bin/sh", "-c", SCREEN_PROGRAM, "sh", screen],
                }),
            );
        }
        let ids = seed.ids;
        FakeCore {
            launch,
            expect: Expect {
                projects: projects.len(),
                worktrees: worktrees.len(),
                with_status,
                current: ids.get(&current.id).cloned(),
                collapsed: seed.collapsed,
                tabs: tabs.len(),
                screen: screen_lines(&vt),
            },
            ids,
        }
    }

    /// The core's id of fixture id `fixture` (a group's tree key).
    pub fn id(&self, fixture: &str) -> &str {
        self.ids
            .get(fixture)
            .unwrap_or_else(|| panic!("FakeCore: no seeded {fixture}"))
    }
}

/// The core's id of fixture id `fixture` in base `base` (`p_zookeepr` → `p_1a2b3c4d`, `g_experiments` →
/// `p_1a2b3c4d/Experiments`), for ui ids such as `panel.tree.row:<id>`.
pub fn real_id(base: &str, fixture: &str) -> String {
    FakeCore::get(base).id(fixture).to_owned()
}

/// Seeding one base's projects into a core.
struct Seed<'a> {
    base: &'a Base,
    git: Git,
    /// Where the configured (never fetched) `origin` URLs point.
    origins: PathBuf,
    expand: &'a dyn Fn(&str) -> PathBuf,
    ids: HashMap<String, String>,
    collapsed: Vec<String>,
}

/// A path as the core reports it, for matching listed worktrees to fixture ones.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

impl Seed<'_> {
    fn project(&mut self, client: &mut Client, project: &Project) {
        let root = (self.expand)(&project.path);
        let worktrees: Vec<&FixtureWorktree> = self.base.worktree.iter().filter(|w| w.project == project.id).collect();
        let git = project.kind.as_deref() == Some("git");
        if git {
            let checkout = |w: &FixtureWorktree| Checkout {
                path: (self.expand)(&w.path),
                branch: w.branch.clone().unwrap_or_else(|| panic!("{}: no branch", w.id)),
                state: w.git,
            };
            let main = worktrees
                .iter()
                .find(|w| w.main)
                .unwrap_or_else(|| panic!("{}: no main worktree", project.id));
            let linked: Vec<Checkout> = worktrees.iter().filter(|w| !w.main).map(|w| checkout(w)).collect();
            self.git.repo(&self.origins.join(&project.id), &checkout(main), &linked);
        } else {
            std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("create {}: {e}", root.display()));
        }
        let view = client.call(
            "project.add",
            json!({ "path": root, "name": project.name, "folder": !git }),
        );
        let id = view["id"]
            .as_str()
            .unwrap_or_else(|| panic!("project.add: {view}"))
            .to_owned();
        self.ids.insert(project.id.clone(), id.clone());
        if !project.open {
            self.collapsed.push(id.clone());
        }
        if project.icon.is_some() || project.color.is_some() {
            let mut params = json!({ "id": id });
            if let Some(icon) = &project.icon {
                params["icon"] = json!(glyph_name(icon));
            }
            if let Some(color) = &project.color {
                params["color"] = json!(color);
            }
            client.call("project.rename", params);
        }
        let groups: Vec<&Group> = self.base.group.iter().filter(|g| g.project == project.id).collect();
        for group in &groups {
            let mut params = json!({ "project": id, "name": group.name });
            if let Some(icon) = &group.icon {
                params["icon"] = json!(glyph_name(icon));
            }
            if let Some(color) = &group.color {
                params["color"] = json!(color);
            }
            client.call("group.create", params);
            let key = format!("{id}/{}", group.name);
            if !group.open {
                self.collapsed.push(key.clone());
            }
            self.ids.insert(group.id.clone(), key);
        }

        let listed = client.call("worktree.list", json!({ "project": id, "refresh": git }));
        for w in &worktrees {
            let want = canonical(&(self.expand)(&w.path));
            let found = listed
                .as_array()
                .into_iter()
                .flatten()
                .find(|l| l["path"].as_str().is_some_and(|p| canonical(Path::new(p)) == want));
            let real = found
                .and_then(|l| l["id"].as_str())
                .unwrap_or_else(|| panic!("{}: {} not listed in {listed}", project.id, w.id));
            self.ids.insert(w.id.clone(), real.to_owned());
            if w.alias {
                client.call("worktree.rename", json!({ "id": real, "name": w.name }));
            }
        }
        for group in &groups {
            for member in &group.order {
                client.call("worktree.move", json!({ "id": self.ids[member], "group": group.name }));
            }
        }
        // The fixture's order: the ungrouped worktrees as listed in `order`, then each group's members.
        let order: Vec<&str> = project
            .order
            .iter()
            .flat_map(|entry| match groups.iter().find(|g| g.id == *entry) {
                Some(group) => group.order.iter().map(String::as_str).collect(),
                None => vec![entry.as_str()],
            })
            .filter(|entry| worktrees.iter().any(|w| w.id == *entry && !w.main))
            .collect();
        for (position, entry) in order.iter().enumerate() {
            client.call(
                "worktree.update",
                json!({ "id": self.ids[*entry], "order": position + 1 }),
            );
        }
    }
}

/// A `core connect` link used to seed a core.
struct Client {
    inbox: Inbox,
    link: Link,
    pid: u32,
    next: u64,
}

impl Client {
    fn open(launch: &Launch) -> Client {
        let inbox = Inbox::default();
        let link = Link::spawn(launch, &inbox, 0, 0).unwrap_or_else(|e| panic!("spawn {launch:?}: {e}"));
        link.wire.hello(Role::Cli);
        let pid = wait_for(&inbox, "the core's welcome", |msg| match msg {
            DaemonMsg::Welcome(welcome) => Some(welcome.pid),
            _ => None,
        });
        Client {
            inbox,
            link,
            pid,
            next: 1,
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.link.wire.request(id, method, params.clone());
        let reply = wait_for(&self.inbox, method, |msg| match msg {
            DaemonMsg::Response(r) if r.id == id => Some(r.reply.clone()),
            _ => None,
        });
        match reply {
            Reply::Ok(value) => value,
            other => panic!("{method} {params}: {other:?}"),
        }
    }
}

fn wait_for<T>(inbox: &Inbox, what: &str, mut pick: impl FnMut(&DaemonMsg) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        for incoming in inbox.drain() {
            match &incoming.item {
                Item::Msg(msg) => {
                    if let Some(found) = pick(msg) {
                        return found;
                    }
                }
                Item::Ended(why) => panic!("FakeCore link ended waiting for {what}: {why}"),
                Item::Stream { .. } | Item::NoWelcome => {}
            }
        }
        assert!(start.elapsed() < PATIENCE, "FakeCore: timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

/// Once this process is gone (however it ends), kills core `pid` by pid (its terminals get SIGHUP) and removes
/// `home`: a shell blocked reading a pipe whose only writer this process holds.
fn reap_at_exit(pid: u32, home: &Path) {
    let reaper = Command::new("/bin/sh")
        .args(["-c", r#"read _; kill -9 "$1"; rm -rf "$2""#, "sh", &pid.to_string()])
        .arg(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("FakeCore reaper: {e}"));
    lock(&REAPERS).push(reaper);
}

/// A root connected to a FakeCore; dropping it lets the next scenario connect.
pub struct Connected {
    core: Arc<FakeCore>,
    root: Entity<RootView>,
    _one: MutexGuard<'static, ()>,
}

/// Connects the scenario's root view (the window's root) to the core of `base` and waits for its state.
pub fn connect(driver: &mut Driver, base: &str) {
    // Seeded and started once per process for every case of the base; then queued behind the connected app.
    let core = super::report::untimed(|| FakeCore::get(base));
    let one = super::report::untimed(|| lock(&APP));
    let spec = environments(core.launch.clone(), &[]).remove(0);
    let root = driver
        .cx
        .update_window(driver.window, |view, window, cx| {
            let root = view
                .downcast::<RootView>()
                .unwrap_or_else(|_| panic!("{}: the scene's root is not a RootView", driver.scenario));
            root.update(cx, |root, cx| root.connect(vec![spec], Settings::default(), window, cx));
            let projects = root.read(cx).projects().clone();
            projects.update(cx, |p, cx| p.set_collapsed(&core.expect.collapsed, cx));
            root
        })
        .unwrap_or_else(|e| panic!("connect {}: {e:#}", driver.scenario));
    // The fixture's current worktree is opened once listed, as a click in the tree would.
    if let Some(current) = core.expect.current.clone() {
        let start = Instant::now();
        loop {
            driver.frame();
            let listed = driver.cx.update(|cx| {
                let tree = root.read(cx).projects().read(cx).tree();
                tree.worktrees().iter().any(|w| w.id.as_str() == current)
            });
            if listed {
                break;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{}: {current} never listed",
                driver.scenario
            );
            std::thread::sleep(POLL);
        }
        driver
            .cx
            .update_window(driver.window, |_, window, cx| {
                root.update(cx, |root, cx| root.open_worktree(&current, window, cx));
            })
            .unwrap_or_else(|e| panic!("open {current}: {e:#}"));
    }
    driver.core = Some(Connected { core, root, _one: one });
    settle(driver);
}

/// Draws frames until the app shows the seeded state: connected, every project, worktree (with its git counters)
/// and tab listed, and the visible tab's screen painted at its final size and unchanged for [`STABLE_POLLS`] polls. No-op without a FakeCore or
/// once the window is closed (tray-only: nothing is shown).
pub fn settle(driver: &mut Driver) {
    if driver.window_count() == 0 {
        return;
    }
    let Some(connected) = &driver.core else { return };
    let (root, core) = (connected.root.clone(), connected.core.clone());
    let expect = &core.expect;
    let start = Instant::now();
    let (mut last, mut stable) = (None, 0);
    loop {
        driver.frame();
        let state = driver.cx.update(|cx| {
            let r = root.read(cx);
            let screen = r
                .active_tab()
                .and_then(|id| r.terminal_view(id))
                .map(|v| v.read(cx))
                .filter(|v| !v.input_held())
                .and_then(|v| v.text(200).ok());
            let tree = r.projects().read(cx).tree();
            let worktrees = tree.worktrees();
            let with_status = worktrees.iter().filter(|w| w.status.is_some()).count();
            (
                r.phase(),
                (tree.projects().len(), worktrees.len(), with_status),
                r.tab_ids(cx).len(),
                screen,
            )
        });
        let (phase, (projects, worktrees, with_status), tabs, screen) = &state;
        let listed = (*projects, *worktrees, *with_status) == (expect.projects, expect.worktrees, expect.with_status);
        let shown = screen.as_deref().is_some_and(|text| {
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            expect.screen.iter().all(|want| lines.contains(&want.as_str()))
        });
        let ready = *phase == Some(Phase::Connected) && listed && *tabs == expect.tabs && shown;
        stable = if ready && last.as_ref() == Some(screen) {
            stable + 1
        } else {
            0
        };
        if stable >= STABLE_POLLS {
            return;
        }
        last = Some(screen.clone());
        assert!(
            start.elapsed() < PATIENCE,
            "{}: FakeCore state not shown: phase {phase:?}, projects {projects}/{}, worktrees {worktrees}/{} \
             ({with_status}/{} with git status), tabs {tabs}/{}, screen {screen:?}",
            driver.scenario,
            expect.projects,
            expect.worktrees,
            expect.with_status,
            expect.tabs
        );
        std::thread::sleep(POLL);
    }
}
