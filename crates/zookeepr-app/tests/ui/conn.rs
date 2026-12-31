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
use std::sync::{Condvar, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity};
use zookeepr_app::conn::Launch;
use zookeepr_app::conn::Wire;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::conn::instance::{self, Instance};
use zookeepr_app::conn::mirror::{ByteSource as _, InputSink as _, MirrorFeed, StreamPort, StreamSink};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::conn_state::{Banner, Phase};
use zookeepr_app::vm::keymap::Keymap;
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::frame::{Decoder, Kind, Origin};
use zookeepr_proto::msg::Settings;

use crate::harness::{
    Backend, case, core_env, fake_harnesses, kill_pid, remove_home,
    render::{Driver, new_context},
    report::untimed,
    scenario::Fixture,
    test_home, with_fakebin, zookeepr_bin,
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
        config: String::new(),
        step: Vec::new(),
    }
}

/// A temp `ZOOKEEPR_HOME` (short, for the socket path limit) with a fake `HOME`; what runs for it ends on drop.
pub(crate) struct Home {
    pub(crate) root: PathBuf,
    pub(crate) pids: Vec<u32>,
    /// The core turn; a second home of the same scenario ([`Home::beside`]) shares its first home's.
    _turn: Option<CoreTurn>,
}

/// Real cores running at a time: the scenarios share the machine with the pixel suite's timing budgets, but they
/// mostly wait on process start-up and shell output, so one at a time would leave the suite's threads idle behind
/// them.
const CORE_TURNS: usize = 4;

/// Turns taken, and the wake-up of a case waiting for one.
static TURNS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One of the [`CORE_TURNS`]; given back on drop.
struct CoreTurn;

impl CoreTurn {
    fn take() -> CoreTurn {
        let (taken, freed) = &TURNS;
        let mut taken = freed
            .wait_while(taken.lock().unwrap_or_else(PoisonError::into_inner), |n| {
                *n >= CORE_TURNS
            })
            .unwrap_or_else(PoisonError::into_inner);
        *taken += 1;
        CoreTurn
    }
}

impl Drop for CoreTurn {
    fn drop(&mut self) {
        let (taken, freed) = &TURNS;
        *taken.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        freed.notify_one();
    }
}

impl Home {
    pub(crate) fn new() -> Home {
        // Waiting for another case's core is not this case's own work (TEST-PLAN §8).
        let turn = untimed(CoreTurn::take);
        let mut home = Home::beside_turn();
        home._turn = Some(turn);
        home
    }

    /// A second home in the turn of a [`Home::new`] the caller holds: the core of a second environment.
    pub(crate) fn beside(_first: &Home) -> Home {
        Home::beside_turn()
    }

    fn beside_turn() -> Home {
        let root = test_home();
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        Home {
            root,
            pids: Vec::new(),
            _turn: None,
        }
    }

    /// Ends every process this home started. `core stop` stops the core, its terminals and their PTY holders, which
    /// outlive a core a case killed: the CLI finds them by the home's records and starts a core to stop them. Only
    /// when it fails (nothing runs, or the core hangs) are the recorded cores killed by id.
    fn end_processes(&self) {
        let stop = starts_a_core(command(&self.env(), &["core", "stop"], &[]));
        if !stop.is_ok_and(|out| out.status.success()) {
            for pid in &self.pids {
                kill_pid(*pid);
            }
        }
    }

    #[cfg(unix)]
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The user's home of its core.
    #[cfg(unix)]
    pub(crate) fn user(&self) -> PathBuf {
        self.root.join("fakehome")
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
        with_fakebin(core_env(&self.root, &self.root.join("fakehome")), &self.root)
    }

    /// The fake harnesses `names`, not set up yet, for a core that has not started ([`fake_harnesses`]).
    pub(crate) fn harnesses(&self, names: &[&str]) -> zookeepr_testkit::FakeHarness {
        fake_harnesses(&self.root, &self.root.join("fakehome"), names)
    }

    /// Installs a fake `claude` ([`Self::harnesses`]), whose setup the user declined: a launch prints `up` and exits
    /// 1 once `exit 1` is typed; a resume prints `resumed` when it starts and `fresh` once `echo fresh` is typed,
    /// then stays.
    pub(crate) fn fake_claude(&self) {
        self.fake_claude_launch("print up\nwait input exit 1\nexit 1\n");
    }

    /// [`Self::fake_claude`] with `launch` as the script of a fresh launch.
    pub(crate) fn fake_claude_launch(&self, launch: &str) {
        std::fs::create_dir_all(self.state()).expect("state dir");
        std::fs::write(self.state().join("setup.json"), r#"{"version":1,"answer":"not_now"}"#).expect("setup.json");
        let fake = self.harnesses(&["claude"]);
        fake.plan(
            "[default]\nscript = \"up.zkfake\"\n\n[[launch]]\nharness = \"claude\"\nargv = [\"--resume\", \"*\"]\n\
             script = \"fresh.zkfake\"\n",
        );
        // Typed text may reach the fake before it waits (the terminal in line mode then hands over `\n`, not `\r`).
        fake.script("up.zkfake", launch);
        // `resumed` tells the test the program is up: text typed before it reaches the terminal while it is still
        // in line mode, which echoes part of it on the line `fresh` is then printed after.
        fake.script(
            "fresh.zkfake",
            "print resumed\nwait input echo fresh\nprint fresh\nwait ctl\n",
        );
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

    /// Starts this home's core without an app ([`starts_a_core`]).
    pub(crate) fn start_core(&self) {
        let args = ["project", "list"];
        reply(&args, starts_a_core(command(&self.env(), &args, &[])));
    }

    /// `zookeepr core restart`: the CLI stops this home's core and starts the new one itself ([`starts_a_core`]).
    pub(crate) fn restart_core(&self) {
        let args = ["core", "restart"];
        reply(&args, starts_a_core(command(&self.env(), &args, &[])));
    }
}

/// The output of `cmd`, a CLI run that may start a core itself, breaking it away from the caller's job (D10). A job
/// that forbids breakaway refuses that (`breakaway_denied`), and the CI runner runs this test binary in one. On
/// Windows the CLI therefore runs as the app runs its helpers: in a kill-on-close job of its own that allows
/// breakaway (`win_job`), so the new core leaves it and stays only in the jobs around this process, as every core the
/// app starts does.
fn starts_a_core(mut cmd: Command) -> std::io::Result<std::process::Output> {
    #[cfg(windows)]
    {
        let job = zookeepr_app::win_job::bridge_job()?;
        let child = zookeepr_app::win_job::spawn_in(&job, cmd.stdout(Stdio::piped()).stderr(Stdio::piped()))?;
        child.wait_with_output()
    }
    #[cfg(not(windows))]
    cmd.output()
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
    let args = ["project", "add", "--folder", &work];
    untimed(|| reply(&args, starts_a_core(command(env, &args, &[]))));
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
    /// Also after a panic.
    fn drop(&mut self) {
        // Stopping what the case started is not the case's own work (TEST-PLAN §8).
        untimed(|| {
            self.end_processes();
            remove_home(&self.root);
        });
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
        App::open_in(specs, config, settings, Backend::NoGpu, (1000.0, 600.0))
    }

    /// In a window of `logical` px that `backend` draws.
    pub(crate) fn open_in(
        specs: Vec<EnvSpec>,
        config: Option<zookeepr_app::ui::window::AppConfig>,
        settings: Settings,
        backend: Backend,
        logical: (f32, f32),
    ) -> App {
        App::open_as_left(UiState::default(), specs, config, settings, backend, logical)
    }

    /// As the app before left its `ui.json`.
    pub(crate) fn open_as_left(
        ui: UiState,
        specs: Vec<EnvSpec>,
        config: Option<zookeepr_app::ui::window::AppConfig>,
        settings: Settings,
        backend: Backend,
        logical: (f32, f32),
    ) -> App {
        let (mut cx, missing) = new_context(backend);
        // The palette text steps edit with the app's key bindings, as in production.
        cx.update(|cx| zookeepr_app::ui::text_input::bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
        if let Some(config) = config {
            cx.update(|cx| cx.set_global(config));
        }
        let notifies = Rc::new(std::cell::Cell::new(0));
        let mut root = None;
        let window = Driver::open_view(&mut cx, logical, notifies.clone(), |window, cx| {
            let r = cx.new(|cx| RootView::new(ui, None, window, cx));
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

    /// [`Home::cli`] while the app goes on: a command that asks the app for something (`--focus`) waits for its answer, two
    /// seconds long when nobody runs it.
    pub(crate) fn cli(&mut self, home: &Home, args: &[&str]) -> serde_json::Value {
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| home.cli(args, &[]));
            self.wait("the command's answer", |_| asked.is_finished());
            asked.join().unwrap_or_else(|why| std::panic::resume_unwind(why))
        })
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
                        "phase {:?}, told {:?}, tabs {:?}, active {:?}, held {held:?}",
                        r.phase(),
                        r.notice().map(|notice| &notice.text),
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

    pub(crate) fn banner(&mut self) -> Option<Banner> {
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

#[path = "conn/real_daemon.rs"]
mod real_daemon;
#[path = "conn/teardown.rs"]
mod teardown;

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

/// The app takes the `zookeepr` beside its executable.
#[test]
fn the_app_finds_zookeepr_beside_its_executable() {
    let app = Path::new(env!("CARGO_BIN_EXE_zookeepr-app"));
    let beside = app.with_file_name(format!("zookeepr{}", std::env::consts::EXE_SUFFIX));
    assert_eq!(zookeepr_app::conn::locate_zookeepr(Some(app), None), Some(beside));
}
