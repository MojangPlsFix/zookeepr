//! Tray and close-to-tray (M1.U23, D12): the app-level owner of the root view, its window and the tray icon.
//!
//! The root (and with it every environment connection) lives as long as the app; windows come and go. Closing the
//! window with a tray host releases the window and keeps the connections (tray-only); Open, a tray click or
//! `app.activate` binds a new window to the same root; Quit asks in the window when something would be lost, stops the
//! cores and exits. Without a tray host, closing the window exits and stops nothing. Every decision is
//! `vm::tray::Lifecycle`; this file performs its effects.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, GraphicalEnvironment, QuitMode, Subscription, Task, Window,
    WindowHandle, WindowOptions, WindowingRequest,
};

use crate::conn::env::EnvSpec;
use crate::tray_sys::{Icon, TrayEvent};
use crate::ui::notices::{self, NoticesEvent};
use crate::ui::root::{Errand, RootEvent, RootView};
use crate::ui::window::AppConfig;
use crate::ui::{config_watch, file_manager};
use crate::vm::close::TrayHost;
use crate::vm::config::Trigger;
use crate::vm::rail::NATIVE_ID;
use crate::vm::tray::menu::Action;
use crate::vm::tray::{Effect, Event, Lifecycle};
use crate::vm::ui_state::UiState;

/// Whether this process logged its first presented frame (`zookeepr::perf`, AC-BUD-04): later windows never do.
static FIRST_FRAME_LOGGED: AtomicBool = AtomicBool::new(false);

/// Whether the app quits because its window did not open.
static NO_WINDOW: AtomicBool = AtomicBool::new(false);

/// Whether the app ended because its window did not open, which no exit code of 0 may hide: an update that installed
/// such an app is taken back (`install.ps1 -Update`).
pub fn window_failed() -> bool {
    NO_WINDOW.load(Ordering::Relaxed)
}

/// Events from another thread (the tray's, the WSL registration watch) to the UI thread: one wake per burst, no
/// polling.
pub struct Mailbox<T = TrayEvent>(Arc<Mutex<(VecDeque<T>, Option<Waker>)>>);

impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Mailbox(self.0.clone())
    }
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Mailbox(Arc::new(Mutex::new((VecDeque::new(), None))))
    }
}

impl<T> Mailbox<T> {
    pub fn push(&self, event: T) {
        let waker = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.0.push_back(event);
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) async fn next(&self) -> Vec<T> {
        poll_fn(|cx| {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.0.is_empty() {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready(state.0.drain(..).collect())
            }
        })
        .await
    }
}

impl Mailbox {
    /// The [`crate::tray_sys::Sink`] that feeds this mailbox.
    pub fn sink(&self) -> crate::tray_sys::Sink {
        let mailbox = self.clone();
        Arc::new(move |event| mailbox.push(event))
    }
}

/// How the app starts.
pub struct Launch {
    /// The login launch (`--background`): tray-only when a tray host exists.
    pub background: bool,
    pub host: TrayHost,
    pub ui: UiState,
    pub store: Option<crate::vm::ui_state::UiStore>,
    /// `ui.json` did not exist, or does not hold which distros are added: write it right away (AC-PERSIST-01).
    pub first_run: bool,
    pub envs: Vec<EnvSpec>,
    /// The main window's options for the root's state (bounds, title, background).
    pub options: fn(&UiState, &App) -> WindowOptions,
    /// The tray icon, shown once there is a host, removed when the app quits. `None` with no session bus.
    pub icon: Option<Box<dyn Icon>>,
    /// What starts the file manager ([`file_manager`]).
    pub desktop: file_manager::Desktop,
    /// `config.toml` and the WSL distros, installed as the app's [`AppConfig`] global before the root exists.
    /// The cores get its `core.settings`; a window gaining focus reloads it when the file changed (AC-PROTO-46).
    pub config: AppConfig,
}

/// Whether GPUI has a connection to the display and a GPU device. A tray-only app has neither (AC-BUD-05): it begins so
/// (`window::run`), and goes back to it once its last window closed.
enum Display {
    Connected,
    None,
    /// It is on its way from one to the other; what waits for it then opens.
    Switching(Vec<Opens>),
}

/// A window that opens.
#[derive(Clone, Copy, PartialEq)]
enum Opens {
    Main,
    Notices,
}

/// The app's window/tray owner.
pub struct TrayApp {
    lifecycle: Lifecycle,
    root: Entity<RootView>,
    window: Option<WindowHandle<RootView>>,
    options: fn(&UiState, &App) -> WindowOptions,
    /// Connections not yet started: a normal start connects after the first (all-bg) frame (AC-TOK-16).
    pending: Option<Vec<EnvSpec>>,
    icon: Option<Box<dyn Icon>>,
    display: Display,
    /// The user asked for the window that opens next: it gets the keyboard. One that a program asked for does not.
    asked: bool,
    window_subs: Vec<Subscription>,
    /// Applies a saved `config.toml` while the window is open.
    config_watch: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// Reads the OS reduced-motion setting off the UI thread and hands it to GPUI (`App::set_reduce_motion`, which
/// redraws), at start and on every window focus (D27, D30a). The UI suite drives the setting itself.
fn follow_os_motion(cx: &mut App) {
    if cfg!(feature = "ui-test") {
        return;
    }
    let read = cx.background_spawn(async { crate::motion_sys::os_reduced_motion() });
    cx.spawn(async move |cx| {
        let reduced = read.await;
        cx.update(|cx| {
            if cx.reduce_motion() != reduced {
                cx.set_reduce_motion(reduced);
            }
        });
    })
    .detach();
}

impl TrayApp {
    /// Starts the app: tray-only (`background` with a host) or with the main window.
    pub fn start(cx: &mut App, launch: Launch) -> Entity<TrayApp> {
        let (lifecycle, effects) = Lifecycle::start(launch.background, launch.host);
        let Launch {
            ui,
            store,
            first_run,
            envs,
            options,
            icon,
            desktop,
            config,
            ..
        } = launch;
        cx.set_global(config);
        file_manager::install(cx, desktop);
        follow_os_motion(cx);
        // GPUI quits when the last window closes on Windows and Linux (`QuitMode::Default`); here the lifecycle
        // decides: tray-only with a host, quit without one (D12).
        cx.set_quit_mode(QuitMode::Explicit);
        let tray_only = !lifecycle.window_open();
        let root = cx.new(|cx| {
            let mut root = RootView::detached(ui, store, cx);
            if first_run {
                root.save_first(cx);
            }
            root
        });
        let pending = if tray_only {
            let settings = AppConfig::get(cx).settings_for(NATIVE_ID);
            root.update(cx, |root, cx| root.connect_detached(envs, settings, cx));
            None
        } else {
            Some(envs)
        };
        cx.new(|cx| {
            let weak = cx.entity().downgrade();
            let mut subs = vec![
                cx.subscribe(&root, |this: &mut TrayApp, _, event: &RootEvent, cx| match event {
                    RootEvent::ShowWindow => {
                        // The app was started again.
                        this.asked |= this.window.is_none() && this.root.read(cx).is_by_hand();
                        this.handle(Event::Activate, cx);
                    }
                    RootEvent::Exit => this.perform(&[Effect::Exit], cx),
                    RootEvent::Tray => this.show_icon(cx),
                    _ => {}
                }),
                cx.on_window_closed(move |cx, id| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.window.is_some_and(|w| w.window_id() == id) {
                            this.window = None;
                            this.window_subs.clear();
                            this.config_watch = None;
                            this.handle(Event::WindowClosed, cx);
                        } else {
                            this.release_gpu(cx);
                        }
                    });
                }),
                // The icon goes with every way out (an update, no tray host, the last answer of a `core.stop`), and
                // `ui.json` and the environment snapshots are written (PLAN §Atomic writes: flush on clean exit).
                cx.on_app_quit(|this, cx| {
                    this.icon = None;
                    this.root.update(cx, |root, cx| root.quitting(cx));
                    async {}
                }),
            ];
            if let Some(notices) = notices::get(cx) {
                subs.push(cx.subscribe(
                    &notices,
                    |this: &mut TrayApp, _, event: &NoticesEvent, cx| match event {
                        NoticesEvent::Open => this.open(Opens::Notices, cx),
                        NoticesEvent::NoWindow => this.release_gpu(cx),
                    },
                ));
            }
            let mut this = TrayApp {
                lifecycle,
                root,
                window: None,
                options,
                pending,
                icon,
                asked: false,
                display: if tray_only { Display::None } else { Display::Connected },
                window_subs: Vec::new(),
                config_watch: None,
                _subs: subs,
            };
            // The root may have had news before anyone listened.
            this.show_icon(cx);
            this.perform(&effects, cx);
            this
        })
    }

    /// Feeds tray events from `mailbox` to `app` until the app quits.
    pub fn listen(app: &Entity<TrayApp>, mailbox: Mailbox, cx: &mut App) {
        let weak = app.downgrade();
        cx.spawn(async move |cx| {
            loop {
                let events = mailbox.next().await;
                let alive = weak.update(cx, |this, cx| {
                    for event in events {
                        this.on_tray(event, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn on_tray(&mut self, event: TrayEvent, cx: &mut Context<Self>) {
        if !matches!(event, TrayEvent::Host(_) | TrayEvent::SystemBack) {
            self.asked = self.window.is_none();
        }
        let event = match event {
            TrayEvent::Command(command) => Event::Tray(command),
            TrayEvent::Host(host) => Event::Host(host),
            // A notification click (M3.U9): its tab in the shown window, or in the window it opens (AC-TRAY-18).
            TrayEvent::Toast(id) => {
                let errand = self.root.read(cx).toast_errand(id, cx);
                self.send(errand, cx);
                Event::Activate
            }
            TrayEvent::SystemBack => {
                self.root.update(cx, |root, cx| root.hurry_servers(cx));
                return;
            }
            TrayEvent::Menu(id) => match self.root.read(cx).tray_action(id) {
                None => return,
                Some(Action::Command(command)) => Event::Tray(command),
                // Like a notification click (AC-TRAY-30).
                Some(action) => {
                    let errand = self.root.read(cx).tray_errand(action, cx);
                    self.send(errand, cx);
                    Event::Activate
                }
            },
        };
        self.handle(event, cx);
    }

    /// `errand` is done in the shown window, or in the one that opens next.
    fn send(&mut self, errand: Option<Errand>, cx: &mut Context<Self>) {
        if self.window.is_none() {
            self.root.update(cx, |root, _| root.queue_errand(errand));
        } else if let Some(errand) = errand {
            self.in_window(cx, |root, window, cx| root.run_errand(errand, window, cx));
        }
    }

    /// The icon, its tooltip and its menu say what the root knows.
    fn show_icon(&self, cx: &App) {
        if let Some(icon) = &self.icon {
            icon.show(self.root.read(cx).tray_view());
        }
    }

    pub fn handle(&mut self, event: Event, cx: &mut Context<Self>) {
        let effects = self.lifecycle.on(event);
        self.perform(&effects, cx);
    }

    pub fn root(&self) -> &Entity<RootView> {
        &self.root
    }

    /// The main window while one exists.
    pub fn window(&self) -> Option<AnyWindowHandle> {
        self.window.map(Into::into)
    }

    pub fn lifecycle(&self) -> Lifecycle {
        self.lifecycle
    }

    /// A window gained focus: reload `config.toml` when it changed since the last load (AC-PROTO-46, AC-STATE-26), and
    /// look for a newer zookeepr when that is due (AC-PKG-30).
    pub fn on_window_focus(&mut self, cx: &mut Context<Self>) {
        follow_os_motion(cx);
        self.check_config(Trigger::Focus, cx);
        self.root.update(cx, |root, cx| root.check_updates_when_due(cx));
    }

    /// Checks `config.toml` for `trigger`; new settings are pushed once to every core.
    pub(super) fn check_config(&mut self, trigger: Trigger, cx: &mut Context<Self>) {
        if AppConfig::reload(cx, trigger) {
            self.root.update(cx, |root, cx| root.push_settings(cx));
        }
    }

    fn perform(&mut self, effects: &[Effect], cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                Effect::OpenWindow => self.open(Opens::Main, cx),
                Effect::RaiseWindow => self.in_window(cx, |_, window, _| window.activate_window()),
                Effect::ReleaseWindow => {
                    self.root.update(cx, |root, cx| root.detach_window(cx));
                    self.release_gpu(cx);
                }
                Effect::Quit => self.root.update(cx, |root, cx| root.quit(cx)),
                Effect::Exit => {
                    self.icon = None;
                    cx.quit();
                }
            }
        }
    }

    fn in_window(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>),
    ) {
        if let Some(handle) = self.window {
            let _ = handle.update(cx, |root, window, cx| f(root, window, cx));
        }
    }

    /// Tray-only holds no GPU device (AC-BUD-05): once the last window is gone, the notifications' too, GPUI goes headless,
    /// which drops the display connection, the GPU device and its frame thread. Platforms that cannot switch (the test one)
    /// stay as they are.
    fn release_gpu(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let request = this
                .update(cx, |this, cx| {
                    let opens =
                        this.lifecycle.window_open() || notices::get(cx).is_some_and(|n| n.read(cx).has_window());
                    let connected = matches!(this.display, Display::Connected);
                    if !connected || opens || !cx.windows().is_empty() {
                        return None;
                    }
                    this.display = Display::Switching(Vec::new());
                    Some(cx.request_windowing(WindowingRequest::Headless))
                })
                .ok()
                .flatten();
            let Some(request) = request else { return };
            if let Err(e) = request.await {
                tracing::debug!("not headless in tray-only mode: {e:#}");
            }
            // Also when it was headless all the time, as after a device that could not be made: the next window asks for the
            // display again, which costs nothing where it is still there.
            let _ = this.update(cx, |this, cx| this.switched(Display::None, cx));
        })
        .detach();
    }

    /// The display is `now` as it was asked to be: what waited for that opens.
    fn switched(&mut self, now: Display, cx: &mut Context<Self>) {
        if let Display::Switching(waiting) = std::mem::replace(&mut self.display, now) {
            for opens in waiting {
                self.open(opens, cx);
            }
        }
    }

    /// The display could not be reached: what waited for it does without, and the next one tries again.
    fn unreachable(&mut self, cx: &mut Context<Self>) {
        let Display::Switching(waiting) = std::mem::replace(&mut self.display, Display::None) else {
            return;
        };
        if waiting.contains(&Opens::Notices)
            && let Some(notices) = notices::get(cx)
        {
            notices.update(cx, |notices, cx| notices.give_up(cx));
        }
        if waiting.contains(&Opens::Main) {
            self.handle(Event::WindowClosed, cx);
        }
    }

    /// Opens a window. From headless, GPUI first reconnects to the display (and creates the GPU device).
    fn open(&mut self, opens: Opens, cx: &mut Context<Self>) {
        match &mut self.display {
            Display::Switching(waiting) => {
                if !waiting.contains(&opens) {
                    waiting.push(opens);
                }
            }
            Display::Connected if opens == Opens::Main => self.open_window(cx),
            Display::Connected => {
                if let Some(notices) = notices::get(cx) {
                    notices.update(cx, |notices, cx| notices.open(cx));
                }
            }
            Display::None => {
                self.display = Display::Switching(vec![opens]);
                let windowed = cx.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()));
                cx.spawn(async move |this, cx| {
                    let switched = windowed.await;
                    let _ = this.update(cx, |this, cx| match switched {
                        // Still without a display server, where GPUI opens windows nobody sees.
                        Err(e) if cx.displays().is_empty() => {
                            tracing::error!("no display to open a window on: {e:#}");
                            this.unreachable(cx);
                        }
                        // The test platform cannot switch and opens windows anyway; Windows reports the failure when the
                        // window cannot open.
                        Err(e) => {
                            tracing::debug!("cannot switch to windowed: {e:#}");
                            this.switched(Display::Connected, cx);
                        }
                        Ok(()) => this.switched(Display::Connected, cx),
                    });
                })
                .detach();
            }
        }
    }

    /// Creates the main window bound to the root.
    fn open_window(&mut self, cx: &mut Context<Self>) {
        let ui = self.root.read(cx).ui_state().clone();
        let options = (self.options)(&ui, cx);
        let root = self.root.clone();
        let pending = self.pending.take();
        let this = cx.entity().downgrade();
        let opening = cx.open_window(options, move |window, cx| {
            root.update(cx, |root, cx| root.attach_window(window, cx));
            if let Some(envs) = pending {
                // The first frame is the all-bg one; the connected layout follows on the next.
                let first = root.downgrade();
                window.on_next_frame(move |window, cx| {
                    let _ = first.update(cx, |root, cx| {
                        let settings = AppConfig::get(cx).settings_for(NATIVE_ID);
                        root.connect(envs, settings, window, cx)
                    });
                });
            }
            // The second next-frame callback runs once the first frame was presented: the AC-BUD-04 trace point.
            if !FIRST_FRAME_LOGGED.swap(true, Ordering::Relaxed) {
                window.on_next_frame(|window, _| {
                    window.on_next_frame(|_, _| tracing::info!(target: "zookeepr::perf", "first frame presented"));
                });
            }
            let _ = this.update(cx, |this, cx| {
                this.window_subs = vec![cx.observe_window_activation(window, |this, window, cx| {
                    if window.is_window_active() {
                        this.on_window_focus(cx);
                    }
                })];
            });
            root
        });
        cx.spawn(async move |this, cx| match opening.await {
            Ok(handle) => {
                let _ = this.update(cx, |this, cx| {
                    this.window = Some(handle);
                    // Windows gives none to the first window of a process that was never in front, as after the login.
                    if std::mem::take(&mut this.asked) {
                        this.in_window(cx, |_, window, _| window.activate_window());
                    }
                    // What was clicked while the window was on its way.
                    this.in_window(cx, |root, window, cx| root.finish_errand(window, cx));
                    let file = AppConfig::get(cx).paths().file().to_path_buf();
                    this.config_watch = Some(config_watch::watch(file, cx));
                });
            }
            Err(e) => {
                tracing::error!(error = %format_args!("{e:#}"), "cannot open the window");
                NO_WINDOW.store(true, Ordering::Relaxed);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }
}
