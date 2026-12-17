//! FakeCore (TEST-PLAN §2.3): feeds a scenario's fixture state into the real `RootView`.
//!
//! What a real core can hold is held by a REAL one: per data base (`fixtures/base-*.toml`) the harness starts one
//! `zookeepr` core under a temp `ZOOKEEPR_HOME` and a fake `HOME`, and seeds the selected environment through the
//! wire as a user would. A git project is a real repository ([`git_fixture`]): its main checkout, its linked
//! worktrees, and each worktree's dirty/ahead/behind state as real commits against an upstream, added with
//! `project.add`; the core lists its worktrees from `git worktree list --porcelain` and their counters from
//! `git status`. Icons and colours (`project.rename`), groups (`group.create`, `worktree.move`), aliases
//! (`worktree.rename`) and the fixture's order (`worktree.update`) follow. The selected worktree's tabs open in it
//! (`terminal.new` with the fixture title); each runs `zk-emit --screen`, which prints its screen
//! (`fixtures/screens/<screen>.vt`) and prints it again after every resize, the way a full-screen program redraws,
//! so the attach repaint and every resize show the fixture text through the app's real protocol, attach and mirror
//! code, over a PTY on Linux and ConPTY on Windows. The core lives as long as the test process: a reaper blocked on
//! a pipe that only this process holds open kills it once the process is gone.
//!
//! Fixture ids (`p_zookeepr`, `w_ui_mockups`, `g_experiments`) map to the core's ids ([`real_id`]): `p_`/`w_` and
//! eight hex digits, and `<project id>/<name>` for a group (D31: groups are keyed by name).
//!
//! A scenario on `app-root` connects its root to that core ([`connect`]): the fixture's folded projects and groups
//! are restored, the fixture's current worktree is opened once listed, and [`settle`] waits until the app shows the
//! seeded state; one app is connected at a time, so attaches and resizes never interleave. States a core cannot
//! hold before M3–M4 (agents, attention, other environments) stay in the base files for their milestones. The
//! usage readings, dated at the fixtures' clock, then arrive as the core's `usage.changed` ([`show_usage`]).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
};

use gpui::Entity;
use serde_json::{Value, json};
use zookeepr_app::{
    conn::{Inbox, Item, Launch, Link},
    ui::{root::RootView, window::environments},
    vm::{conn_state::Phase, skills::Body},
};
use zookeepr_proto::{
    handshake::Role,
    msg::{DaemonMsg, Reply, Settings},
};

use super::{core_env, git_fixture::Git, render::Driver, test_bin, test_home, ui_dir, zookeepr_bin};

mod extra;
mod seed;

use seed::{Base, FixtureWorktree, Project, Seed, Tab};

/// Deadline for core start-up, each seeding request and the app's first paint: generous, it only bounds a failure
/// (a Windows `git worktree list` under the suite's load takes seconds).
const PATIENCE: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(5);
/// Polls in a row that must see the same screen before a capture (a redraw is one write, but may be in flight).
const STABLE_POLLS: usize = 3;

/// The argv of a tab whose shell runs `zk-emit --screen <screen>` in front as `child`: a copy (Windows) or link
/// (Unix) of `zk-emit` named `child` under `<home>/bin`. On Unix the shell turns job control on (`set -m`), so
/// the child is the terminal's foreground process group; on Windows the core picks the shell's newest child.
fn child_argv(home: &Path, emit: &Path, child: &str, screen: &Path) -> Value {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("create {}: {e}", bin.display()));
    let exe = bin.join(format!("{child}{}", std::env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(emit, &exe).unwrap_or_else(|e| panic!("link {}: {e}", exe.display()));
        json!(["/bin/sh", "-c", "set -m; \"$0\" --screen \"$1\"", exe, screen])
    }
    #[cfg(windows)]
    {
        std::fs::copy(emit, &exe).unwrap_or_else(|e| panic!("copy {}: {e}", exe.display()));
        json!(["cmd.exe", "/d", "/c", exe, "--screen", screen])
    }
}

/// A FakeCore key: a data base (`base-c3`), or a data base plus the scenario whose `[[delta]]` edits it carries
/// (`base-c3~s-long-names`, [`super::scenario::Fixture::core_key`]).
fn split_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('~') {
        Some((base, scenario)) => (base, Some(scenario)),
        None => (key, None),
    }
}

/// The tables of a data base that `[[delta]]` edits address by `id`.
const DELTA_TABLES: [&str; 4] = ["project", "group", "worktree", "tab"];

/// One FIXTURES §1 `[[delta]]` on a data base: `op = "set"` merges `fields` into the record with `id`; `op =
/// "insert"` appends `fields` (which carry the new `id`) to the array `table`; `op = "remove"` drops the record
/// with `id`.
fn apply_delta(base: &mut toml::Table, delta: &toml::Table, owner: &str) {
    let text = |key: &str| delta.get(key).and_then(toml::Value::as_str);
    let fields = || {
        delta
            .get("fields")
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_else(|| panic!("{owner}: delta {delta} has no `fields`"))
    };
    let find = |base: &mut toml::Table, id: &str| -> Option<(String, usize)> {
        DELTA_TABLES.iter().find_map(|table| {
            let rows = base.get(*table)?.as_array()?;
            let at = rows
                .iter()
                .position(|r| r.get("id").and_then(toml::Value::as_str) == Some(id))?;
            Some((table.to_string(), at))
        })
    };
    match text("op") {
        Some("set") => {
            let id = text("id").unwrap_or_else(|| panic!("{owner}: set delta without `id`"));
            let (table, at) = find(base, id).unwrap_or_else(|| panic!("{owner}: no record {id} to set"));
            let row = base[&table].as_array_mut().and_then(|rows| rows[at].as_table_mut());
            row.unwrap_or_else(|| panic!("{owner}: {id} is not a table"))
                .extend(fields());
        }
        Some("insert") => {
            let table = text("table").unwrap_or_else(|| panic!("{owner}: insert delta without `table`"));
            assert!(DELTA_TABLES.contains(&table), "{owner}: cannot insert into {table}");
            let rows = base.entry(table).or_insert_with(|| toml::Value::Array(Vec::new()));
            rows.as_array_mut()
                .unwrap_or_else(|| panic!("{owner}: {table} is not an array"))
                .push(toml::Value::Table(fields()));
        }
        Some("remove") => {
            let id = text("id").unwrap_or_else(|| panic!("{owner}: remove delta without `id`"));
            let (table, at) = find(base, id).unwrap_or_else(|| panic!("{owner}: no record {id} to remove"));
            if let Some(rows) = base[&table].as_array_mut() {
                rows.remove(at);
            }
        }
        other => panic!("{owner}: delta op {other:?} is not set, insert or remove"),
    }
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
            // OSC (a title): up to BEL or ST.
            '\x1b' if chars.peek() == Some(&']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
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
    /// The seeded tabs of each worktree, by the worktree the core reports for them (its path).
    worktree_tabs: HashMap<String, usize>,
    /// Tabs of the environment with an agent status.
    agents: usize,
    /// Each seeded tab's screen text by the core's tab id: the active tab must show its own.
    screens: HashMap<String, Vec<String>>,
}

/// One real core holding a data base's state.
pub struct FakeCore {
    launch: Launch,
    expect: Expect,
    /// Fixture id → the core's id (or a group's tree key).
    ids: HashMap<String, String>,
}

/// Cores by base id, started on first use; a base that failed to start keeps its failure, so every later case
/// reports it instead of seeding over the leftovers. The map lock is held only to find a key's cell: one base
/// starting (seconds) never blocks a case looking up another base's ids.
static CORES: LazyLock<Mutex<HashMap<String, Arc<OnceLock<Started>>>>> = LazyLock::new(Mutex::default);
/// A started core, or why it did not start.
type Started = Result<Arc<FakeCore>, String>;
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
        let cell = lock(&CORES).entry(base.to_owned()).or_default().clone();
        let core = cell.get_or_init(|| {
            std::panic::catch_unwind(|| FakeCore::start(base))
                .map(Arc::new)
                .map_err(|payload| {
                    payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                        .unwrap_or_default()
                })
        });
        match core {
            Ok(core) => core.clone(),
            Err(why) => panic!("FakeCore {base} did not start: {why}"),
        }
    }

    fn start(key: &str) -> FakeCore {
        let (base_id, scenario) = split_key(key);
        let path = base_path(base_id);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let mut table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if let Some(scenario) = scenario {
            for delta in super::scenario::Fixture::load(scenario).deltas() {
                apply_delta(&mut table, &delta, scenario);
            }
        }
        let base: Base = toml::Value::Table(table)
            .try_into()
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        // One home per key, pruned by the next run if this process dies before its reaper cleans up.
        let home = test_home(true);
        let user_home = home.join("home");
        let expand = |p: &str| match p.strip_prefix("~/") {
            Some(rest) => user_home.join(rest),
            None => panic!("{base_id}: path {p:?} is not under ~/"),
        };
        let mut launch = Launch::native(zookeepr_bin());
        launch.env = core_env(&home, &user_home);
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
        assert!(!tabs.is_empty(), "{base_id}: the selected worktree has no tabs");
        let mut screens = HashMap::new();

        let mut client = Client::open(&launch, home.join("state/core.log"));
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
        let emit = test_bin("zk-emit");
        // Every tab of the environment's worktrees, in the order their statuses changed (tabs without one first):
        // each program reports its status (OSC 7501) as it starts, so the core's `since` follows the fixture's.
        let mut seeded: Vec<&Tab> = base
            .tab
            .iter()
            .filter(|t| worktrees.iter().any(|w| w.id == t.worktree))
            .collect();
        seeded.sort_by_key(|t| t.status.as_ref().map(|_| t.since.clone()));
        let mut agents = 0;
        for tab in &seeded {
            let worktree = worktrees
                .iter()
                .find(|w| w.id == tab.worktree)
                .unwrap_or_else(|| panic!("{base_id}: no worktree {}", tab.worktree));
            let cwd = expand(&worktree.path);
            let mut screen = screen_path(&tab.screen);
            assert!(screen.is_file(), "{base_id}: no screen {}", screen.display());
            let report = tab.status_report();
            let report_sent = report.is_some();
            let note = tab.resume_note();
            if tab.osc_title.is_some() || report.is_some() || note.is_some() {
                // The program sets its title (OSC 0) and reports its status, then draws the fixture screen; on a
                // resumed command's fresh (cleared) screen the core's note line comes first.
                let mut bytes = tab
                    .osc_title
                    .as_ref()
                    .map(|title| format!("\x1b]0;{title}\x07").into_bytes())
                    .unwrap_or_default();
                bytes.extend(report.iter().flatten());
                bytes.extend(std::fs::read(&screen).unwrap_or_else(|e| panic!("read {}: {e}", screen.display())));
                bytes.extend(note.iter().flat_map(|n| n.bytes()));
                let own = home.join("screens").join(format!("{}.vt", tab.id));
                std::fs::create_dir_all(home.join("screens")).unwrap_or_else(|e| panic!("create screens: {e}"));
                std::fs::write(&own, bytes).unwrap_or_else(|e| panic!("write {}: {e}", own.display()));
                screen = own;
            }
            let argv = match &tab.foreground_child {
                Some(child) => child_argv(&home, &emit, child, &screen),
                None => json!([emit, "--screen", screen]),
            };
            let mut params = json!({ "cwd": cwd, "argv": argv });
            // A program that sets its own title (OSC) gets no user title, which would win over it.
            if tab.osc_title.is_none() {
                params["title"] = json!(tab.title);
            }
            let made = client.call("terminal.new", params);
            let id = made["id"]
                .as_str()
                .unwrap_or_else(|| panic!("terminal.new: {made}"))
                .to_owned();
            let vt = std::fs::read_to_string(&screen).unwrap_or_else(|e| panic!("screen {}: {e}", screen.display()));
            screens.insert(id.clone(), screen_lines(&vt));
            if report_sent {
                agents += 1;
                client.await_status(&id);
                if tab.seen == Some(true) {
                    client.call("terminal.update", json!({ "id": id, "seen": true }));
                }
                // The next report lands on a later millisecond.
                std::thread::sleep(Duration::from_millis(2));
            }
            seed.ids.insert(tab.id.clone(), id);
        }
        // Each worktree's tabs in the fixture's order.
        for worktree in &worktrees {
            let own: Vec<&Tab> = base.tab.iter().filter(|t| t.worktree == worktree.id).collect();
            for (order, tab) in own.iter().enumerate().skip_while(|_| own.len() < 2) {
                let id = &seed.ids[&tab.id];
                client.call("terminal.update", json!({ "id": id, "order": order }));
            }
        }
        let ids = seed.ids;
        // A step may show another worktree (`click panel.tree.row:w_login`): its own tabs are then listed. Keyed
        // as the core reports a terminal's worktree (its path).
        let mut worktree_tabs: HashMap<String, usize> = HashMap::new();
        for listed in client.call("terminal.list", json!({})).as_array().into_iter().flatten() {
            let worktree = listed["worktree"].as_str().unwrap_or_default().to_owned();
            *worktree_tabs.entry(worktree).or_default() += 1;
        }
        FakeCore {
            launch,
            expect: Expect {
                projects: projects.len(),
                worktrees: worktrees.len(),
                with_status,
                current: ids.get(&current.id).cloned(),
                collapsed: seed.collapsed,
                tabs: tabs.len(),
                worktree_tabs,
                agents,
                screens,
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

/// [`real_id`], or `None` when `fixture` is not a seeded id.
pub fn try_real_id(base: &str, fixture: &str) -> Option<String> {
    FakeCore::get(base).ids.get(fixture).cloned()
}

/// A `core connect` link used to seed a core; opening it starts the core as the app does.
pub struct Client {
    inbox: Inbox,
    link: Link,
    pub pid: u32,
    next: u64,
    /// The core's log, quoted when a reply never comes.
    log: PathBuf,
}

impl Client {
    pub fn open(launch: &Launch, log: PathBuf) -> Client {
        let inbox = Inbox::default();
        let link = Link::spawn(launch, &inbox, 0, 0).unwrap_or_else(|e| panic!("spawn {launch:?}: {e}"));
        link.wire.hello(Role::Cli);
        let pid = wait_for(&inbox, &log, "the core's welcome", |msg| match msg {
            DaemonMsg::Welcome(welcome) => Some(welcome.pid),
            _ => None,
        });
        Client {
            inbox,
            link,
            pid,
            next: 1,
            log,
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.link.wire.request(id, method, params.clone());
        let reply = wait_for(&self.inbox, &self.log, method, |msg| match msg {
            DaemonMsg::Response(r) if r.id == id => Some(r.reply.clone()),
            _ => None,
        });
        match reply {
            Reply::Ok(value) => value,
            other => panic!("{method} {params}: {other:?}"),
        }
    }

    /// Waits until terminal `id`'s program reported its status to the core.
    fn await_status(&mut self, id: &str) {
        let start = Instant::now();
        loop {
            let list = self.call("terminal.list", json!({}));
            let listed = list.as_array().and_then(|tabs| tabs.iter().find(|t| t["id"] == id));
            if listed.is_some_and(|t| !t["status"].is_null()) {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "FakeCore: {id} never reported its status: {list}"
            );
            std::thread::sleep(POLL);
        }
    }
}

fn wait_for<T>(inbox: &Inbox, log: &Path, what: &str, mut pick: impl FnMut(&DaemonMsg) -> Option<T>) -> T {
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
        if start.elapsed() >= PATIENCE {
            let log = std::fs::read_to_string(log).unwrap_or_default();
            let lines: Vec<&str> = log.lines().collect();
            let tail = lines[lines.len().saturating_sub(20)..].join("\n");
            panic!("FakeCore: timed out waiting for {what}; core log tail:\n{tail}");
        }
        std::thread::sleep(POLL);
    }
}

/// Once this process is gone (however it ends), kills core `pid` by pid (its terminals go with it) and removes
/// `home`: a shell blocked reading a pipe whose only writer this process holds.
fn reap_at_exit(pid: u32, home: &Path) {
    let mut reaper = Command::new(if cfg!(windows) { "cmd" } else { "/bin/sh" });
    #[cfg(unix)]
    reaper
        .args(["-c", r#"read _; kill -9 "$1"; rm -rf "$2""#, "sh", &pid.to_string()])
        .arg(home);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // `cmd /c "…"` strips the outer quotes; `set /p` returns at EOF.
        reaper.raw_arg(format!(
            r#"/d /c "set /p _= & taskkill /F /T /PID {pid} >nul 2>&1 & rmdir /s /q "{}" >nul 2>&1""#,
            home.display()
        ));
    }
    let reaper = reaper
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
    show_usage(driver);
}

/// The scenario's usage readings reach the app as its core's `usage.changed` would bring them (a real core drops
/// readings dated at the fixtures' clock, [`super::usage_fixture`]); after the snapshot, which would replace them.
fn show_usage(driver: &mut Driver) {
    let readings = super::usage_fixture::selected(&driver.scenario);
    if readings.is_empty() {
        return;
    }
    let Some(root) = driver.core.as_ref().map(|c| c.root.clone()) else {
        return;
    };
    let item = super::usage_fixture::changed(&readings);
    driver.cx.update(|cx| root.update(cx, |root, _| root.deliver(0, item)));
    let start = Instant::now();
    loop {
        driver.frame();
        let shown = driver.cx.update(|cx| {
            root.read(cx)
                .usage_store()
                .is_some_and(|store| store.readings() == readings.as_slice())
        });
        if shown {
            return;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "{}: the usage readings never reached the app",
            driver.scenario
        );
        std::thread::sleep(POLL);
    }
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
            let active = r.active_tab().map(str::to_owned);
            let screen = r
                .active_tab()
                .and_then(|id| r.terminal_view(id))
                .map(|v| v.read(cx))
                .filter(|v| !v.input_held())
                .and_then(|v| v.text(200).ok());
            let tree = r.projects().read(cx).tree();
            let worktrees = tree.worktrees();
            let with_status = worktrees.iter().filter(|w| w.status.is_some()).count();
            // An open new-worktree step is shown once `worktree.branches` answered (slower with per-call git on
            // Windows than the steps that open it).
            // A `tab.close` step is decided once its `terminal.list` read answered (slower on Windows).
            let branches = r.palette().is_some_and(|p| p.read(cx).palette().branches_pending()) || r.close_checking();
            let agents = r.terminals().iter().filter(|t| t.status.is_some()).count();
            // An open Agent skills page has its answers: no section reading, no action in flight.
            let skills = r.skills_page(cx).is_none_or(|page| {
                page.sections().iter().all(|s| match &s.body {
                    Body::Loading => false,
                    Body::Rows(rows) => rows.iter().all(|row| !row.busy),
                    _ => true,
                })
            });
            // The tabs of the worktree the active tab belongs to; the current worktree's before one is active.
            let want_tabs = r
                .active_tab()
                .and_then(|id| r.terminals().iter().find(|t| t.id.as_str() == id))
                .and_then(|t| expect.worktree_tabs.get(&t.worktree).copied())
                .unwrap_or(expect.tabs);
            (
                r.phase(),
                (tree.projects().len(), worktrees.len(), with_status),
                (r.tab_ids(cx).len(), want_tabs, agents),
                (active, screen),
                (branches, skills),
            )
        });
        let (
            phase,
            (projects, worktrees, with_status),
            (tabs, want_tabs, agents),
            (active, screen),
            (branches, skills),
        ) = &state;
        let listed = (*projects, *worktrees, *with_status) == (expect.projects, expect.worktrees, expect.with_status);
        // A tab the scenario opened itself has no fixture screen: any painted text will do.
        let want = active.as_ref().and_then(|id| expect.screens.get(id));
        let shown = screen.as_deref().is_some_and(|text| {
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            want.is_none_or(|want| want.iter().all(|line| lines.contains(&line.as_str())))
        });
        let ready = *phase == Some(Phase::Connected)
            && listed
            && (*tabs, *agents) == (*want_tabs, expect.agents)
            && shown
            && !*branches
            && *skills;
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
             ({with_status}/{} with git status), tabs {tabs}/{}, agents {agents}/{}, screen {screen:?}, waiting for \
             branches {branches}",
            driver.scenario,
            expect.projects,
            expect.worktrees,
            expect.with_status,
            want_tabs,
            expect.agents
        );
        std::thread::sleep(POLL);
    }
}
