//! `zookeepr-app --e2e-control stdio` (testing/E2E.md §2.6, M2.X3): the real app, driven by the testkit's
//! `AppDriver` over JSON lines on the inherited stdin/stdout (no socket code, D14). `test-hooks` builds only.
//!
//! What is real and what is recorded:
//! - The start path is the production one: `ZOOKEEPR_HOME` layout, `app.lock`, `ui.json`, `config.toml`, the
//!   login registration (under `<h>/autostart/`, AC-PKG-19), the [`TrayApp`] lifecycle and root view, and the
//!   production `CoreTransport` (`zookeepr core connect` beside this executable, autostarting the core).
//! - The window is the UI harness's headless window (`HeadlessAppContext`, TEST-PLAN §2.5): `no-gpu` unless
//!   `ZOOKEEPR_TEST_UI_BACKEND` asks for a renderer. Its loop is pumped by control requests and by wake-ups from
//!   the real connection threads (the scheduler unparks this thread, docs/spikes/b-gpui.md §5). Timers run on
//!   the virtual clock and move only with `advance`.
//! - The platform services are recorded: the tray is a model (host present, the menu of `vm::tray::MENU`, an
//!   icon removed on exit) and every tray, window and focus request lands in `platform_log`. No OS toast exists
//!   yet, so none is recorded. WSL discovery is off: only the native environment is shown.
//! - On Linux with `DBUS_SESSION_BUS_ADDRESS` set (the testkit's `FakeSessionBus`), the tray is the real
//!   StatusNotifierItem on that bus instead, for the tray suites (INT-15, E2E-16); its host comes and goes with
//!   the bus's watcher.
//!
//! The protocol (requests, replies, predicates) is `vm::e2e_control`.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{BufRead as _, StdoutLock, Write as _};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, HeadlessAppContext, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, OperatingSystem, PlatformInput, Point, Render, Window,
    WindowOptions, px, size,
};
use serde_json::{Value, json};

use crate::conn::instance::{self, Instance};
use crate::tray_sys::TrayEvent;
use crate::ui::fonts;
use crate::ui::root::RootView;
use crate::ui::test_ids::{UiIdRecord, UiIds};
use crate::ui::tray::{self, Mailbox, TrayApp};
use crate::ui::window::{self, AppConfig};
use crate::vm::close::{QuitProgress, TrayCommand, TrayHost};
use crate::vm::config::Section;
use crate::vm::e2e_control::{
    Backend, Predicate, Request, ToastOp, TrayItem, WindowOp, centre, event, parse, phase_name, reply_err, reply_ok,
    screen_lines, tab_entry, type_keystroke,
};
use crate::vm::tray::{MENU, MenuItem};

pub use crate::vm::e2e_control::{FLAG, STDIO};

/// How long the loop parks with nothing to do; wake-ups (stdin, connection threads) end it early.
const IDLE: Duration = Duration::from_millis(50);
/// The `wait` poll interval (E2E.md §2.12: ≤ 10 ms).
const POLL: Duration = Duration::from_millis(10);
/// The most ready work one settle runs: a frame at `motion.max_fps` (60). A real event loop handles input between
/// tasks; running until parked instead would hold every request behind an output flood that never parks.
const TURN: Duration = Duration::from_millis(16);
/// The least ready work a turn runs before a waiting request cuts it short: half a frame.
const INPUT_SHARE: Duration = Duration::from_millis(8);
/// Lines of mirror text a query reports.
const SCREEN_LINES: usize = 200;

/// Runs the app under the control channel until it quits or stdin closes; never returns.
pub fn run(background: bool) -> ! {
    if std::env::var_os("ZOOKEEPR_HOME").is_none_or(|v| v.is_empty()) {
        eprintln!("zookeepr-app: {FLAG} needs an isolated ZOOKEEPR_HOME");
        std::process::exit(2);
    }
    let backend = match Backend::parse(std::env::var("ZOOKEEPR_TEST_UI_BACKEND").ok().as_deref()) {
        Ok(backend) => backend,
        Err(e) => {
            eprintln!("zookeepr-app: {e}");
            std::process::exit(2);
        }
    };
    let dir = window::state_dir();
    let lock = match &dir {
        Ok(dir) => match instance::acquire(dir) {
            Ok(Instance::Primary(lock)) => Some(lock),
            Ok(Instance::Secondary) => {
                let code = match instance::activate(&window::native_launch(), instance::ACTIVATE_TIMEOUT) {
                    Ok(_) => 0,
                    Err(e) => {
                        eprintln!("zookeepr-app: ERROR another zookeepr-app runs and was not activated: {e}");
                        1
                    }
                };
                std::process::exit(code);
            }
            Err(e) => {
                eprintln!("zookeepr-app: ERROR {}: {e}; no single-instance lock", dir.display());
                None
            }
        },
        Err(e) => {
            eprintln!("zookeepr-app: ERROR no state dir: {e}");
            None
        }
    };
    let loaded = dir.as_ref().ok().map(|dir| window::load_ui_state(dir));
    let mut config = AppConfig::load(Vec::new());
    window::reconcile_login(config.config().app.start_at_login);
    config.set_on_applied(Box::new(|config, diff| {
        if diff.contains(Section::App) {
            window::reconcile_login(config.app.start_at_login);
        }
    }));
    let envs = config.environments(window::native_launch());
    let mut driver = Driver::start(backend, background, loaded, envs, config, read_stdin());
    driver.say(&event("ready", json!({"pid": std::process::id()})));
    let reason = driver.serve();
    driver.say(&event("exit", json!({"reason": reason})));
    drop(driver);
    drop(lock);
    std::process::exit(0)
}

/// Stdin lines on a channel; each one unparks this (the UI) thread. The channel closes at EOF.
fn read_stdin() -> Receiver<String> {
    let (tx, rx) = mpsc::channel();
    let ui = std::thread::current();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
            ui.unpark();
        }
        drop(tx);
        ui.unpark();
    });
    rx
}

/// The real tray when a session bus is given (Linux): `None` for the recorded one.
#[cfg(target_os = "linux")]
fn real_tray(mailbox: &Mailbox) -> Option<Result<Option<crate::tray_sys::Handle>, String>> {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS")
        .filter(|v| !v.is_empty())
        .map(|_| crate::tray_sys::start(mailbox.sink()))
}

#[cfg(not(target_os = "linux"))]
fn real_tray(_: &Mailbox) -> Option<Result<Option<crate::tray_sys::Handle>, String>> {
    None
}

#[cfg(target_os = "linux")]
fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts("Geist"))
}

#[cfg(not(target_os = "linux"))]
fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    gpui_platform::current_platform(true).text_system()
}

fn context(backend: Backend) -> HeadlessAppContext {
    match backend {
        Backend::NoGpu => HeadlessAppContext::with_platform(text_system(), Arc::new(()), || Ok(None)),
        Backend::GpuHeadless { required: true } => {
            HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer)
        }
        Backend::GpuHeadless { required: false } => {
            HeadlessAppContext::with_platform(text_system(), Arc::new(()), || {
                Ok(gpui_platform::current_headless_renderer().ok().flatten())
            })
        }
    }
}

fn host_os() -> OperatingSystem {
    if cfg!(windows) {
        OperatingSystem::Windows
    } else if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    }
}

/// The recorded tray icon: dropped when the app exits through the tray lifecycle.
struct Icon(Rc<Cell<bool>>);

impl Drop for Icon {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

/// An empty window that takes OS focus for `window focus false`.
struct Thief;

impl Render for Thief {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

struct Driver {
    cx: HeadlessAppContext,
    app: Entity<TrayApp>,
    mailbox: Mailbox,
    /// The icon was removed: the app went out through `Exit`.
    exited: Rc<Cell<bool>>,
    /// `recorded` (the tray model) or `sni` (the real item on the given session bus).
    tray: &'static str,
    /// The `ui_id`s of the last drawn frame.
    ids: Vec<UiIdRecord>,
    /// The window whose scale was set to 1 (TEST-PLAN §1.2 rule 2).
    scaled: Option<AnyWindowHandle>,
    /// When [`Driver::pump`] last drew: while work keeps arriving, frames come at most every [`TURN`].
    drawn_at: Option<Instant>,
    thief: Rc<Cell<Option<AnyWindowHandle>>>,
    platform_log: Rc<RefCell<Vec<Value>>>,
    out: StdoutLock<'static>,
    /// Request lines from stdin, and those already taken off it while a turn of work was cut short for them.
    lines: Receiver<String>,
    waiting: VecDeque<String>,
    /// Work ran since the last draw: the recorded `ui_id`s may not show the state a query reports.
    undrawn: bool,
}

impl Driver {
    fn start(
        backend: Backend,
        background: bool,
        loaded: Option<(
            crate::vm::ui_state::UiState,
            crate::vm::ui_state::UiStore,
            crate::vm::ui_state::Source,
        )>,
        envs: Vec<crate::conn::env::EnvSpec>,
        config: AppConfig,
        lines: Receiver<String>,
    ) -> Driver {
        let mut cx = context(backend);
        cx.allow_parking();
        let exited = Rc::new(Cell::new(false));
        let mailbox = Mailbox::default();
        let (host, tray, icon): (TrayHost, &'static str, Box<dyn Any>) = match real_tray(&mailbox) {
            Some(Ok(Some(handle))) => (TrayHost::Present, "sni", Box::new((handle, Icon(exited.clone())))),
            Some(Ok(None)) => (TrayHost::Absent, "sni", Box::new(Icon(exited.clone()))),
            Some(Err(e)) => {
                eprintln!("zookeepr-app: ERROR tray icon: {e}; closing the window quits");
                (TrayHost::Absent, "sni", Box::new(Icon(exited.clone())))
            }
            None => (TrayHost::Present, "recorded", Box::new(Icon(exited.clone()))),
        };
        let listen = mailbox.clone();
        let app = cx.update(move |cx: &mut App| {
            if let Err(e) = fonts::register(cx.text_system()) {
                eprintln!("zookeepr-app: ERROR embedded fonts: {e:#}");
            }
            let (ui, store, first_run) = match loaded {
                Some((ui, store, source)) => (ui, Some(store), source == crate::vm::ui_state::Source::Empty),
                None => (Default::default(), None, false),
            };
            let app = TrayApp::start(
                cx,
                tray::Launch {
                    background,
                    host,
                    ui,
                    store,
                    first_run,
                    envs,
                    options: window::window_options,
                    icon: Some(icon),
                    config,
                },
            );
            TrayApp::listen(&app, listen, cx);
            app
        });
        let mut driver = Driver {
            cx,
            app,
            mailbox,
            exited,
            tray,
            ids: Vec::new(),
            scaled: None,
            drawn_at: None,
            thief: Rc::default(),
            platform_log: Rc::default(),
            out: std::io::stdout().lock(),
            lines,
            waiting: VecDeque::new(),
            undrawn: true,
        };
        driver.log(json!({"tray": "icon_shown"}));
        driver.pump();
        driver
    }

    fn say(&mut self, line: &str) {
        // The driver reads stdout; if it is gone, the next stdin EOF ends the loop.
        let _ = writeln!(self.out, "{line}").and_then(|()| self.out.flush());
    }

    fn log(&self, entry: Value) {
        self.platform_log.borrow_mut().push(entry);
    }

    /// Whether a request line is waiting; one taken off the channel to find out is kept for [`Driver::next_line`].
    fn request_waiting(&mut self) -> bool {
        if self.waiting.is_empty()
            && let Ok(line) = self.lines.try_recv()
        {
            self.waiting.push_back(line);
        }
        !self.waiting.is_empty()
    }

    fn next_line(&mut self) -> Result<String, TryRecvError> {
        match self.waiting.pop_front() {
            Some(line) => Ok(line),
            None => self.lines.try_recv(),
        }
    }

    /// Serves requests until the app quits or stdin closes; returns why.
    fn serve(&mut self) -> &'static str {
        loop {
            let busy = self.pump();
            if self.exiting() {
                return "quit";
            }
            match self.next_line() {
                Ok(line) => {
                    let reply = self.handle(&line);
                    self.say(&reply);
                }
                Err(TryRecvError::Empty) if busy => {}
                Err(TryRecvError::Empty) => std::thread::park_timeout(IDLE),
                Err(TryRecvError::Disconnected) => return "stdin closed",
            }
        }
    }

    fn handle(&mut self, line: &str) -> String {
        let (seq, request) = match parse(line) {
            Ok(parsed) => parsed,
            Err((seq, e)) => return reply_err(seq, &e, None),
        };
        if let Request::Wait { predicate, deadline_ms } = &request {
            return self.wait(seq, predicate, Duration::from_millis(*deadline_ms));
        }
        // Input, clicks and actions change the state at once, without a turn of work.
        if !matches!(request, Request::Query) {
            self.undrawn = true;
        }
        match self.perform(request) {
            Ok(result) => reply_ok(seq, result),
            Err(e) => reply_err(Some(seq), &e, None),
        }
    }

    fn perform(&mut self, request: Request) -> Result<Value, String> {
        match request {
            Request::Keys { keys } => {
                let window = self.need_window()?;
                let mut first = true;
                for chord in keys.split_whitespace() {
                    let keystroke =
                        Keystroke::parse_with_os(chord, host_os()).map_err(|e| format!("keystroke {chord:?}: {e}"))?;
                    // The chord before the next one is handled and drawn: focus and key contexts come from the frame.
                    if !first {
                        self.pump();
                    }
                    first = false;
                    self.dispatch_key(window, keystroke)?;
                }
                // The reply does not wait for a turn of work: the next request's turn handles what the keys started,
                // as a real event loop handles input before its queued work.
                Ok(Value::Null)
            }
            Request::Type { text } => {
                let window = self.need_window()?;
                for ch in text.chars() {
                    let (source, shift) = type_keystroke(ch);
                    let keystroke = Keystroke::parse_with_os(&source, host_os())
                        .map_err(|e| format!("keystroke {source:?}: {e}"))?;
                    let modifiers = Modifiers {
                        shift: shift || keystroke.modifiers.shift,
                        ..keystroke.modifiers
                    };
                    self.dispatch_key(window, Keystroke { modifiers, ..keystroke })?;
                }
                self.pump();
                Ok(Value::Null)
            }
            Request::Click { ui_id } => {
                let window = self.need_window()?;
                let position = self.point(window, &ui_id)?;
                self.mouse(
                    window,
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        ..Default::default()
                    }),
                )?;
                self.mouse(
                    window,
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    }),
                )?;
                self.mouse(
                    window,
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        click_count: 1,
                        ..Default::default()
                    }),
                )?;
                Ok(Value::Null)
            }
            Request::Hover { ui_id } => {
                let window = self.need_window()?;
                let position = self.point(window, &ui_id)?;
                self.mouse(
                    window,
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        ..Default::default()
                    }),
                )?;
                Ok(Value::Null)
            }
            Request::Action { action } => {
                let window = self.need_window()?;
                let root = self.root();
                let ran = self
                    .cx
                    .update_window(window, |_, window, cx| {
                        root.update(cx, |r, cx| r.run_action(&action, window, cx))
                    })
                    .map_err(|e| format!("action {action}: {e:#}"))?;
                self.pump();
                if ran {
                    Ok(Value::Null)
                } else {
                    Err(format!("action {action:?} is unknown or unavailable now"))
                }
            }
            Request::Query => Ok(self.query()),
            Request::Wait { .. } => Err("wait is served by Driver::wait".to_owned()),
            Request::Window(op) => self.window_op(op),
            Request::Tray { item } => {
                let (command, name) = match item {
                    TrayItem::Open => (TrayCommand::Open, "open"),
                    TrayItem::Quit => (TrayCommand::Quit, "quit"),
                    TrayItem::QuitAndStop => (TrayCommand::QuitAndStop, "quit_and_stop"),
                };
                self.log(json!({"tray": name}));
                self.mailbox.push(TrayEvent::Command(command));
                self.pump();
                Ok(Value::Null)
            }
            Request::Toast(ToastOp::Activate { toast }) => Err(format!("no toast {toast:?}: none was recorded")),
            Request::Advance { ms } => {
                self.cx.advance_clock(Duration::from_millis(ms));
                self.pump();
                Ok(json!({"advanced_ms": ms}))
            }
            Request::Bridges => {
                let root = self.root();
                let bridges = self.cx.update(|cx| root.read(cx).bridge_pids());
                Ok(Value::Array(
                    bridges
                        .into_iter()
                        .map(|(env, pid)| json!({"env": env, "pid": pid}))
                        .collect(),
                ))
            }
        }
    }

    fn window_op(&mut self, op: WindowOp) -> Result<Value, String> {
        let window = self.need_window()?;
        match op {
            WindowOp::Close => {
                self.log(json!({"window": "close"}));
                self.cx
                    .update_window(window, |_, window, _| window.remove_window())
                    .map_err(|e| format!("close: {e:#}"))?;
            }
            WindowOp::Focus { focused: true } => {
                self.log(json!({"window": "focus", "focused": true}));
                self.cx
                    .update_window(window, |_, window, _| window.activate_window())
                    .map_err(|e| format!("focus: {e:#}"))?;
            }
            WindowOp::Focus { focused: false } => {
                self.log(json!({"window": "focus", "focused": false}));
                if self.thief.get().is_none() {
                    let slot = self.thief.clone();
                    let options = WindowOptions {
                        show: false,
                        ..Default::default()
                    };
                    self.cx.update(|cx| {
                        cx.open_window(options, move |window, cx| {
                            slot.set(Some(window.window_handle()));
                            cx.new(|_| Thief)
                        })
                        .detach();
                    });
                    self.cx.run_until_parked();
                }
                let thief = self.thief.get().ok_or("the focus window did not open")?;
                self.cx
                    .update_window(thief, |_, window, _| window.activate_window())
                    .map_err(|e| format!("focus: {e:#}"))?;
            }
            WindowOp::Size { w, h } => {
                if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
                    return Err(format!("window size {w}×{h} is not positive"));
                }
                self.log(json!({"window": "size", "w": w, "h": h}));
                self.cx
                    .update_window(window, |_, window, _| window.resize(size(px(w), px(h))))
                    .map_err(|e| format!("size: {e:#}"))?;
                // The test window reports a resize only through a scale change; the scale stays 1.
                self.cx.simulate_window_scale_factor_change(window, 1.0);
            }
        }
        self.pump();
        Ok(Value::Null)
    }

    fn wait(&mut self, seq: u64, predicate: &Predicate, deadline: Duration) -> String {
        let start = Instant::now();
        // The turn before this request ran (`serve`): a predicate that already holds is answered at once, with a frame
        // of the state it holds in (the reply's `ui_id`s).
        let mut first = true;
        loop {
            if !first {
                self.pump();
            } else if self.undrawn
                && let Some(window) = self.window()
            {
                self.draw(window);
            }
            first = false;
            let state = self.query();
            if predicate.holds(&state) {
                return reply_ok(seq, state);
            }
            if start.elapsed() >= deadline || self.exiting() {
                let why = format!(
                    "wait: {} did not hold within {} ms",
                    serde_json::to_string(&json!({"path": predicate.path, "test": format!("{:?}", predicate.test)}))
                        .unwrap_or_default(),
                    deadline.as_millis()
                );
                return reply_err(Some(seq), &why, Some(state));
            }
            std::thread::park_timeout(POLL);
        }
    }

    fn root(&mut self) -> Entity<RootView> {
        let app = self.app.clone();
        self.cx.update(|cx| app.read(cx).root().clone())
    }

    fn window(&mut self) -> Option<AnyWindowHandle> {
        let app = self.app.clone();
        self.cx.update(|cx| app.read(cx).window())
    }

    fn need_window(&mut self) -> Result<AnyWindowHandle, String> {
        self.window().ok_or_else(|| "no window (tray-only)".to_owned())
    }

    fn exiting(&mut self) -> bool {
        if self.exited.get() {
            return true;
        }
        let root = self.root();
        self.cx.update(|cx| root.read(cx).quit_progress()) == Some(QuitProgress::Exit)
    }

    /// Runs ready work for at most [`TURN`]; true when work is still waiting (the app did not park).
    fn settle(&mut self) -> bool {
        let executor = self.cx.background_executor().clone();
        let Some(dispatcher) = executor.dispatcher().as_test() else {
            self.cx.run_until_parked();
            self.undrawn = true;
            return false;
        };
        let start = Instant::now();
        while dispatcher.tick(false) {
            self.undrawn = true;
            // Input first: once the turn had its share, a waiting request ends it (the work left stays queued for
            // the next one). The share keeps output flowing while requests come back to back.
            let ran = start.elapsed();
            if ran >= TURN || (ran >= INPUT_SHARE && self.request_waiting()) {
                return true;
            }
        }
        false
    }

    /// Runs a turn of ready work, draws the window and delivers its next-frame callbacks (the test platform's
    /// vsync); true when work is still waiting. A busy app draws at most once a [`TURN`], as the real one draws at
    /// most at `motion.max_fps`, and what the frame started runs in the next turn; a settled app draws on every call
    /// and settles again, so a reply sees the frame's effects.
    fn pump(&mut self) -> bool {
        let busy = self.settle();
        let Some(window) = self.window() else {
            self.ids.clear();
            return busy;
        };
        if self.scaled != Some(window) {
            // A new window: scale 1, and OS focus as a desktop gives a shown window (the test platform gives none).
            self.cx.simulate_window_scale_factor_change(window, 1.0);
            let _ = self.cx.update_window(window, |_, window, _| window.activate_window());
            self.scaled = Some(window);
            self.log(json!({"window": "shown"}));
            self.cx.run_until_parked();
        }
        if busy && self.drawn_at.is_some_and(|at| at.elapsed() < TURN) {
            return true;
        }
        self.drawn_at = Some(Instant::now());
        self.draw(window);
        let _ = self
            .cx
            .update_window(window, |_, window, cx| window.simulate_next_frame(cx));
        busy || self.settle()
    }

    fn draw(&mut self, window: AnyWindowHandle) {
        let drawn = self.cx.update_window(window, |_, window, cx| {
            UiIds::clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            UiIds::take(cx)
        });
        if let Ok(ids) = drawn {
            self.ids = ids;
            self.undrawn = false;
        }
    }

    /// A key pressed and released, as a keyboard delivers it: the release matters to the terminal's win32-input
    /// mode (ConPTY), which reads two presses without a release in between as more keystrokes.
    fn dispatch_key(&mut self, window: AnyWindowHandle, keystroke: Keystroke) -> Result<(), String> {
        self.cx
            .update_window(window, |_, window, cx| {
                window.dispatch_keystroke(keystroke.clone(), cx);
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            })
            .map_err(|e| format!("dispatch: {e:#}"))
    }

    fn mouse(&mut self, window: AnyWindowHandle, event: PlatformInput) -> Result<(), String> {
        self.cx
            .update_window(window, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .map_err(|e| format!("dispatch: {e:#}"))?;
        self.pump();
        Ok(())
    }

    /// The centre of the first visible `ui_id` of a fresh frame.
    fn point(&mut self, window: AnyWindowHandle, ui_id: &str) -> Result<Point<gpui::Pixels>, String> {
        self.draw(window);
        self.settle();
        let record = self
            .ids
            .iter()
            .find(|r| r.visible && r.id.as_ref() == ui_id)
            .ok_or_else(|| format!("no visible ui_id {ui_id:?}"))?;
        let (x, y) = centre(rect(record));
        Ok(Point { x: px(x), y: px(y) })
    }

    fn query(&mut self) -> Value {
        let window = self.window();
        let root = self.root();
        let app = self.app.clone();
        let exiting = self.exiting();
        let ids: Vec<Value> = self
            .ids
            .iter()
            .map(|r| {
                let (x, y, w, h) = rect(r);
                json!({"id": r.id.as_ref(), "x": x, "y": y, "w": w, "h": h, "visible": r.visible})
            })
            .collect();
        let focus = window.and_then(|w| self.cx.update_window(w, |_, window, _| window.is_window_active()).ok());
        let window_size = window.and_then(|w| {
            self.cx
                .update_window(w, |_, window, _| {
                    let s = window.viewport_size();
                    [f32::from(s.width), f32::from(s.height)]
                })
                .ok()
        });
        let banner = window
            .and_then(|w| {
                self.cx
                    .update_window(w, |_, _, cx| root.update(cx, |r, cx| r.banner(cx)))
                    .ok()
            })
            .flatten();
        let mut state = self.cx.update(|cx| {
            let r = root.read(cx);
            let active = r.active_tab().map(str::to_owned);
            let tabs: Vec<Value> = r
                .tab_ids(cx)
                .into_iter()
                .map(|id| {
                    let title = r
                        .terminals()
                        .iter()
                        .find(|t| t.id.as_str() == id)
                        .map(|t| t.title.as_str());
                    let mirror = r.terminal_view(&id).map(|v| {
                        let v = v.read(cx);
                        (v.paints(), v.text(SCREEN_LINES).unwrap_or_default())
                    });
                    tab_entry(
                        &id,
                        title,
                        active.as_deref() == Some(id.as_str()),
                        mirror.as_ref().map(|(paints, text)| (*paints, text.as_str())),
                    )
                })
                .collect();
            let view = active.as_deref().and_then(|id| r.terminal_view(id));
            let screen: Option<Vec<String>> = view
                .as_ref()
                .and_then(|v| v.read(cx).text(SCREEN_LINES).ok())
                .map(|text| screen_lines(&text));
            let input_held = view.as_ref().map(|v| v.read(cx).input_held());
            let selection = view.as_ref().and_then(|v| v.read(cx).selection_text().ok().flatten());
            let palette = r.palette().map(|p| {
                let p = p.read(cx).palette();
                json!({
                    "query": p.query(),
                    "results": p
                        .results()
                        .iter()
                        .filter_map(|x| p.items().get(x.index).map(|item| item.id.as_ref()))
                        .collect::<Vec<_>>(),
                    "selected": p.selected().map(|item| item.id.as_ref()),
                    "path": p.mode().path(),
                    "error": p.error(),
                })
            });
            let rail: Vec<Value> = r
                .rail_envs(cx)
                .into_iter()
                .map(|e| json!({"id": e.id, "name": e.name, "state": format!("{:?}", e.state), "selected": e.selected}))
                .collect();
            let tree = r.projects().read(cx).tree();
            let worktrees: Vec<Value> = tree
                .worktrees()
                .iter()
                .map(|w| json!({"id": w.id.as_str(), "branch": w.branch, "path": w.path.as_str(), "main": w.main}))
                .collect();
            let dialog = r.dialog(cx).map(|d| {
                json!({"title": d.title, "body": d.body, "action": d.confirm, "option": d.option,
                       "alternate": d.alternate.as_ref().map(|a| a.label.clone())})
            });
            let notice = r
                .notice()
                .map(|n| json!({"kind": format!("{:?}", n.kind), "text": n.text}));
            json!({
                "title": r.title(),
                "phase": r.phase().map(phase_name),
                "core_pid": r.core_pid(),
                "tabs": tabs,
                "active_tab": active,
                "screen": screen,
                "input_held": input_held,
                "selection": selection,
                "palette": palette,
                "prompt_open": r.palette().is_some_and(|p| p.read(cx).palette().mode().path().is_some()),
                "rail": rail,
                "activations": r.activations(),
                "window_open": app.read(cx).lifecycle().window_open(),
                "quit": r.quit_progress().map(|q| format!("{q:?}")),
                "projects": tree.projects().iter().map(|p| p.project.id.as_str()).collect::<Vec<_>>(),
                "worktrees": worktrees,
                "selected_worktree": tree.selected().map(|w| w.id.as_str()),
                "dialog": dialog,
                "notice": notice,
            })
        });
        let menu: Vec<&str> = MENU
            .iter()
            .map(|item| match item {
                MenuItem::Command { label, .. } => *label,
                MenuItem::Separator => "-",
            })
            .collect();
        state["window"] = json!(window.map(|_| json!({"size": window_size})));
        state["focus"] = json!(focus);
        state["ids"] = Value::Array(ids);
        state["banners"] = json!(banner.iter().map(|b| b.key()).collect::<Vec<_>>());
        state["tray_menu"] = json!(menu);
        let host = self.cx.update(|cx| app.read(cx).lifecycle().host());
        state["tray"] = json!({
            "kind": self.tray,
            "host": host == TrayHost::Present,
            "icon": !self.exited.get(),
        });
        state["toasts"] = json!([]);
        state["platform_log"] = Value::Array(self.platform_log.borrow().clone());
        state["exiting"] = json!(exiting);
        state
    }
}

fn rect(r: &UiIdRecord) -> (f32, f32, f32, f32) {
    (
        f32::from(r.bounds.origin.x),
        f32::from(r.bounds.origin.y),
        f32::from(r.bounds.size.width),
        f32::from(r.bounds.size.height),
    )
}
