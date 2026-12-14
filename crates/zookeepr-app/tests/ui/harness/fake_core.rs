//! FakeCore (TEST-PLAN §2.3): feeds a scenario's fixture state into the real `RootView`.
//!
//! What a real core can hold in M1 is held by a REAL one: per data base (`fixtures/base-*.toml`) the harness starts
//! one `zookeepr` core under a temp `ZOOKEEPR_HOME`, adds the selected environment's projects (`project.add`,
//! folders under a fake `HOME`) and opens the selected worktree's tabs (`terminal.new` with the fixture title). Each
//! tab runs a `/bin/sh` program that prints its screen (`fixtures/screens/<screen>.vt`) and prints it again on
//! every `SIGWINCH`, the way a full-screen program redraws, so the attach repaint and every resize show the
//! fixture text through the app's real protocol, attach and mirror code. The core lives as long as the test
//! process: a reaper blocked on a pipe that only this process holds open kills it once the process is gone.
//!
//! A scenario on `app-root` connects its root to that core ([`connect`]) and waits until the app shows the seeded
//! state ([`settle`]); one app is connected at a time, so attaches and resizes never interleave. States a core
//! cannot hold before M2–M4 (worktrees, groups, agents, attention, usage, other environments) stay in the base
//! files for their milestones: the app has no surface that reads them yet.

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

use super::{render::Driver, ui_dir, zookeepr_bin};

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

#[derive(Debug, Deserialize)]
struct Project {
    env: String,
    id: String,
    name: String,
    path: String,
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
    tabs: usize,
    /// The first tab's screen text (the visible tab).
    screen: Vec<String>,
}

/// One real core holding a data base's state.
pub struct FakeCore {
    launch: Launch,
    expect: Expect,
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
        let owner = projects
            .iter()
            .find(|p| p.id == selected.project)
            .unwrap_or_else(|| panic!("{base_id}: selected project {} is not in {env}", selected.project));
        // M1 has no worktrees: the selected worktree's tabs open in its project's root, which owns the strip.
        let cwd = expand(&owner.path);
        let tabs: Vec<&Tab> = base.tab.iter().filter(|t| t.worktree == selected.worktree).collect();
        let first = tabs
            .first()
            .unwrap_or_else(|| panic!("{base_id}: the selected worktree has no tabs"));
        let vt = std::fs::read_to_string(screen_path(&first.screen))
            .unwrap_or_else(|e| panic!("screen {}: {e}", first.screen));

        let mut client = Client::open(&launch);
        reap_at_exit(client.pid, &home);
        for project in &projects {
            let root = expand(&project.path);
            std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("create {}: {e}", root.display()));
            client.call(
                "project.add",
                json!({ "path": root, "name": project.name, "folder": true }),
            );
        }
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
        FakeCore {
            launch,
            expect: Expect {
                projects: projects.len(),
                tabs: tabs.len(),
                screen: screen_lines(&vt),
            },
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
                Item::Stream { .. } => {}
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
    let core = FakeCore::get(base);
    let one = lock(&APP);
    let mut spec = environments().remove(0);
    spec.launch = Some(core.launch.clone());
    let root = driver
        .cx
        .update_window(driver.window, |view, window, cx| {
            let root = view
                .downcast::<RootView>()
                .unwrap_or_else(|_| panic!("{}: the scene's root is not a RootView", driver.scenario));
            root.update(cx, |root, cx| root.connect(vec![spec], Settings::default(), window, cx));
            root
        })
        .unwrap_or_else(|e| panic!("connect {}: {e:#}", driver.scenario));
    driver.core = Some(Connected { core, root, _one: one });
    settle(driver);
}

/// Draws frames until the app shows the seeded state: connected, every project and tab listed, and the visible
/// tab's screen painted at its final size and unchanged for [`STABLE_POLLS`] polls. No-op without a FakeCore or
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
            (
                r.phase(),
                r.projects().read(cx).list().rows().len(),
                r.tab_ids(cx).len(),
                screen,
            )
        });
        let (phase, projects, tabs, screen) = &state;
        let shown = screen.as_deref().is_some_and(|text| {
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            expect.screen.iter().all(|want| lines.contains(&want.as_str()))
        });
        let ready = *phase == Some(Phase::Connected) && *projects == expect.projects && *tabs == expect.tabs && shown;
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
            "{}: FakeCore state not shown: phase {phase:?}, projects {projects}/{}, tabs {tabs}/{}, screen {screen:?}",
            driver.scenario,
            expect.projects,
            expect.tabs
        );
        std::thread::sleep(POLL);
    }
}
