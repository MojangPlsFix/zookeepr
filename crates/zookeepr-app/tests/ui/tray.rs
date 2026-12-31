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
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyWindowHandle, App, Bounds, Entity, HeadlessAppContext, Keystroke, WindowBounds, WindowOptions, point, px, size,
};
use zookeepr_app::conn::Launch;
use zookeepr_app::conn::instance;
use zookeepr_app::tray_sys::TrayEvent;
use zookeepr_app::ui::file_manager;
use zookeepr_app::ui::notices::{self, Desk};
use zookeepr_app::ui::root::{RootView, Toasts};
use zookeepr_app::ui::tray::{self, Mailbox, TrayApp};
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::attention::Route;
use zookeepr_app::vm::close::{QuitProgress, TrayCommand, TrayHost};
use zookeepr_app::vm::config::{ConfigFs, ConfigPaths, Stamp, StdFs};
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::layout::{self, Platform};

use crate::conn::Home;
use crate::harness::{Backend, render::new_context};

const PATIENCE: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(10);

/// What the tray tests ask of a [`Home`] beyond its own.
trait TrayHome {
    fn launch(&self) -> Launch;
    fn core_status(&self) -> serde_json::Value;
    fn config_paths(&self) -> ConfigPaths;
    fn core_json(&self) -> serde_json::Value;
}

impl TrayHome for Home {
    fn launch(&self) -> Launch {
        self.spec().launch.expect("a local launch")
    }

    fn core_status(&self) -> serde_json::Value {
        self.cli(&["core", "status"], &[])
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
    fn stamp(&self, path: &Path) -> io::Result<Stamp> {
        StdFs.stamp(path)
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        self.0.set(self.0.get() + 1);
        StdFs.read(path)
    }

    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        StdFs.create_new(path, contents)
    }

    fn replace(&self, path: &Path, read: &Stamp, contents: &str) -> io::Result<bool> {
        StdFs.replace(path, read, contents)
    }
}

/// Stands in for the tray icon: set when the app removes it on its way out.
struct Icon(Arc<AtomicBool>);

impl zookeepr_app::tray_sys::Icon for Icon {
    fn show(&self, _: &zookeepr_app::vm::tray::menu::View) {}
}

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
        let mailbox = Mailbox::default();
        let click = mailbox.sink();
        let app = cx.update(|cx| {
            Toasts::install(cx, Route::FdoAppIcon, Box::new(|_| {}));
            let (free, away, desktop) = (Arc::new(|| true), Arc::new(|| false), Arc::new(|| None));
            let desk = Desk {
                free,
                away,
                desktop,
                click,
            };
            notices::install(cx, desk);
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
                    desktop: file_manager::Desktop {
                        open: Box::new(|_| unreachable!("no case here opens a folder")),
                        find: std::sync::Arc::new(|_| Ok(None)),
                    },
                    config,
                },
            )
        });
        cx.update(|cx| TrayApp::listen(&app, mailbox, cx));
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
        // The test platform keeps the window that was active last, with what writes in it, until another one is.
        let other = self
            .cx
            .open_window(size(px(1.0), px(1.0)), |_, cx| {
                gpui::AppContext::new(cx, |_| gpui::Empty)
            })
            .expect("another window");
        let _ = other.update(&mut self.cx, |_, window, _| {
            window.activate_window();
            window.remove_window();
        });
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
                root.update(cx, |r, cx| r.hand(cx).run_action(id, window, cx))
            })
            .expect("action");
    }

    /// A shell tab in the window, painted, once the tree has a current worktree (a project the test added).
    fn new_tab(&mut self) -> String {
        self.wait("the project's worktree", |t| t.read(crate::conn::has_worktree));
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
    let work = crate::conn::add_work_project(&home.env());
    t.tray(TrayCommand::Open);
    t.wait("the window", |t| t.window().is_some());
    let tab = t.new_tab();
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

    // Events while tray-only: a CLI-made terminal in the project, then a second launch's `app.activate` reopens
    // the window.
    let made = home.cli(&["terminal", "new", "--cwd", &work], &[]);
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

/// Waits until the core of `home` has ended.
fn core_ends(home: &Home) {
    let start = Instant::now();
    while home.core_status()["running"] != false {
        assert!(start.elapsed() < PATIENCE, "the core did not exit");
        std::thread::sleep(POLL);
    }
}

/// AC-TRAY-03, AC-MODAL-40, AC-CORE-40 (c): with a shell at its prompt nothing would be lost, so Quit from the tray asks
/// nothing, opens no window, stops the core and exits.
#[test]
fn ac_tray_03_quit_stops_at_once_when_nothing_is_lost() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    let work = crate::conn::add_work_project(&home.env());
    let shell = home.cli(&["terminal", "new", "--cwd", &work], &[])["id"].clone();
    let shell = shell.as_str().expect("its id");
    // A shell that still starts has a program in front of it now and then: it is at its prompt once it answers.
    home.cli(&["terminal", "send", shell, "echo ready-$((6*7))"], &[]);
    t.wait("the shell's answer", |_| {
        let read = home.cli(&["terminal", "read", shell], &[]);
        read["text"].as_str().is_some_and(|text| text.contains("ready-42"))
    });
    t.wait("the prompt", |_| {
        let list = home.cli(&["terminal", "list"], &[]);
        list[0]["running"] == true && list[0].get("foreground").is_none()
    });
    t.tray(TrayCommand::Quit);
    t.wait("the core's answer", |t| {
        t.read(|r, _| r.quit_progress()) == Some(QuitProgress::Exit)
    });
    assert_eq!(t.windows(), 0, "no window for a question nobody has to answer");
    core_ends(&home);
}

/// AC-TRAY-03, AC-CORE-40 (c), AC-CORE-43 (headless form): while a program runs, Quit from tray-only opens the window with
/// the question; confirming stops the core so that the next one resumes, and the app exits once it answered.
#[test]
fn ac_tray_03_quit_asks_in_the_window_when_a_program_runs() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    let work = crate::conn::add_work_project(&home.env());
    let runs: &[&str] = if cfg!(windows) {
        &["ping", "-n", "120", "127.0.0.1"]
    } else {
        &["sleep", "120"]
    };
    home.cli(&[&["terminal", "new", "--cwd", &work, "--"], runs].concat(), &[]);
    t.wait("its tab", |t| t.read(|r, _| !r.terminals().is_empty()));
    t.tray(TrayCommand::Quit);
    t.wait("the window with the question", |t| {
        t.window().is_some() && t.read(|r, cx| r.dialog(cx).is_some())
    });
    assert_eq!(
        t.read(|r, _| r.quit_progress()),
        None,
        "nothing stops before the answer"
    );
    let body = t.read(|r, cx| r.dialog(cx).expect("the question").body.clone());
    assert!(
        body.starts_with("1 program (") && body.ends_with(") ends and does not come back by itself."),
        "{body}"
    );
    // Asked again, the same question stays.
    t.tray(TrayCommand::Quit);
    assert_eq!((t.windows(), t.read(|r, cx| r.dialog(cx).is_some())), (1, true));
    // Cancel has focus; Tab moves over `Quit, keep them running` to Quit.
    t.keys(&["tab", "tab", "enter"]);
    t.wait("every core's answer", |t| {
        t.read(|r, _| r.quit_progress()) == Some(QuitProgress::Exit)
    });
    core_ends(&home);
}

/// The window that opens for the user has the keyboard, also the first one of a process that Windows never had in front. One
/// that a program asks for takes it from nobody.
#[test]
fn only_a_window_the_user_asked_for_takes_the_keyboard() {
    let mut home = Home::new();
    let mut t = Tray::start(&home, true, TrayHost::Present);
    t.connected(&mut home);
    let work = crate::conn::add_work_project(&home.env());
    let has_keys = |t: &mut Tray| {
        let window = t.window().map(|window| window.window_id());
        t.cx.update(|cx| cx.active_window().map(|window| window.window_id()) == window)
    };
    let args = ["terminal", "new", "--focus", "--cwd", &work];
    std::thread::scope(|scope| {
        let asked = scope.spawn(|| home.cli(&args, &[]));
        t.wait("the window of the program", |t| {
            t.window().is_some() && asked.is_finished()
        });
    });
    assert!(!has_keys(&mut t));
    t.close_window();
    t.tray(TrayCommand::Open);
    t.wait("the window of the icon", |t| t.window().is_some());
    assert!(has_keys(&mut t));
    t.close_window();
    let started = instance::activate(&home.launch(), instance::ACTIVATE_TIMEOUT);
    assert!(started.expect("app.activate"), "the core had an app to activate");
    t.wait("the window of the second start", |t| t.window().is_some());
    assert!(has_keys(&mut t));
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

#[path = "tray/config.rs"]
mod config;
#[path = "tray/notices.rs"]
mod notice;
