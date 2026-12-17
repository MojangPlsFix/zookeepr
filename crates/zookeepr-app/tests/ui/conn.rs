//! CONN area (M1.U12, M1.U15, M1.U21): the attach IO of a terminal view (input held during a paint, a mirror that
//! never answers queries), and the connected root view against a REAL daemon: the app spawns the `zookeepr`
//! binary cargo built (`target/<profile>/zookeepr`, or `$ZOOKEEPR_TEST_BIN_DIR/zookeepr`) as `core connect` under
//! a temp `ZOOKEEPR_HOME`, which autostarts the core. Typing `echo hi` in a new tab paints `hi`; killing the core
//! freezes the window behind the reconnect banner until the app reconnects; a second `zookeepr-app` launch in the
//! same home activates this one and exits.
//!
//! The real-daemon scenarios wait on process start-up and shell output, so they are plain tests outside the
//! per-case `max_test_ms` budget of the fake-daemon cases (TEST-PLAN §8); every wait has a deadline and polls in
//! 10 ms steps.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity};
use zookeepr_app::conn::Launch;
use zookeepr_app::conn::Wire;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::conn::instance::{self, Instance};
use zookeepr_app::conn::mirror::{MirrorFeed, StreamPort, StreamSink};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::terminal_view::{ByteSource as _, InputSink as _};
use zookeepr_app::vm::conn_state::{Banner, Phase};
use zookeepr_app::vm::keymap::Keymap;
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::frame::{Decoder, Kind, Origin};
use zookeepr_proto::msg::Settings;

use crate::harness::{
    Backend, case, core_env, kill_pid, remove_home,
    render::{Driver, new_context},
    report::untimed,
    scenario::Fixture,
    test_home, zookeepr_bin,
};
use crate::term_view::{SMALL, Term};

/// Deadline for daemon start-up and shell output.
const PATIENCE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(10);

/// AC-PROTO-23: keys typed between `PAINT_BEGIN` and `PAINT_END` are held, then sent encoded with the new mirror's
/// modes: the paint sets DECCKM, so Up goes out as `\eOA`.
#[test]
fn input_held_until_paint_end() {
    case(
        "input_held_until_paint_end",
        Some("AC-PROTO-23"),
        "term-view",
        "interact",
        || {
            let mut t = Term::open(1.0, SMALL, Keymap::defaults(), false);
            t.driver.keys("up");
            assert_eq!(
                t.take_sent(),
                [b"\x1b[A".to_vec()],
                "normal cursor keys before the paint"
            );
            t.update(|v, cx| v.begin_paint(40, 10, cx).expect("fresh mirror"));
            assert!(t.update(|v, _| v.input_held()));
            t.driver.keys("up");
            t.driver.type_text("x");
            assert!(t.take_sent().is_empty(), "nothing is sent during the paint");
            t.feed("\x1b[?1h");
            t.update(|v, cx| v.end_paint(cx));
            assert_eq!(t.take_sent(), [b"\x1bOA".to_vec(), b"x".to_vec()]);
            assert!(!t.update(|v, _| v.input_held()));
            t.driver.keys("up");
            assert_eq!(t.take_sent(), [b"\x1bOA".to_vec()]);
        },
    );
}

/// The paint replaces the mirror: what the old mirror showed is gone, the paint's screen is what remains.
#[test]
fn paint_replaces_the_mirror() {
    let mut t = Term::open(1.0, SMALL, Keymap::defaults(), false);
    t.feed("old screen\r\n\x1b[?1h");
    t.update(|v, cx| v.begin_paint(40, 10, cx).expect("fresh mirror"));
    t.feed("painted");
    t.update(|v, cx| v.end_paint(cx));
    let text = t.update(|v, _| v.text(10).expect("text"));
    assert!(text.contains("painted") && !text.contains("old screen"), "{text:?}");
    t.driver.keys("up");
    assert_eq!(t.take_sent(), [b"\x1b[A".to_vec()], "the old mirror's DECCKM is gone");
}

/// AC-PROTO-24: DA1, DSR and `OSC 7501;?` in paint and live data make the app send no DATA at all.
#[test]
fn mirror_has_no_write_pty() {
    case(
        "mirror_has_no_write_pty",
        Some("AC-PROTO-24"),
        "term-view",
        "interact",
        || {
            let backend = Backend::selected();
            let (mut cx, missing) = new_context(backend);
            let (tx, rx) = mpsc::channel();
            let port = StreamPort::new();
            port.borrow_mut().attached(Wire::new(tx), 3);
            let mut view = None;
            let notifies = Rc::new(std::cell::Cell::new(0));
            let window = Driver::open_view(&mut cx, SMALL, notifies.clone(), |window, cx| {
                let (source, sink) = (MirrorFeed(port.clone()), StreamSink(port.clone()));
                let v = cx.new(|cx| {
                    zookeepr_app::ui::terminal_view::TerminalView::new(
                        Box::new(source),
                        Box::new(sink),
                        Keymap::defaults(),
                        window,
                        cx,
                    )
                    .expect("terminal view")
                });
                view = Some(v.clone());
                v
            });
            let fixture = fixture("conn-no-replies");
            let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, SMALL, missing, notifies);
            let view = view.expect("view");
            const QUERIES: &[u8] = b"\x1b[c\x1b[6n\x1b]7501;?\x07\x1b[>c\x1b]10;?\x07";
            port.borrow_mut().paint_begin();
            driver
                .cx
                .update(|cx| view.update(cx, |v, cx| v.begin_paint(80, 24, cx).expect("paint")));
            port.borrow_mut().data(QUERIES.to_vec());
            port.borrow_mut().paint_end();
            driver.cx.update(|cx| view.update(cx, |v, cx| v.end_paint(cx)));
            port.borrow_mut().data(QUERIES.to_vec());
            driver.cx.update(|cx| view.update(cx, |v, cx| v.pump(cx)));
            driver.capture();
            let mut dec = Decoder::new(Origin::Client);
            for bytes in rx.try_iter() {
                dec.feed(&bytes);
            }
            let kinds: Vec<Kind> = std::iter::from_fn(|| dec.next_frame().ok().flatten())
                .map(|f| f.kind())
                .collect();
            assert!(!kinds.contains(&Kind::Data), "DATA sent: {kinds:?}");
            assert_eq!(
                kinds.iter().filter(|k| **k == Kind::Credit).count(),
                1,
                "only the live bytes are credited"
            );
        },
    );
}

/// The sink drops input while the port is closed (disconnected, AC-STATE-08) and resizes only as owner.
#[test]
fn sink_gates_input_while_disconnected() {
    let (tx, rx) = mpsc::channel();
    let port = StreamPort::new();
    port.borrow_mut().attached(Wire::new(tx), 1);
    let mut sink = StreamSink(port.clone());
    port.borrow_mut().set_open(false);
    sink.send(b"ls\r");
    assert_eq!(rx.try_iter().count(), 0);
    let mut feed = MirrorFeed(port);
    assert_eq!(feed.next_chunk(), None);
}

fn fixture(id: &str) -> Fixture {
    Fixture {
        id: id.into(),
        available: "M1".into(),
        base: None,
        scene: id.into(),
        size: Some([1280.0, 800.0]),
        scales: vec![1.0],
        clock: String::new(),
        step: Vec::new(),
    }
}

/// A temp `ZOOKEEPR_HOME` (short, for the socket path limit) with a fake `HOME`; its core is killed on drop.
pub(crate) struct Home {
    pub(crate) root: PathBuf,
    pub(crate) pids: Vec<u32>,
    /// The one-core turn; a second home of the same scenario ([`Home::beside`]) shares its first home's.
    _one: Option<MutexGuard<'static, ()>>,
}

/// One real core at a time: the scenarios share the machine with the pixel suite's timing budgets.
static ONE_CORE: Mutex<()> = Mutex::new(());

impl Home {
    pub(crate) fn new() -> Home {
        let guard = ONE_CORE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut home = Home::beside_turn();
        home._one = Some(guard);
        home
    }

    /// A second home in the turn of a [`Home::new`] the caller holds: the core of a second environment.
    pub(crate) fn beside(_first: &Home) -> Home {
        Home::beside_turn()
    }

    fn beside_turn() -> Home {
        let root = test_home(false);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        Home {
            root,
            pids: Vec::new(),
            _one: None,
        }
    }

    pub(crate) fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    /// Adds `<root>/project` as a folder project of the running core and returns it: a terminal belongs to a
    /// project (2026-12-14), so a CLI `terminal new` passes it as `--cwd`.
    pub(crate) fn add_project(&self) -> PathBuf {
        let dir = self.root.join("project");
        std::fs::create_dir_all(&dir).expect("project dir");
        let out = Command::new(zookeepr_bin())
            .args(["project", "add", "--folder"])
            .arg(&dir)
            .env_clear()
            .envs(self.env())
            .stdin(Stdio::null())
            .output()
            .expect("zookeepr project add");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        dir
    }

    /// The child environment: this home only ([`core_env`]), with `<root>/fakebin` (the fake harnesses of
    /// [`Home::fake_claude`]) first on `PATH`.
    pub(crate) fn env(&self) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        let mut env = core_env(&self.root, &self.root.join("fakehome"));
        if let Some((_, path)) = env.iter_mut().find(|(key, _)| key == "PATH") {
            let dirs =
                std::iter::once(self.root.join("fakebin")).chain(std::env::split_paths(path).collect::<Vec<_>>());
            *path = std::env::join_paths(dirs).expect("core PATH");
        }
        env
    }

    /// Installs the testkit's fake `claude` into `<root>/fakebin/` (before the core starts, which finds it on its
    /// `PATH`, on Unix the login shell's: the fake home's `.profile` puts it first): a launch prints `up` and exits
    /// 1 once `exit 1` is typed; a resume prints `fresh` once `echo fresh` is typed, then stays.
    pub(crate) fn fake_claude(&self) {
        #[cfg(unix)]
        std::fs::write(
            self.root.join("fakehome/.profile"),
            format!("PATH=\"{}:$PATH\"\nexport PATH\n", self.root.join("fakebin").display()),
        )
        .expect("write .profile");
        let fake = zookeepr_testkit::FakeHarness::install_at(
            &self.root,
            &crate::harness::test_bin("zk-fake-harness"),
            &["claude"],
        );
        fake.plan(
            "[default]\nscript = \"up.zkfake\"\n\n[[launch]]\nharness = \"claude\"\nargv = [\"--resume\", \"*\"]\n\
             script = \"fresh.zkfake\"\n",
        );
        // Typed text may reach the fake before it waits (the terminal in line mode then hands over `\n`, not `\r`).
        fake.script("up.zkfake", "print up\nwait input exit 1\nexit 1\n");
        fake.script("fresh.zkfake", "wait input echo fresh\nprint fresh\nwait ctl\n");
    }

    pub(crate) fn spec(&self) -> EnvSpec {
        let mut launch = Launch::native(zookeepr_bin());
        launch.env = self.env();
        launch.clear_env = true;
        EnvSpec {
            id: "native".into(),
            name: zookeepr_app::vm::rail::NativeOs::CURRENT.name().into(),
            launch: Some(launch),
        }
    }

    /// This home's core as environment `id` named `name` (a second environment shown as a distro).
    pub(crate) fn spec_as(&self, id: &str, name: &str) -> EnvSpec {
        let mut spec = self.spec();
        spec.id = id.into();
        spec.name = name.into();
        if let Some(launch) = spec.launch.as_mut() {
            launch.label = name.into();
        }
        spec
    }

    /// Runs the `zookeepr` CLI against this home's core, with `extra` variables; its `result`.
    pub(crate) fn cli(&self, args: &[&str], extra: &[(&str, &str)]) -> serde_json::Value {
        cli(&self.env(), args, extra)
    }

    /// `zookeepr core restart`: the CLI stops this home's core and starts the new one itself, breaking it away from
    /// the caller's job (D10). A job that forbids breakaway refuses that (`breakaway_denied`), and the CI runner
    /// runs this test binary in one. On Windows the CLI therefore runs as the app runs its helpers: in a kill-on-close
    /// job of its own that allows breakaway (`win_job`), so the new core leaves it and stays only in the jobs
    /// around this process, as every core the app starts does.
    pub(crate) fn restart_core(&self) {
        let args = ["core", "restart"];
        let mut cmd = command(&self.env(), &args, &[]);
        #[cfg(windows)]
        let out = zookeepr_app::win_job::bridge_job().and_then(|job| {
            let child = zookeepr_app::win_job::spawn_in(&job, cmd.stdout(Stdio::piped()).stderr(Stdio::piped()))?;
            child.wait_with_output()
        });
        #[cfg(not(windows))]
        let out = cmd.output();
        reply(&args, out);
    }
}

pub(crate) type CoreEnv = Vec<(std::ffi::OsString, std::ffi::OsString)>;

/// Adds the `work` folder of the fake user home of the core `env` describes as a plain-folder project, where new
/// tabs open (no terminals outside projects, DECISIONS 2026-12-14); returns its path.
pub(crate) fn add_work_project(env: &CoreEnv) -> String {
    let home = env
        .iter()
        .find(|(k, _)| k == "HOME")
        .map(|(_, v)| PathBuf::from(v))
        .expect("HOME");
    let work = home.join("work");
    std::fs::create_dir_all(&work).expect("work dir");
    let work = work.to_str().expect("UTF-8").to_owned();
    untimed(|| cli(env, &["project", "add", "--folder", &work], &[]));
    work
}

/// True once the root has a current worktree.
pub(crate) fn has_worktree(r: &RootView, cx: &gpui::App) -> bool {
    r.projects().read(cx).tree().selected_id().is_some()
}

/// The `zookeepr` CLI with exactly the environment `env` plus `extra`; its `result`.
fn cli(env: &CoreEnv, args: &[&str], extra: &[(&str, &str)]) -> serde_json::Value {
    reply(args, command(env, args, extra).output())
}

/// The `zookeepr` CLI with `args` against the core `env` describes, with `extra` variables.
fn command(env: &CoreEnv, args: &[&str], extra: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(zookeepr_bin());
    cmd.args(args)
        .env_clear()
        .envs(env.iter().cloned())
        .envs(extra.iter().copied())
        .stdin(Stdio::null());
    cmd
}

/// The `result` of a CLI run that must have succeeded.
fn reply(args: &[&str], out: std::io::Result<std::process::Output>) -> serde_json::Value {
    let out = out.unwrap_or_else(|e| panic!("zookeepr {args:?}: {e}"));
    assert!(
        out.status.success(),
        "zookeepr {args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json reply");
    reply["result"].clone()
}

impl Drop for Home {
    fn drop(&mut self) {
        for pid in &self.pids {
            kill_pid(*pid);
        }
        remove_home(&self.root);
    }
}

/// The connected root view in a headless window.
pub(crate) struct App {
    pub(crate) driver: Driver,
    pub(crate) root: Entity<RootView>,
    /// Per environment id: its core's environment, for the CLI.
    pub(crate) cores: Vec<(String, CoreEnv)>,
}

impl App {
    pub(crate) fn open(home: &Home) -> App {
        App::open_with_config(home, None)
    }

    /// [`App::open`] with `config` as the app's `AppConfig` global (its `core.settings` follow reloads).
    pub(crate) fn open_with_config(home: &Home, config: Option<zookeepr_app::ui::window::AppConfig>) -> App {
        App::open_envs(vec![home.spec()], config)
    }

    /// The root connected to the environments `specs` (the first selected), with `config` as its `AppConfig`.
    pub(crate) fn open_envs(specs: Vec<EnvSpec>, config: Option<zookeepr_app::ui::window::AppConfig>) -> App {
        App::open_envs_with(specs, config, Settings::default())
    }

    /// [`App::open_envs`] pushing `settings` to every core (`core.settings`).
    pub(crate) fn open_envs_with(
        specs: Vec<EnvSpec>,
        config: Option<zookeepr_app::ui::window::AppConfig>,
        settings: Settings,
    ) -> App {
        let backend = Backend::NoGpu;
        let (mut cx, missing) = new_context(backend);
        // The palette text steps edit with the app's key bindings, as in production.
        cx.update(|cx| zookeepr_app::ui::text_input::bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
        if let Some(config) = config {
            cx.update(|cx| cx.set_global(config));
        }
        let notifies = Rc::new(std::cell::Cell::new(0));
        let mut root = None;
        let logical = (1000.0, 600.0);
        let window = Driver::open_view(&mut cx, logical, notifies.clone(), |window, cx| {
            let r = cx.new(|cx| RootView::new(UiState::default(), None, window, cx));
            root = Some(r.clone());
            r
        });
        let root = root.expect("root");
        let cores = specs
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    s.launch.as_ref().map(|l| l.env.clone()).unwrap_or_default(),
                )
            })
            .collect();
        cx.update_window(window, |_, window, cx| {
            root.update(cx, |root, cx| root.connect(specs, settings, window, cx))
        })
        .expect("connect");
        let fixture = fixture("conn-real-daemon");
        let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, logical, missing, notifies);
        App { driver, root, cores }
    }

    /// Makes sure the selected environment has a current worktree for new tabs (a tab lives in a project,
    /// DECISIONS 2026-12-14): without one, its core's home `work` folder is added as a project and becomes current.
    pub(crate) fn in_project(&mut self) {
        if self.read(has_worktree) {
            return;
        }
        let env = self
            .read(|r, _| r.selected_env().map(str::to_owned))
            .expect("connected");
        let core = &self
            .cores
            .iter()
            .find(|(id, _)| *id == env)
            .expect("the environment's core")
            .1;
        add_work_project(core);
        untimed(|| self.wait("the project's worktree", |a| a.read(has_worktree)));
    }

    pub(crate) fn read<R>(&mut self, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
        let root = self.root.clone();
        self.driver.cx.update(|cx| f(root.read(cx), cx))
    }

    /// Draws frames and lets the reader threads deliver until `done` holds.
    pub(crate) fn wait(&mut self, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        let start = Instant::now();
        loop {
            self.driver.capture();
            if done(self) {
                return;
            }
            if start.elapsed() >= PATIENCE {
                let state = self.read(|r, cx| {
                    let held = r
                        .active_tab()
                        .and_then(|id| r.terminal_view(id))
                        .map(|v| v.read(cx).input_held());
                    format!(
                        "phase {:?}, tabs {:?}, active {:?}, held {held:?}",
                        r.phase(),
                        r.tab_ids(cx),
                        r.active_tab()
                    )
                });
                let screen = self.screen();
                panic!("timed out waiting for {what}: {state}, screen {screen:?}");
            }
            std::thread::sleep(POLL);
        }
    }

    pub(crate) fn phase(&mut self) -> Option<Phase> {
        self.read(|r, _| r.phase())
    }

    fn banner(&mut self) -> Option<Banner> {
        let root = self.root.clone();
        self.driver
            .cx
            .update_window(self.driver.window, |_, _, cx| root.update(cx, |r, cx| r.banner(cx)))
            .expect("banner")
    }

    /// Waits until the selected environment is subscribed and listed, not only welcomed: a core drops an app-only
    /// request (`terminal new --focus`) while no subscribed app is attached.
    pub(crate) fn connected(&mut self, home: &mut Home) -> u32 {
        self.wait("the core's welcome and snapshot", |a| {
            a.phase() == Some(Phase::Connected) && a.read(|r, _| r.listed())
        });
        let pid = self.read(|r, _| r.core_pid()).expect("core pid");
        home.pids.push(pid);
        pid
    }

    /// The mirror text of the visible tab.
    pub(crate) fn screen(&mut self) -> Option<String> {
        self.read(|r, cx| {
            let id = r.active_tab()?;
            let view = r.terminal_view(id)?;
            view.read(cx).text(40).ok()
        })
    }

    fn paints(&mut self) -> u64 {
        self.read(|r, cx| {
            r.active_tab()
                .and_then(|id| r.terminal_view(id))
                .map_or(0, |v| v.read(cx).paints())
        })
    }

    /// Opens a tab with `Ctrl+Shift+T`, types `command` as soon as the tab shows (keys typed before its attach
    /// painted wait for the paint) and waits for `want` on a line of its own.
    pub(crate) fn new_tab_and_run(&mut self, command: &str, want: &str) {
        self.new_tab_by_and_run("ctrl-shift-t", command, want);
    }

    /// [`Self::new_tab_and_run`] with the tab opened by the keystrokes `keys`.
    pub(crate) fn new_tab_by_and_run(&mut self, keys: &str, command: &str, want: &str) {
        self.in_project();
        let before = self.read(|r, cx| r.tab_ids(cx));
        self.driver.keys(keys);
        self.wait("the new tab", |a| {
            a.read(|r, _| r.active_tab().is_some_and(|id| !before.iter().any(|b| b == id)))
        });
        self.driver.type_text(command).keys("enter");
        self.wait(&format!("{want:?} on screen"), |a| {
            a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == want))
        });
        assert!(self.paints() > 0, "the terminal painted");
    }
}

/// A real core: open the root, create a terminal, type `echo hi`, see `hi` painted.
#[test]
fn real_daemon_new_tab_echo_hi() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    assert_eq!(app.banner(), None);
    app.new_tab_and_run("echo hi", "hi");
    let tabs = app.read(|r, cx| r.tab_ids(cx));
    assert_eq!(tabs.len(), 1, "{tabs:?}");
}

/// A real core with a project and the tree cursor on the project's row (no worktree row): the new-tab chord opens
/// a shell in the project's worktree, not a "a terminal belongs to a project" refusal.
#[test]
fn real_daemon_new_tab_with_the_cursor_on_a_project_row() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.in_project();
    app.driver.keys("ctrl-shift-e up");
    let on_project = app.read(|r, cx| {
        matches!(
            r.projects().read(cx).tree().cursor(),
            Some(zookeepr_app::vm::tree::RowKey::Project(_))
        )
    });
    assert!(on_project, "the cursor is on the project row");
    app.new_tab_and_run("echo hi", "hi");
    assert_eq!(app.banner(), None, "no refusal notice");
    assert_eq!(app.read(|r, cx| r.tab_ids(cx)).len(), 1);
}

/// A terminal whose program starts again under the same id in the same daemon run (an early-exit retry of an agent,
/// `agent resume` of an exited one) takes its visible tab back: the daemon dropped the old program's stream, so the
/// root attaches the running terminal again, the tab shows its fresh PTY output and keystrokes reach it.
#[test]
fn real_daemon_relaunched_visible_tab_shows_the_fresh_program() {
    let mut home = Home::new();
    home.fake_claude();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let project = home.add_project();
    let spawned = home.cli(
        &[
            "agent",
            "spawn",
            "claude",
            "--focus",
            "--cwd",
            project.to_str().expect("UTF-8"),
        ],
        &[],
    );
    let id = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
    app.wait("the agent's tab showing it", |a| {
        a.read(|r, _| r.active_tab().map(str::to_owned)).as_deref() == Some(id.as_str())
            && a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "up"))
    });
    let running = |a: &mut App, id: &str| {
        a.read(|r, _| {
            r.terminals()
                .iter()
                .find(|t| t.id.as_str() == id)
                .map(|t| (t.running, t.exit_code))
        })
    };
    app.driver.type_text("exit 1").keys("enter");
    app.wait("the exit", |a| running(a, &id) == Some((false, Some(1))));
    home.cli(&["agent", "resume", &id], &[]);
    app.wait("the program running again", |a| {
        running(a, &id).is_some_and(|(running, _)| running)
    });
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned)).as_deref(),
        Some(id.as_str()),
        "the same tab stays visible"
    );
    app.driver.type_text("echo fresh").keys("enter");
    app.wait("output of the new program", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "fresh"))
    });
}

/// AC-STATE-08, AC-STATE-10 against a real core: `kill -9` of the core freezes the window behind the reconnect
/// banner; the app respawns `core connect` (which autostarts a new core), the banner goes away, and a new tab
/// works.
#[test]
fn real_daemon_reconnect_after_kill() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    kill_pid(first);
    app.wait("the disconnect", |a| {
        matches!(a.phase(), Some(Phase::Disconnected { .. })) || a.read(|r, _| r.core_pid()) != Some(first)
    });
    if matches!(app.phase(), Some(Phase::Disconnected { .. })) {
        assert_eq!(app.banner().map(|b| b.key()), Some("disconnected"));
    }
    app.wait("the reconnect", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
    });
    let second = app.read(|r, _| r.core_pid()).expect("new core");
    home.pids.push(second);
    assert_eq!(app.banner(), None, "the banner clears on reconnect");
    app.new_tab_and_run("echo two", "two");
}

/// I8 (E2E-31): a close dialog open when the core dies goes with it, as Cancel. What it confirms could not reach
/// that core, and the core the app reconnects to resumes the tab without the program it asked about.
#[cfg(target_os = "linux")]
#[test]
fn real_daemon_kill_closes_the_open_close_dialog() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    app.driver.type_text("sleep 30").keys("enter");
    let start = Instant::now();
    while !home
        .cli(&["terminal", "list"], &[])
        .as_array()
        .is_some_and(|ts| ts.iter().any(|t| t["id"] == tab.as_str() && t["foreground"] == "sleep"))
    {
        assert!(start.elapsed() < PATIENCE, "sleep never came to the front");
        std::thread::sleep(POLL);
    }
    app.driver.keys("ctrl-shift-w");
    app.wait("the close dialog", |a| a.read(|r, cx| r.dialog(cx).is_some()));
    kill_pid(first);
    app.wait("the reconnect", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
    });
    home.pids.extend(app.read(|r, _| r.core_pid()));
    assert_eq!(
        app.read(|r, _| r.active_tab().map(str::to_owned)),
        Some(tab),
        "the tab is resumed"
    );
    assert!(app.read(|r, cx| r.dialog(cx).is_none()), "the dialog outlived its core");
}

/// `core restart` with a shell tab shown: the old core closes the tab's stream before its link ends, and the new one
/// resumes the shell under the same id. Once the app is subscribed again the visible tab is attached again: its
/// paint arrives and what is typed reaches the resumed shell (no dead view waiting for a `Relaunched`).
#[test]
fn real_daemon_core_restart_reattaches_the_visible_tab() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    let first = app.connected(&mut home);
    app.new_tab_and_run("echo one", "one");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    home.restart_core();
    app.wait("the new core", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
    });
    home.pids.extend(app.read(|r, _| r.core_pid()));
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), Some(tab));
    app.wait("the reattached tab's paint", |a| {
        a.read(|r, cx| {
            r.active_tab()
                .and_then(|id| r.terminal_view(id))
                .is_some_and(|v| !v.read(cx).input_held())
        })
    });
    app.driver.type_text("echo two").keys("enter");
    app.wait("`two` from the resumed shell", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "two"))
    });
}

/// A tab shown before any terminal view fitted the window (the first one after a launch or a relaunch) attaches at
/// the grid its view fits, not at a default 80×24: its program is not resized there and back (a shell redrawing its
/// wrapped prompt for that round trip erased the line above it), and the core's spawn grid (`display.set`,
/// AC-AGENT-34) is the window's at once.
#[test]
fn real_daemon_first_attach_asks_for_the_window_grid() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let work = add_work_project(&home.env());
    app.wait("the project's worktree", |a| a.read(has_worktree));
    let id = |made: serde_json::Value| made["id"].as_str().expect("terminal id").to_owned();
    let shown = id(home.cli(&["terminal", "new", "--focus", "--cwd", &work], &[]));
    app.wait("the shown tab's paint", |a| {
        a.read(|r, cx| {
            r.active_tab() == Some(shown.as_str())
                && r.terminal_view(&shown)
                    .is_some_and(|v| v.read(cx).paints() > 0 && !v.read(cx).input_held())
        })
    });
    let fitted = app
        .read(|r, cx| r.terminal_view(&shown).map(|v| v.read(cx).grid()))
        .expect("the shown tab's view");
    assert_ne!(fitted, (80, 24), "the window's grid is not the default");
    let later = id(home.cli(&["terminal", "new", "--cwd", &work], &[]));
    let read = home.cli(&["terminal", "read", &later], &[]);
    assert_eq!(
        (read["cols"].as_u64(), read["rows"].as_u64()),
        (Some(u64::from(fitted.0)), Some(u64::from(fitted.1))),
        "the attach reported the window's grid"
    );
}

/// AC-TRAY-25 (with AC-CORE-38's exit): a second `zookeepr-app` in the same home finds `app.lock` held, sends
/// `app.activate` through the native core, and exits 0 within 2 s; this app raises its window once.
#[test]
fn ac_tray_25_second_launch_activates_the_first() {
    let mut home = Home::new();
    let lock = instance::acquire(&home.state()).expect("app.lock");
    assert!(matches!(lock, Instance::Primary(_)), "this test is app A");
    let mut app = App::open(&home);
    app.connected(&mut home);
    // The core hands `app.activate` only to an app that has subscribed, which `Connected` (the welcome) does not
    // imply yet: a project the CLI adds reaches the app only once it has.
    let probe = home.root.join("fakehome").join("probe");
    std::fs::create_dir_all(&probe).expect("probe dir");
    let added = Command::new(zookeepr_bin())
        .args(["project", "add", "--folder"])
        .arg(&probe)
        .env_clear()
        .envs(home.env())
        .stdin(Stdio::null())
        .output()
        .expect("zookeepr project add");
    assert!(
        added.status.success(),
        "project add: {}",
        String::from_utf8_lossy(&added.stdout)
    );
    app.wait("the app's subscription", |a| {
        a.read(|r, cx| !r.projects().read(cx).tree().projects().is_empty())
    });
    assert_eq!(app.read(|r, _| r.activations()), 0);
    let started = Instant::now();
    let mut second = Command::new(env!("CARGO_BIN_EXE_zookeepr-app"))
        .env_clear()
        .envs(home.env())
        .stdin(Stdio::null())
        .spawn()
        .expect("second launch");
    let status = loop {
        if let Some(status) = second.try_wait().expect("try_wait") {
            break status;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the second launch did not exit within 2 s"
        );
        app.driver.capture();
        std::thread::sleep(POLL);
    };
    assert!(status.success(), "second launch: {status}");
    app.wait("the activation", |a| a.read(|r, _| r.activations()) == 1);
    drop(lock);
}

/// The `zookeepr` the app finds beside its executable is the one this suite runs.
#[test]
fn the_app_finds_zookeepr_beside_its_executable() {
    let app = Path::new(env!("CARGO_BIN_EXE_zookeepr-app"));
    let found = zookeepr_app::conn::locate_zookeepr(Some(app), None);
    if std::env::var_os("ZOOKEEPR_TEST_BIN_DIR").is_none() {
        assert_eq!(found, Some(zookeepr_bin()));
    }
}
