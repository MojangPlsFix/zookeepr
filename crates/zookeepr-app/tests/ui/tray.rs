//! TRAY area (M1.U23, M1.U24; D12): close-to-tray against a REAL daemon. The app's [`TrayApp`] owns the root and
//! its connection to a `zookeepr` core autostarted under a temp `ZOOKEEPR_HOME` (as in `conn.rs`); the headless
//! platform stands in for the window system and the tray icon is a drop flag, so the tests see the window and
//! terminal views dropped, the connection kept, and which way the app went out.
//!
//! The pure rules (AC-CORE-40, AC-TRAY-02, AC-TRAY-05, AC-TRAY-10, AC-TRAY-24) are unit tests in `vm/tray.rs` and
//! `vm/autostart.rs`; the StatusNotifierItem over a private D-Bus is `tests/tray_dbus.rs`.
//!
//! These scenarios wait on process start-up and shell output, so they are plain tests outside the per-case
//! `max_test_ms` budget (TEST-PLAN §8); every wait has a deadline and polls in 10 ms steps.

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyWindowHandle, App, Bounds, Entity, HeadlessAppContext, Keystroke, WindowBounds, WindowOptions, point, px, size,
};
use zookeepr_app::conn::Launch;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::conn::instance;
use zookeepr_app::tray_sys::TrayEvent;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::tray::{self, TrayApp};
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::close::{QuitProgress, TrayCommand, TrayHost};
use zookeepr_app::vm::config::{ConfigFs, ConfigPaths, Stamp, StdFs};
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::layout::{self, Platform};

use crate::harness::{Backend, core_env, kill_pid, remove_home, render::new_context, test_home, zookeepr_bin};

const PATIENCE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(10);

/// One real core at a time (shared with nothing else in this module).
static ONE_CORE: Mutex<()> = Mutex::new(());

/// A temp `ZOOKEEPR_HOME` with a fake `HOME`; its cores are killed on drop.
struct Home {
    root: PathBuf,
    pids: Vec<u32>,
    _one: MutexGuard<'static, ()>,
}

impl Home {
    fn new() -> Home {
        let guard = ONE_CORE.lock().unwrap_or_else(PoisonError::into_inner);
        let root = test_home(false);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        Home {
            root,
            pids: Vec::new(),
            _one: guard,
        }
    }

    fn env(&self) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        core_env(&self.root, &self.root.join("fakehome"))
    }

    fn launch(&self) -> Launch {
        let mut launch = Launch::native(zookeepr_bin());
        launch.env = self.env();
        launch.clear_env = true;
        launch
    }

    fn spec(&self) -> EnvSpec {
        EnvSpec {
            id: "native".into(),
            name: zookeepr_app::vm::rail::NativeOs::CURRENT.name().into(),
            launch: Some(self.launch()),
        }
    }

    /// Adds `<root>/project` as a folder project of the running core and returns it: a terminal belongs to a
    /// project (2026-12-14), so `terminal new` passes it as `--cwd`.
    fn add_project(&self) -> PathBuf {
        let dir = self.root.join("project");
        std::fs::create_dir_all(&dir).expect("project dir");
        self.cli(&["project", "add", "--folder", dir.to_str().expect("UTF-8")]);
        dir
    }

    /// `zookeepr <args>` in this home: its JSON `result`.
    fn cli(&self, args: &[&str]) -> serde_json::Value {
        let out = Command::new(zookeepr_bin())
            .args(args)
            .env_clear()
            .envs(self.env())
            .stdin(Stdio::null())
            .output()
            .expect("zookeepr");
        let text = String::from_utf8_lossy(&out.stdout);
        let value: serde_json::Value =
            serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("{args:?}: {e}: {text:?}"));
        assert_eq!(value["ok"], true, "{args:?}: {value}");
        value["result"].clone()
    }

    fn core_status(&self) -> serde_json::Value {
        self.cli(&["core", "status"])
    }

    /// This home's `config.toml` folder (the app's config in these tests) and state dir.
    fn config_paths(&self) -> ConfigPaths {
        ConfigPaths::new(&self.root.join("app-config"), &self.root.join("app-state"))
    }

    /// The core's `core.json` (`settings` is the last `core.settings` it got).
    fn core_json(&self) -> serde_json::Value {
        let mut env = layout::Env::new();
        let home = self.root.to_str().expect("utf-8 home");
        env.insert("ZOOKEEPR_HOME", home);
        let platform = if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Linux
        };
        let state = layout::state_dir(platform, &env, home).expect("state dir");
        std::fs::read(state.join("core.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(serde_json::Value::Null)
    }
}

/// [`StdFs`] counting the reads of `config.toml`.
#[derive(Clone, Default)]
struct CountingFs(Rc<Cell<usize>>);

impl ConfigFs for CountingFs {
    fn mtime(&self, path: &Path) -> io::Result<Stamp> {
        StdFs.mtime(path)
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        self.0.set(self.0.get() + 1);
        StdFs.read(path)
    }

    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        StdFs.create_new(path, contents)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        for pid in &self.pids {
            kill_pid(*pid);
        }
        remove_home(&self.root);
    }
}

/// Stands in for the tray icon: set when the app removes it on its way out.
struct Icon(Arc<AtomicBool>);

impl Drop for Icon {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn options(_: &UiState, _: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(1000.0), px(600.0)),
        ))),
        focus: false,
        show: false,
        ..Default::default()
    }
}

/// The app under test.
struct Tray {
    cx: HeadlessAppContext,
    app: Entity<TrayApp>,
    /// The icon was removed: the app went out through `Exit`.
    exited: Arc<AtomicBool>,
}

impl Tray {
    fn start(home: &Home, background: bool, host: TrayHost) -> Tray {
        let config = AppConfig::new(Box::new(StdFs), home.config_paths(), Vec::new());
        Tray::start_with(home, background, host, config)
    }

    fn start_with(home: &Home, background: bool, host: TrayHost, config: AppConfig) -> Tray {
        let (mut cx, _) = new_context(Backend::NoGpu);
        let exited = Arc::new(AtomicBool::new(false));
        let icon = Icon(exited.clone());
        let spec = home.spec();
        let app = cx.update(|cx| {
            TrayApp::start(
                cx,
                tray::Launch {
                    background,
                    host,
                    ui: UiState::default(),
                    store: None,
                    first_run: false,
                    envs: vec![spec],
                    options,
                    icon: Some(Box::new(icon)),
                    config,
                },
            )
        });
        Tray { cx, app, exited }
    }

    fn root(&mut self) -> Entity<RootView> {
        let app = self.app.clone();
        self.cx.update(|cx| app.read(cx).root().clone())
    }

    fn window(&mut self) -> Option<AnyWindowHandle> {
        let app = self.app.clone();
        self.cx.update(|cx| app.read(cx).window())
    }

    fn windows(&mut self) -> usize {
        self.cx.update(|cx| cx.windows().len())
    }

    fn read<R>(&mut self, f: impl FnOnce(&RootView, &App) -> R) -> R {
        let root = self.root();
        self.cx.update(|cx| f(root.read(cx), cx))
    }

    fn phase(&mut self) -> Option<Phase> {
        self.read(|r, _| r.phase())
    }

    /// Lets the reader threads deliver and draws the window (when one exists) until `done` holds.
    fn wait(&mut self, what: &str, mut done: impl FnMut(&mut Tray) -> bool) {
        let start = Instant::now();
        loop {
            self.cx.run_until_parked();
            if let Some(window) = self.window() {
                let _ = self.cx.update_window(window, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
            }
            if done(self) {
                return;
            }
            let phase = self.phase();
            assert!(
                start.elapsed() < PATIENCE,
                "timed out waiting for {what} (phase {phase:?})"
            );
            std::thread::sleep(POLL);
        }
    }

    fn connected(&mut self, home: &mut Home) -> u32 {
        self.wait("the core's welcome", |t| t.phase() == Some(Phase::Connected));
        let pid = self.read(|r, _| r.core_pid()).expect("core pid");
        home.pids.push(pid);
        pid
    }

    /// The window gained focus.
    fn focus(&mut self) {
        let app = self.app.clone();
        self.cx.update(|cx| app.update(cx, |app, cx| app.on_window_focus(cx)));
        self.cx.run_until_parked();
    }

    fn tray(&mut self, command: TrayCommand) {
        let app = self.app.clone();
        self.cx
            .update(|cx| app.update(cx, |app, cx| app.on_tray(TrayEvent::Command(command), cx)));
        self.cx.run_until_parked();
    }

    fn close_window(&mut self) {
        let window = self.window().expect("a window to close");
        self.cx
            .update_window(window, |_, window, _| window.remove_window())
            .expect("close");
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &[&'static str]) {
        let window = self.window().expect("a window for keys");
        for key in keys {
            let stroke = Keystroke::parse(key).expect("keystroke");
            self.cx
                .update_window(window, |_, window, cx| window.dispatch_keystroke(stroke, cx))
                .expect("keys");
            self.cx.run_until_parked();
        }
    }

    fn run_action(&mut self, id: &str) {
        let window = self.window().expect("a window");
        let root = self.root();
        self.cx
            .update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| r.run_action(id, window, cx))
            })
            .expect("action");
    }

    /// A shell tab in the window, painted.
    fn new_tab(&mut self, home: &Home) -> String {
        // A tab opens in the selected worktree, so the core needs a project the panel has selected.
        home.add_project();
        self.wait("a selected worktree", |t| t.read(|r, cx| r.selected_worktree(cx).is_some()));
        self.run_action("tab.new");
        self.wait("the new tab's paint", |t| {
            t.read(|r, cx| {
                r.active_tab()
                    .and_then(|id| r.terminal_view(id))
                    .is_some_and(|v| !v.read(cx).input_held())
            })
        });
        self.read(|r, _| r.active_tab().map(str::to_owned)).expect("active tab")
    }
}

/// AC-TRAY-01, AC-TRAY-03 (Open), AC-CORE-40 (a, b), AC-CORE-41 (headless form), AC-PKG-20 (headless form): the
/// login launch is tray-only and connected; Open shows the window; closing it drops the window and its terminal
/// view but keeps the same connection, which still handles events: a terminal made meanwhile shows up as a tab
/// on reopen and `app.activate` (a second launch) reopens the window. The previous tab is selected again.
#[test]
fn ac_tray_01_close_to_tray_keeps_the_connection_and_reopens() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    let pid = t.connected(&mut home);
    assert_eq!(t.windows(), 0, "the login launch is tray-only");
    assert_eq!(home.core_status()["app_attached"], true);
    t.tray(TrayCommand::Open);
    t.wait("the window", |t| t.window().is_some());
    let tab = t.new_tab(&home);
    let view = t.read(|r, _| r.terminal_view(&tab)).expect("view").downgrade();

    // Close: zero windows, the terminal view (and its glyph atlas with the window) gone, the connection kept.
    t.close_window();
    assert_eq!(t.windows(), 0);
    assert!(t.window().is_none());
    assert!(!t.read(|r, _| r.has_window()));
    assert!(view.upgrade().is_none(), "the terminal view is dropped with the window");
    assert!(!t.exited.load(Ordering::SeqCst), "the app keeps running");
    assert_eq!(t.phase(), Some(Phase::Connected));
    assert_eq!(t.read(|r, _| r.core_pid()), Some(pid));
    let status = home.core_status();
    assert_eq!(
        (status["app_attached"].clone(), status["pid"].clone()),
        (true.into(), pid.into())
    );

    // Events while tray-only: a CLI-made terminal, then a second launch's `app.activate` reopens the window.
    let dir = home.add_project();
    let made = home.cli(&["terminal", "new", "--cwd", dir.to_str().expect("UTF-8")]);
    let made = made["id"].as_str().expect("terminal id").to_owned();
    let activated = instance::activate(&home.launch(), instance::ACTIVATE_TIMEOUT).expect("app.activate");
    assert!(activated, "the core had an app to activate");
    t.wait("the window reopened by app.activate", |t| t.window().is_some());
    t.wait("both tabs", |t| {
        let tabs = t.read(|r, cx| r.tab_ids(cx));
        tabs.contains(&tab) && tabs.contains(&made)
    });
    assert_eq!(
        t.read(|r, _| r.active_tab().map(str::to_owned)),
        Some(tab.clone()),
        "the previous selection"
    );
    t.wait("the reattached tab's paint", |t| {
        t.read(|r, cx| r.terminal_view(&tab).is_some_and(|v| !v.read(cx).input_held()))
    });
    assert_eq!(t.read(|r, _| r.core_pid()), Some(pid), "no new core, no reconnect");
    assert_eq!(t.phase(), Some(Phase::Connected));

    // Close and Open again from the tray.
    t.close_window();
    assert_eq!(t.windows(), 0);
    t.tray(TrayCommand::Open);
    t.wait("the window reopened by Open", |t| {
        t.window().is_some() && t.windows() == 1
    });
    t.tray(TrayCommand::Open);
    assert_eq!(t.windows(), 1, "Open with a window only raises it");
    assert!(!t.exited.load(Ordering::SeqCst));
}

/// AC-TRAY-03 (Quit), AC-CORE-40 (c), AC-CORE-42 (headless form): Quit from tray-only exits and sends no stop;
/// the core keeps its pid and terminals.
#[test]
fn ac_tray_03_quit_leaves_the_core_running() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    let pid = t.connected(&mut home);
    let dir = home.add_project();
    home.cli(&["terminal", "new", "--cwd", dir.to_str().expect("UTF-8")]);
    t.tray(TrayCommand::Quit);
    assert!(t.exited.load(Ordering::SeqCst), "Quit exits");
    assert_eq!(t.read(|r, _| r.quit_progress()), None, "no core.stop");
    let status = home.core_status();
    assert_eq!(status["running"], true);
    assert_eq!(status["pid"], pid);
    assert_eq!(status["live_terminals"], 1);
}

/// AC-TRAY-03 (Quit and stop all terminals), AC-CORE-40 (d), AC-CORE-43 (headless form): from tray-only the
/// window opens with the confirmation; confirming stops the core, and the app exits once it answered.
#[test]
fn ac_tray_03_quit_and_stop_all_from_the_tray() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    let dir = home.add_project();
    home.cli(&["terminal", "new", "--cwd", dir.to_str().expect("UTF-8")]);
    t.tray(TrayCommand::QuitAndStop);
    t.wait("the window with the confirmation", |t| t.window().is_some());
    assert_eq!(
        t.read(|r, _| r.quit_progress()),
        None,
        "nothing stops before the confirmation"
    );
    // Cancel has focus; Tab moves to the action.
    t.keys(&["tab", "enter"]);
    t.wait("every core's answer", |t| {
        t.read(|r, _| r.quit_progress()) == Some(QuitProgress::Exit)
    });
    let start = Instant::now();
    while home.core_status()["running"] != false {
        assert!(start.elapsed() < PATIENCE, "the core did not exit");
        std::thread::sleep(POLL);
    }
}

/// AC-PROTO-46 (app form), AC-PROTO-41: the core gets `core.settings` from `config.toml` on connect; a focus gain
/// with the file unchanged reads nothing; after the file changed (new mtime) one focus gain reads it once and the
/// core gets the new settings; the next focus gain reads nothing again.
#[test]
fn focus_reload_pushes_core_settings_once() {
    let mut home = Home::new();
    let paths = home.config_paths();
    std::fs::create_dir_all(paths.file().parent().expect("config dir")).expect("config dir");
    std::fs::write(paths.file(), "[terminal]\nscrollback_lines = 1000\n").expect("config.toml");
    let reads = CountingFs::default();
    let config = AppConfig::new(Box::new(reads.clone()), paths.clone(), Vec::new());
    let mut t = Tray::start_with(&home, true, TrayHost::Present, config);
    t.connected(&mut home);
    let lines = |home: &Home| home.core_json()["settings"]["scrollback"]["lines"].as_u64();
    t.wait("the connect push", |_| lines(&home) == Some(1000));
    assert_eq!(reads.0.get(), 1, "read once at start");

    t.focus();
    assert_eq!(reads.0.get(), 1, "unchanged mtime: nothing read");

    std::fs::write(paths.file(), "[terminal]\nscrollback_lines = 2000\n").expect("config.toml");
    let later = SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(paths.file())
        .and_then(|f| f.set_modified(later))
        .expect("mtime");
    t.focus();
    assert_eq!(reads.0.get(), 2, "one reload");
    t.wait("the reload push", |_| lines(&home) == Some(2000));
    t.focus();
    assert_eq!(reads.0.get(), 2, "the reloaded mtime is the last load's");
    assert_eq!(home.core_json()["settings"]["scrollback"]["lines"], 2000);
}

/// AC-TRAY-04, AC-CORE-40 (e), AC-CORE-44 (headless form): once the tray host is gone, closing the window quits the
/// app, and the core keeps running. (A start without a host opens the window: `vm/tray.rs`.)
#[test]
fn ac_tray_04_no_tray_host_close_quits() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    let pid = t.connected(&mut home);
    t.tray(TrayCommand::Open);
    t.wait("the window", |t| t.window().is_some());
    let app = t.app.clone();
    t.cx.update(|cx| app.update(cx, |app, cx| app.on_tray(TrayEvent::Host(TrayHost::Absent), cx)));
    assert!(!t.exited.load(Ordering::SeqCst), "the window stays while it is open");
    t.close_window();
    assert!(t.exited.load(Ordering::SeqCst), "closing quits");
    assert_eq!(t.read(|r, _| r.quit_progress()), None, "no core.stop");
    let status = home.core_status();
    assert_eq!(
        (status["running"].clone(), status["pid"].clone()),
        (true.into(), pid.into())
    );
}
