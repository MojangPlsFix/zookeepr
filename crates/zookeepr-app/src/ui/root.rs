//! Root layout (M1.U4, D26; `docs/mockups/layout-c3.html`): the persistent environment rail, the collapsible
//! panel, and the work column with the boxed tab strip over one terminal. No right panel and no splits.
//!
//! The slots carry their `ui_id`s and placeholder content; the rail (M1.U16), panel contents (M1.U22, M1.U25),
//! tabs (M1.U13) and terminal (M1.U10) fill them. Until the first snapshot arrives the root paints only
//! `colors.bg`, so the first frame is black (AC-TOK-16). Panel visibility and window bounds live in
//! [`UiState`] and are written to `ui.json` debounced and on close (M1.U3).
//!
//! Connected ([`RootView::connect`], M1.U12, M1.U15, M1.U21): one [`EnvConn`] per environment feeds the slots.
//! The rail shows the environments, the project list comes from `project.*`, the tab strip from `terminal.list`
//! and `upsert`/`remove` events (`+` sends `terminal.new`), and the visible tab's [`TerminalView`] is fed by its
//! attach stream; the attach plan keeps two hidden tabs attached. A lost connection freezes and dims the
//! terminal and panel, gates input, shows the reconnect banner and reconnects with backoff; the snapshot after a
//! reconnect reattaches the visible tab (full resync). `app.activate` and `focus_requested` raise the window;
//! `app.view` follows focus, visibility and selection. Without [`RootView::connect`] (fixtures, layout tests)
//! the slots keep their placeholders.
//!
//! Zoom (D30a, M1.U8): the terminal level follows `zoom.in`/`zoom.out`/`zoom.reset` (`Ctrl+=`, `Ctrl+-`,
//! `Ctrl+0`), `Ctrl+wheel` over a terminal and the palette's `Zoom: N %` rows; the chrome level follows the
//! `UI zoom: N %` rows and reaches the rail, panel and tab strip through the [`UiZoom`] global. Both are stored in
//! [`UiState`] and written to `ui.json` like the panel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, AnyWindowHandle, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
    WindowBounds, div, px,
};
use serde_json::json;
use zookeepr_proto::msg::{Settings, TerminalInfo};

use crate::conn::env::{EnvConn, EnvSpec, Update, display};
use crate::conn::{Inbox, Incoming, Wire};
use crate::ui::{
    actions,
    close_confirm::{ConfirmEvent, ConfirmView},
    fonts,
    palette::PaletteView,
    panel,
    projects::{AddProjectView, ProjectsEvent, ProjectsView, PromptEvent},
    rail::Rail,
    tabs::{Tabs, TabsEvent},
    test_ids::ui_id,
    theme, titlebar,
};
use crate::vm::close::{
    Action, Dialog, DialogKey, ExitOutcome, QuitProgress, QuitStop, Resolution, StopResult, TabClose, TabFacts,
    on_exit, quit_stop_dialog, tab_close,
};
use crate::vm::conn_state::{Banner, DISCONNECTED_GLYPH, OPEN_LOGS, Phase, ViewInput, view_for};
use crate::vm::keymap::{self, Chord, Focus, Key, Keymap, Route};
use crate::vm::metrics::{CellMetrics, TERMINAL_FONT_PX, ZoomAction, ZoomPick, ZoomState, ZoomStep, ZoomTarget};
use crate::vm::palette::{Mode, Outcome, Palette};
use crate::vm::panel::{self as panel_vm, Press};
use crate::vm::projects::{PathPrompt, ProjectsSource};
use crate::vm::rail::{EnvState, NATIVE_ID, RailAction, RailInput, RailModel, env_label};
use crate::vm::tabs::{Chrome, Harness, StripInput, TabInput, TabRequests};
use crate::vm::ui_state::{self, Rect, SAVE_DEBOUNCE_MS, UiState, UiStore};

/// Closing the window without dropping the root (M1.U23): binding to a window, tray-only event handling.
mod tray_life;

/// `metrics.rail.width`: the rail, excluding its right hairline (D26).
pub const RAIL_WIDTH: f32 = 44.0;
/// `metrics.panel.head_height` = `metrics.strip.height` (R0: both 32 px, hairline at y = 31).
pub const HEAD_HEIGHT: f32 = 32.0;
/// `metrics.panel.head_padding_left` / `head_padding_right`.
pub const HEAD_PADDING_LEFT: f32 = 12.0;
pub const HEAD_PADDING_RIGHT: f32 = 4.0;
/// `metrics.panel.tool`: the panel head tool button.
pub const PANEL_TOOL: f32 = 24.0;
/// `metrics.strip.collapsed_toggle_width` and the collapsed worktree label paddings.
pub const COLLAPSED_TOGGLE_WIDTH: f32 = 32.0;
pub const COLLAPSED_LABEL_PADDING_LEFT: f32 = 4.0;
pub const COLLAPSED_LABEL_PADDING_RIGHT: f32 = 12.0;
/// `metrics.terminal.padding_y` / `padding_x`.
pub const TERM_PADDING_Y: f32 = 12.0;
pub const TERM_PADDING_X: f32 = 16.0;
/// `metrics.icon_box`.
pub const ICON_BOX: f32 = 14.0;
/// `icons.panel_toggle`: Hide/Show panel (Symbols Nerd Font).
pub const PANEL_TOGGLE_ICON: char = '\u{ebf3}';
/// The `type.roles.panel_head` size, the chrome default.
const UI_TEXT_SIZE: f32 = 13.0;
/// The `sidebar.toggle` action id (PLAN §Keybindings).
const SIDEBAR_TOGGLE: &str = "sidebar.toggle";
/// The palette actions the root runs for the panel (AC-PANEL-33) and the project list (M1.U22).
const PANEL_RESET_WIDTH: &str = "panel.reset_width";
const PROJECT_ADD: &str = "project.add";
/// Tab and settings actions the root runs once connected.
const TAB_NEW: &str = "tab.new";
const TAB_CLOSE: &str = "tab.close";
const TAB_NEXT: &str = "tab.next";
const TAB_PREV: &str = "tab.prev";
const LOGS_OPEN: &str = "logs.open";
const CORE_STOP: &str = "core.stop";
/// The grid an attach asks for before any terminal view has fitted the window.
const DEFAULT_GRID: (u16, u16) = (80, 24);
/// The banner row above the terminal (`metrics.strip.height`).
const BANNER_HEIGHT: f32 = 32.0;
/// `terminal.update` ids start here, apart from the connection's own request ids (results are not used).
const TAB_UPDATE_IDS: u64 = 1 << 48;

/// The chrome's zoom level (`UI zoom: N %`, `ui.json` `zoom`): the rail, the panel and the tab strip scale their
/// text and text rows by it, widths and icons stay. The root sets it; unset (views opened on their own) is 100 %,
/// where every length is unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiZoom(pub ZoomStep);

impl gpui::Global for UiZoom {}

impl UiZoom {
    pub fn get(cx: &gpui::App) -> ZoomStep {
        cx.try_global::<UiZoom>().map_or(ZoomStep::DEFAULT, |z| z.0)
    }

    /// `logical` px at the chrome zoom.
    pub fn px(cx: &gpui::App, logical: f32) -> gpui::Pixels {
        px(Self::get(cx).scaled(logical))
    }
}

/// What the root asks of the app: requests for the daemon and selection changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootEvent {
    /// The add-project prompt was submitted: send `project.add {path}`.
    AddProject(String),
    /// The user selected this project; its tabs fill the strip.
    SelectProject(String),
    /// Tray-only, `app.activate` or `focus_requested` arrived: the app shows its window again (M1.U23).
    ShowWindow,
}

/// The attached tabs' mirrors: a [`TerminalView`] per attachment, fed by its [`StreamPort`] (Linux, where the
/// terminal view exists; elsewhere tabs have no mirror yet).
#[cfg(target_os = "linux")]
mod mirrors {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use gpui::{AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement as _, Subscription, Window};

    use super::RootView;
    use crate::conn::mirror::{MirrorFeed, Port, StreamPort, StreamSink};
    use crate::conn::{StreamFrame, Wire};
    use crate::ui::terminal_view::{TerminalEvent, TerminalView, Vt};
    use crate::vm::attach_plan::AttachPlan;
    use crate::vm::keymap::Keymap;
    use crate::vm::metrics::{TERMINAL_FONT_PX, ZoomStep};

    struct Mirror {
        port: Port,
        view: Entity<TerminalView>,
        /// `Ctrl+wheel` over the view zooms the terminal.
        _zoom: Subscription,
    }

    #[derive(Default)]
    pub struct Mirrors(HashMap<String, Mirror>);

    impl Mirrors {
        /// A mirror for `id` at terminal zoom `zoom`, created when missing (before its attach is sent).
        pub fn ensure(
            &mut self,
            id: &str,
            keymap: &Keymap,
            zoom: ZoomStep,
            grid: &Rc<Cell<(u16, u16)>>,
            window: &mut Window,
            cx: &mut Context<RootView>,
        ) {
            if self.0.contains_key(id) {
                return;
            }
            let vt = match Vt::new() {
                Ok(vt) => vt,
                Err(e) => return eprintln!("zookeepr-app: ERROR terminal mirror: {e}"),
            };
            let port = StreamPort::new();
            let (source, sink) = (
                MirrorFeed(port.clone()),
                StreamSink {
                    port: port.clone(),
                    grid: grid.clone(),
                },
            );
            let keymap = keymap.clone();
            let view = cx.new(|cx| {
                let mut view = TerminalView::with_vt(vt, Box::new(source), Box::new(sink), keymap, window, cx);
                view.set_font(TERMINAL_FONT_PX, zoom, cx);
                view
            });
            let zoom = cx.subscribe(&view, |root, _, event: &TerminalEvent, cx| {
                if let TerminalEvent::Zoom(steps) = event {
                    root.zoom_terminal_by(*steps, cx);
                }
            });
            self.0.insert(
                id.to_owned(),
                Mirror {
                    port,
                    view,
                    _zoom: zoom,
                },
            );
        }

        /// Every mirror's font at terminal zoom `zoom`.
        pub fn set_zoom(&mut self, zoom: ZoomStep, cx: &mut Context<RootView>) {
            for m in self.0.values() {
                m.view.update(cx, |v, cx| v.set_font(TERMINAL_FONT_PX, zoom, cx));
            }
        }

        pub fn drop_ids(&mut self, ids: &[String]) {
            for id in ids {
                self.0.remove(id);
            }
        }

        /// Keeps only mirrors whose tab still exists.
        pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
            self.0.retain(|id, _| keep(id));
        }

        pub fn attached(&mut self, id: &str, wire: Wire, stream: u32, open: bool) {
            if let Some(m) = self.0.get(id) {
                let mut port = m.port.borrow_mut();
                port.attached(wire, stream);
                port.set_open(open);
            }
        }

        pub fn frame(&mut self, id: &str, frame: StreamFrame, cx: &mut Context<RootView>) {
            let Some(m) = self.0.get(id) else { return };
            match frame {
                StreamFrame::PaintBegin(paint) => {
                    m.port.borrow_mut().paint_begin();
                    let begun = m.view.update(cx, |v, cx| v.begin_paint(paint.cols, paint.rows, cx));
                    if let Err(e) = begun {
                        eprintln!("zookeepr-app: ERROR terminal mirror: {e}");
                    }
                }
                StreamFrame::Data(bytes) => {
                    m.port.borrow_mut().data(bytes);
                    m.view.update(cx, |v, cx| v.pump(cx));
                }
                StreamFrame::PaintEnd => {
                    m.port.borrow_mut().paint_end();
                    m.view.update(cx, |v, cx| v.end_paint(cx));
                }
                // The view already fits its own bounds; the marker only orders the bytes around it.
                StreamFrame::SizeApplied(_) => {}
                StreamFrame::Close(_) => m.port.borrow_mut().detached(),
            }
        }

        pub fn detached(&mut self, id: &str) {
            if let Some(m) = self.0.get(id) {
                m.port.borrow_mut().detached();
            }
        }

        /// The link ended: nothing is sent until the next attach.
        pub fn lost_all(&mut self) {
            for m in self.0.values() {
                m.port.borrow_mut().detached();
            }
        }

        /// Input flows only while the environment is connected.
        pub fn set_open(&mut self, open: bool) {
            for m in self.0.values() {
                let mut port = m.port.borrow_mut();
                let attached = port.is_attached();
                port.set_open(open && attached);
            }
        }

        /// The visible tab paints and owns the size; the others keep parsing.
        pub fn show(&mut self, plan: &AttachPlan, cx: &mut Context<RootView>) {
            for (id, m) in &self.0 {
                let visible = plan.may_resize(id);
                m.port.borrow_mut().set_owner(visible);
                m.view.update(cx, |v, cx| v.set_visible(visible, cx));
            }
        }

        pub fn focus(&self, id: &str, window: &mut Window, cx: &mut Context<RootView>) {
            if let Some(m) = self.0.get(id) {
                let handle = m.view.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
        }

        pub fn element(&self, id: &str) -> Option<AnyElement> {
            self.0.get(id).map(|m| m.view.clone().into_any_element())
        }

        /// The view of tab `id`, for tests.
        pub fn view(&self, id: &str) -> Option<Entity<TerminalView>> {
            self.0.get(id).map(|m| m.view.clone())
        }

        pub fn set_keymap(&mut self, keymap: &Keymap, cx: &mut Context<RootView>) {
            for m in self.0.values() {
                m.view.update(cx, |v, _| v.set_keymap(keymap.clone()));
            }
        }
    }
}

/// Without a terminal view (Windows until `ghostty-vt-sys` binds it, M0.B5b) tabs have no mirror.
#[cfg(not(target_os = "linux"))]
mod mirrors {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{AnyElement, Context, Window};

    use super::RootView;
    use crate::conn::{StreamFrame, Wire};
    use crate::vm::attach_plan::AttachPlan;
    use crate::vm::keymap::Keymap;
    use crate::vm::metrics::ZoomStep;

    /// No terminal mirrors off Linux until the VT render path builds there (M1.T6 follow-up).
    #[derive(Default)]
    pub struct Mirrors(());

    impl Mirrors {
        pub fn ensure(
            &mut self,
            _: &str,
            _: &Keymap,
            _: ZoomStep,
            _: &Rc<Cell<(u16, u16)>>,
            _: &mut Window,
            _: &mut Context<RootView>,
        ) {
        }
        pub fn set_zoom(&mut self, _: ZoomStep, _: &mut Context<RootView>) {}
        pub fn drop_ids(&mut self, _: &[String]) {}
        pub fn retain(&mut self, _: impl Fn(&str) -> bool) {}
        pub fn attached(&mut self, _: &str, _: Wire, _: u32, _: bool) {}
        pub fn frame(&mut self, _: &str, _: StreamFrame, _: &mut Context<RootView>) {}
        pub fn detached(&mut self, _: &str) {}
        pub fn lost_all(&mut self) {}
        pub fn set_open(&mut self, _: bool) {}
        pub fn show(&mut self, _: &AttachPlan, _: &mut Context<RootView>) {}
        pub fn focus(&self, _: &str, _: &mut Window, _: &mut Context<RootView>) {}
        pub fn element(&self, _: &str) -> Option<AnyElement> {
            None
        }
        pub fn set_keymap(&mut self, _: &Keymap, _: &mut Context<RootView>) {}
    }
}

use mirrors::Mirrors;

/// `terminal.update {id, order|title}` from the tab strip, on the selected environment's current link.
struct TabUpdates {
    wire: Rc<RefCell<Option<Wire>>>,
    next: Rc<Cell<u64>>,
}

impl TabUpdates {
    fn send(&mut self, params: serde_json::Value) {
        if let Some(wire) = self.wire.borrow().as_ref() {
            let id = self.next.get();
            self.next.set(id + 1);
            wire.request(id, "terminal.update", params);
        }
    }
}

impl TabRequests for TabUpdates {
    fn update_order(&mut self, id: &str, order: usize) {
        self.send(json!({ "id": id, "order": order }));
    }

    fn update_title(&mut self, id: &str, title: &str) {
        self.send(json!({ "id": id, "title": title }));
    }
}

/// Everything that exists once the root is connected.
struct Session {
    inbox: Inbox,
    envs: Vec<EnvConn>,
    /// The selected environment (index into `envs`).
    selected: usize,
    /// Zero of the millisecond clock the connection states run on.
    epoch: Instant,
    /// The last grid a terminal view fitted: the size the next attach asks for.
    grid: Rc<Cell<(u16, u16)>>,
    mirrors: Mirrors,
    tabs: Entity<Tabs>,
    rail: Entity<Rail>,
    tab_wire: Rc<RefCell<Option<Wire>>>,
    /// What the strip shows.
    strip: StripInput,
    /// The visible tab.
    active: Option<String>,
    /// Pending reconnect per environment.
    retry: Vec<Option<Task<()>>>,
    /// The banner's "Core not running" fallback.
    fallback: Option<Task<()>>,
    /// `app.activate` and `focus_requested` handled.
    activations: u64,
    /// A running "Quit and stop all terminals": no reconnects; the app exits once every core answered.
    quit: Option<QuitStop>,
    /// Exited tabs already sent `terminal.close` (exit 0 closes the tab, AC-STATE-16).
    closing: Vec<String>,
    _pump: Task<()>,
}

impl Session {
    fn env(&self) -> &EnvConn {
        &self.envs[self.selected]
    }
}

/// One core's answer to the quit-and-stop's `core.stop`: the app exits once every core answered.
fn record_stop(s: &mut Session, env: usize, result: StopResult, cx: &mut Context<RootView>) {
    let id = s.envs[env].spec.id.clone();
    match s.quit.as_mut().map(|q| q.record(&id, result)) {
        Some(QuitProgress::Exit) => cx.quit(),
        Some(QuitProgress::Failed(failed)) => {
            s.quit = None;
            for (env, why) in failed {
                eprintln!("zookeepr-app: ERROR {env} did not stop: {why}");
            }
        }
        Some(QuitProgress::Waiting) | None => {}
    }
}

/// Exit 0 closes the tab (AC-STATE-16): `terminal.close` once per exited terminal of `env`.
fn close_exited(s: &mut Session, env: usize) {
    let exited: Vec<String> = s.envs[env]
        .terminals
        .iter()
        .filter(|t| !t.running && !s.closing.iter().any(|c| c == t.id.as_str()))
        .filter(|t| on_exit(t.exit_code) == ExitOutcome::CloseTab)
        .map(|t| t.id.as_str().to_owned())
        .collect();
    for id in exited {
        s.envs[env].close_terminal(&id);
        s.closing.push(id);
    }
    let listed = &s.envs[env].terminals;
    s.closing.retain(|c| listed.iter().any(|t| t.id.as_str() == c));
}

/// The app's root view.
pub struct RootView {
    ui: UiState,
    /// The panel's edge drag (M1.U25); its width shows until release.
    resize: panel_vm::Resize,
    projects: Entity<ProjectsView>,
    /// The add-project path prompt while it is open.
    prompt: Option<Entity<AddProjectView>>,
    /// The state last written (or loaded); `flush` writes only when `ui` differs.
    saved: UiState,
    store: Option<UiStore>,
    save_task: Option<Task<()>>,
    /// The first snapshot arrived: draw the layout instead of the all-bg first frame.
    snapshot: bool,
    keymap: Keymap,
    focus: FocusHandle,
    /// The open palette.
    palette: Option<Entity<PaletteView>>,
    /// The open destructive confirmation (close a busy tab, quit and stop).
    dialog: Option<Entity<ConfirmView>>,
    session: Option<Session>,
    /// The window the root is shown in; `None` while tray-only (M1.U23).
    window: Option<AnyWindowHandle>,
    /// The subscriptions bound to that window, dropped with it.
    window_subs: Vec<Subscription>,
}

impl RootView {
    /// `ui` is the loaded `ui.json`; `store` is `None` where nothing may be persisted (fixtures, tests).
    pub fn new(ui: UiState, store: Option<UiStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut root = Self::detached(ui, store, cx);
        root.bind_window(window, cx);
        root
    }

    /// A root without a window (the tray-only login start, M1.U24); [`RootView::attach_window`] shows it.
    pub fn detached(ui: UiState, store: Option<UiStore>, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let mut ui = ui;
        ui.panel.width = panel_vm::restore(ui.panel.width);
        cx.set_global(UiZoom(ui.zoom_state().ui));
        let projects = cx.new(ProjectsView::new);
        Self {
            saved: ui.clone(),
            ui,
            resize: panel_vm::Resize::default(),
            projects,
            prompt: None,
            store,
            save_task: None,
            snapshot: false,
            keymap: Keymap::defaults(),
            focus,
            palette: None,
            dialog: None,
            session: None,
            window: None,
            window_subs: Vec::new(),
        }
    }

    /// Connects to `envs` (the native environment first) and from then on fills the slots from them. `settings`
    /// is pushed to every core (`core.settings`).
    pub fn connect(&mut self, envs: Vec<EnvSpec>, settings: Settings, window: &mut Window, cx: &mut Context<Self>) {
        self.start_session(envs, settings, titlebar::chrome(window), cx);
        self.bind_window(window, cx);
    }

    /// [`RootView::connect`] without a window: the connections run tray-only until a window is attached.
    pub fn connect_detached(&mut self, envs: Vec<EnvSpec>, settings: Settings, cx: &mut Context<Self>) {
        self.start_session(envs, settings, tray_life::DETACHED_CHROME, cx);
    }

    fn start_session(&mut self, envs: Vec<EnvSpec>, settings: Settings, chrome: Chrome, cx: &mut Context<Self>) {
        let inbox = Inbox::default();
        let cell = self.terminal_cell().map_or((8, 17), |(w, h)| (to_u16(w), to_u16(h)));
        let conns: Vec<EnvConn> = envs
            .into_iter()
            .enumerate()
            .map(|(i, spec)| EnvConn::new(i, spec, settings.clone(), display(cell, DEFAULT_GRID)))
            .collect();
        let tab_wire = Rc::new(RefCell::new(None));
        let requests = TabUpdates {
            wire: tab_wire.clone(),
            next: Rc::new(Cell::new(TAB_UPDATE_IDS)),
        };
        let strip = StripInput::new(chrome);
        let tabs = cx.new(|_| Tabs::new(strip.clone(), Box::new(requests)));
        let rail = cx.new(|cx| Rail::new(RailModel::build(&RailInput::default()), cx));
        let pump = tray_life::pump(inbox.clone(), cx);
        let retry = conns.iter().map(|_| None).collect();
        self.session = Some(Session {
            inbox,
            envs: conns,
            selected: 0,
            epoch: cx.background_executor().now(),
            grid: Rc::new(Cell::new(DEFAULT_GRID)),
            mirrors: Mirrors::default(),
            tabs,
            rail,
            tab_wire,
            strip,
            active: None,
            retry,
            fallback: None,
            activations: 0,
            quit: None,
            closing: Vec::new(),
            _pump: pump,
        });
        let count = self.session.as_ref().map_or(0, |s| s.envs.len());
        for env in 0..count {
            self.spawn_link(env, cx);
        }
        self.show_layout(cx);
    }

    fn now_ms(&self, cx: &Context<Self>) -> u64 {
        self.session.as_ref().map_or(0, |s| {
            let elapsed = cx.background_executor().now().saturating_duration_since(s.epoch);
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
    }

    /// One `core connect` attempt for environment `env`; a failed spawn schedules the next.
    fn spawn_link(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        s.retry[env] = None;
        if s.envs[env].spec.launch.is_none() {
            return;
        }
        if let Err(e) = s.envs[env].connect(&s.inbox, now) {
            eprintln!("zookeepr-app: ERROR {e}");
            self.schedule_retry(env, cx);
        }
    }

    /// Arms the reconnect of `env` at its backoff time; it runs with or without a window (tray-only).
    fn schedule_retry(&mut self, env: usize, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let Some(at) = s.envs[env].state.retry_at(now) else {
            return;
        };
        if at <= now {
            self.spawn_link(env, cx);
            return;
        }
        let wait = Duration::from_millis(at - now);
        s.retry[env] = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // The root may be gone; nothing is left to reconnect then.
            let _ = this.update(cx, |this, cx| this.spawn_link(env, cx));
        }));
    }

    fn on_batch(&mut self, batch: Vec<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        for incoming in batch {
            let Some(s) = self.session.as_mut() else { return };
            let Some(conn) = s.envs.get_mut(incoming.env) else {
                continue;
            };
            let updates = conn.on_item(incoming.link, incoming.item, now);
            for update in updates {
                self.apply(incoming.env, update, window, cx);
            }
        }
        cx.notify();
    }

    fn apply(&mut self, env: usize, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let selected = env == s.selected;
        match update {
            Update::Phase => self.refresh_phase(window, cx),
            Update::Subscribed => {
                if selected {
                    *s.tab_wire.borrow_mut() = s.envs[env].wire().cloned();
                }
                let grid = s.grid.get();
                let freed = s.envs[env].resync(grid);
                s.mirrors.drop_ids(&freed);
                self.push_views(window, cx);
            }
            Update::Terminals => {
                close_exited(s, env);
                if selected {
                    self.refresh_tabs(window, cx);
                }
            }
            Update::Projects => {
                if selected {
                    let rows = s.envs[env].projects();
                    self.set_projects(&rows, cx);
                    self.refresh_tabs(window, cx);
                }
            }
            Update::TerminalCreated(id) => {
                if selected {
                    self.select_tab(Some(id), window, cx);
                    self.refresh_tabs(window, cx);
                }
            }
            Update::ProjectAdded(id) => {
                if selected {
                    let rows = s.envs[env].projects();
                    self.set_projects(&rows, cx);
                    self.projects.update(cx, |p, cx| p.select(&id, cx));
                }
            }
            Update::ProjectAddFailed { path, message } => self.add_project_failed(&path, &message, window, cx),
            Update::Attached { terminal, stream } => {
                let open = s.envs[env].state.accepts_input();
                if let Some(wire) = s.envs[env].wire().cloned() {
                    s.mirrors.attached(&terminal, wire, stream, open);
                }
                let plan = s.envs[env].plan.clone();
                s.mirrors.show(&plan, cx);
            }
            Update::Stream { terminal, frame } => s.mirrors.frame(&terminal, frame, cx),
            Update::Closed { terminal, .. } => s.mirrors.detached(&terminal),
            Update::Lost { freed } => {
                s.mirrors.drop_ids(&freed);
                s.mirrors.lost_all();
                if selected {
                    *s.tab_wire.borrow_mut() = None;
                }
                // A stopped core is not restarted while the app quits.
                if s.quit.is_none() {
                    self.schedule_retry(env, cx);
                }
            }
            Update::Stopped(result) => record_stop(s, env, result, cx),
            Update::Activate(target) => {
                let terminal = target.terminal.map(|t| t.as_str().to_owned());
                self.activate(terminal, window, cx);
            }
            Update::FocusRequested(target) => {
                if let Some(project) = target.project {
                    self.projects.update(cx, |p, cx| p.select(project.as_str(), cx));
                }
                let terminal = target.terminal.map(|t| t.as_str().to_owned());
                self.activate(terminal, window, cx);
            }
            Update::CloseChecked(id) => {
                if selected {
                    self.decide_close(&id, window, cx);
                }
            }
            Update::Failed(message) => eprintln!("zookeepr-app: {message}"),
        }
    }

    /// Raises and focuses the window (`app.activate`, `focus_requested`), showing `terminal` when given.
    fn activate(&mut self, terminal: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.session.as_mut() {
            s.activations += 1;
        }
        window.activate_window();
        if let Some(id) = terminal {
            self.select_tab(Some(id), window, cx);
            self.refresh_tabs(window, cx);
        }
        self.push_views(window, cx);
    }

    /// How many `app.activate` / `focus_requested` events raised the window.
    pub fn activations(&self) -> u64 {
        self.session.as_ref().map_or(0, |s| s.activations)
    }

    /// The selected environment's core pid while connected.
    pub fn core_pid(&self) -> Option<u32> {
        self.session.as_ref().and_then(|s| s.env().core_pid())
    }

    /// The selected environment's connection phase.
    pub fn phase(&self) -> Option<Phase> {
        self.session.as_ref().map(|s| s.env().state.phase())
    }

    /// The banner shown now, if any.
    pub fn banner(&self, cx: &Context<Self>) -> Option<Banner> {
        let s = self.session.as_ref()?;
        s.env().state.banner(self.now_ms(cx), &s.env().spec.name)
    }

    /// The visible tab.
    pub fn active_tab(&self) -> Option<&str> {
        self.session.as_ref().and_then(|s| s.active.as_deref())
    }

    /// The tabs of the strip, in order.
    pub fn tab_ids(&self, cx: &gpui::App) -> Vec<String> {
        self.session.as_ref().map_or_else(Vec::new, |s| {
            s.tabs.read(cx).model().tabs().iter().map(|t| t.id.clone()).collect()
        })
    }

    /// The terminal view of tab `id`, while it is attached.
    #[cfg(target_os = "linux")]
    pub fn terminal_view(&self, id: &str) -> Option<Entity<crate::ui::terminal_view::TerminalView>> {
        self.session.as_ref().and_then(|s| s.mirrors.view(id))
    }

    /// Title, rail, banner timer and input gating after a phase change.
    fn refresh_phase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_mut() else { return };
        let conn = &s.envs[s.selected];
        window.set_window_title(conn.state.title());
        s.mirrors.set_open(conn.state.accepts_input());
        let input = RailInput {
            native: s
                .envs
                .iter()
                .find(|e| e.spec.id == NATIVE_ID)
                .map(|e| match e.state.phase() {
                    Phase::Connected => EnvState::Connected,
                    _ => EnvState::Starting,
                }),
            selected: Some(conn.spec.id.clone()),
            notes: s
                .envs
                .iter()
                .filter_map(|e| match e.state.banner(now, &e.spec.name) {
                    Some(b @ Banner::Degraded { .. }) => Some((e.spec.id.clone(), b.text())),
                    _ => None,
                })
                .collect(),
            ..RailInput::default()
        };
        let model = RailModel::build(&input);
        s.rail.update(cx, |rail, cx| rail.set_model(model, cx));
        s.fallback = conn.state.banner_changes_at(now).map(|at| {
            let wait = Duration::from_millis(at - now);
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update_in(cx, |this, window, cx| this.refresh_phase(window, cx));
            })
        });
        cx.notify();
    }

    /// The selected project's tabs (every tab while there is no project).
    fn visible_terminals(&self, cx: &gpui::App) -> Vec<TerminalInfo> {
        let Some(s) = self.session.as_ref() else {
            return Vec::new();
        };
        let terminals = &s.env().terminals;
        let list = self.projects.read(cx).list();
        if list.rows().is_empty() {
            return terminals.clone();
        }
        list.tabs_of_selected(terminals, |t| t.cwd.as_str())
            .into_iter()
            .cloned()
            .collect()
    }

    /// Rebuilds the strip; keeps the visible tab when it is still listed, else shows the first.
    fn refresh_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terminals = self.visible_terminals(cx);
        let Some(s) = self.session.as_mut() else { return };
        let ids: Vec<String> = s.env().terminals.iter().map(|t| t.id.as_str().to_owned()).collect();
        s.mirrors.retain(|id| ids.iter().any(|t| t == id));
        let keep = s
            .active
            .as_deref()
            .filter(|a| terminals.iter().any(|t| t.id.as_str() == *a))
            .map(str::to_owned);
        let active = keep.or_else(|| terminals.first().map(|t| t.id.as_str().to_owned()));
        if active != s.active {
            self.select_tab(active.clone(), window, cx);
        }
        let label = self.worktree_label(cx);
        let Some(s) = self.session.as_mut() else { return };
        let mut input = StripInput::new(titlebar::chrome(window));
        input.tabs = terminals
            .iter()
            .map(|t| TabInput {
                id: t.id.as_str().to_owned(),
                harness: Harness::Shell,
                name: t.title.clone(),
                osc_title: None,
                user_title: None,
                status: None,
            })
            .collect();
        input.active = active;
        input.worktree_label = label;
        s.strip = input.clone();
        s.tabs.update(cx, |tabs, cx| tabs.set_input(input, cx));
        cx.notify();
    }

    /// Makes `id` the visible tab: its mirror exists before the attach goes out; the attach plan detaches the
    /// LRU's overflow.
    fn select_tab(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let keymap = self.keymap.clone();
        let zoom = self.ui.zoom_state().terminal;
        let Some(s) = self.session.as_mut() else { return };
        if let Some(id) = &id {
            s.mirrors.ensure(id, &keymap, zoom, &s.grid, window, cx);
        }
        let grid = s.grid.get();
        let conn = &mut s.envs[s.selected];
        let freed = conn.show(id.as_deref(), grid);
        s.mirrors.drop_ids(&freed);
        let plan = conn.plan.clone();
        s.mirrors.show(&plan, cx);
        s.active = id.clone();
        if self.palette.is_none() && self.prompt.is_none() && self.dialog.is_none() {
            match &id {
                Some(id) => s.mirrors.focus(id, window, cx),
                // The focused view may be gone with its tab: global chords still reach the root.
                None => window.focus(&self.focus, cx),
            }
        }
        self.push_views(window, cx);
        cx.notify();
    }

    /// `app.view` on every connection (AC-PROTO-38).
    fn push_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.projects.read(cx).list().selected_id().map(str::to_owned);
        let focused = window.is_window_active();
        let Some(s) = self.session.as_mut() else { return };
        let selected_env = s.env().spec.id.clone();
        let input = ViewInput {
            shown: true,
            focused,
            selected_env: &selected_env,
            selected_project: project.as_deref(),
            visible_terminal: s.active.as_deref(),
        };
        let views: Vec<_> = s.envs.iter().map(|e| view_for(&e.spec.id, &input)).collect();
        for (conn, view) in s.envs.iter_mut().zip(views) {
            conn.push_view(view);
        }
    }

    /// `tab.new` and `+`: a shell in the selected project's root (the core's home without a project).
    fn new_tab(&mut self, cx: &mut Context<Self>) {
        let root = self.projects.read(cx).list().selected().map(|p| p.root.clone());
        if let Some(s) = self.session.as_mut() {
            let conn = &mut s.envs[s.selected];
            conn.new_terminal(root.as_deref());
        }
    }

    /// `tab.close`, `×`: a running tab's foreground program is read first (`terminal.list`), then
    /// [`Self::decide_close`] runs on the answer; an exited one is decided at once.
    fn close_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(running) = s
            .env()
            .terminals
            .iter()
            .find(|t| t.id.as_str() == id)
            .map(|t| t.running)
        else {
            return;
        };
        if running {
            s.envs[s.selected].check_close(id);
        } else {
            self.decide_close(id, window, cx);
        }
    }

    /// Closes at once, or asks first when the tab runs something that closing would stop.
    fn decide_close(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let worktree = self.projects.read(cx).list().selected().map(|p| p.name.clone());
        let Some(s) = self.session.as_ref() else { return };
        let Some(info) = s.env().terminals.iter().find(|t| t.id.as_str() == id) else {
            return;
        };
        let worktree = worktree.unwrap_or_else(|| s.env().spec.name.clone());
        let facts = TabFacts {
            id,
            harness: Harness::Shell,
            status: None,
            running: info.running,
            foreground_child: info.foreground.as_deref(),
            worktree: &worktree,
        };
        match tab_close(&facts) {
            TabClose::Now(action) => self.perform(action, cx),
            TabClose::Confirm(dialog) => self.open_dialog(dialog, window, cx),
        }
    }

    /// A decided (or confirmed) destructive action.
    fn perform(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        match action {
            Action::CloseTab { id } => {
                s.envs[s.selected].close_terminal(&id);
            }
            Action::QuitAndStop => {
                let envs = s.rail.read(cx).model().envs.clone();
                let quit = QuitStop::new(&envs);
                for target in quit.targets() {
                    if let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == target) {
                        conn.stop_core();
                    }
                }
                let progress = quit.progress();
                s.quit = Some(quit);
                if progress == QuitProgress::Exit {
                    cx.quit();
                }
            }
        }
    }

    fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| ConfirmView::new(dialog, cx));
        cx.subscribe_in(&view, window, |this, view, event: &ConfirmEvent, window, cx| {
            let ConfirmEvent::Resolved(resolution) = *event;
            let action = view.read(cx).dialog().action.clone();
            this.dialog = None;
            this.focus_terminal(window, cx);
            if resolution == Resolution::Confirmed {
                this.perform(action, cx);
            }
            cx.notify();
        })
        .detach();
        window.focus(&view.focus_handle(cx), cx);
        self.dialog = Some(view);
        cx.notify();
    }

    /// `tab.next` / `tab.prev`, wrapping.
    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.tab_ids(cx);
        let Some(s) = self.session.as_ref() else { return };
        if ids.is_empty() {
            return;
        }
        let at = s
            .active
            .as_ref()
            .and_then(|a| ids.iter().position(|i| i == a))
            .unwrap_or(0);
        let next = if forward {
            (at + 1) % ids.len()
        } else {
            (at + ids.len() - 1) % ids.len()
        };
        self.select_tab(Some(ids[next].clone()), window, cx);
        self.refresh_tabs(window, cx);
    }

    fn tabs_event(&mut self, event: TabsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TabsEvent::Activate(id) => {
                self.select_tab(Some(id), window, cx);
                self.refresh_tabs(window, cx);
            }
            TabsEvent::Close(id) => self.close_tab(&id, window, cx),
            TabsEvent::NewTab(_) | TabsEvent::Choose(_) => self.new_tab(cx),
            TabsEvent::ShowPanel => self.toggle_panel(cx),
            TabsEvent::CloseWindow => window.remove_window(),
        }
    }

    fn rail_action(&mut self, action: RailAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RailAction::SelectEnv(id) => {
                let Some(s) = self.session.as_mut() else { return };
                if let Some(i) = s.envs.iter().position(|e| e.spec.id == id)
                    && i != s.selected
                {
                    s.selected = i;
                    s.active = None;
                    *s.tab_wire.borrow_mut() = s.envs[i].wire().cloned();
                    let rows = s.envs[i].projects();
                    self.set_projects(&rows, cx);
                    self.refresh_phase(window, cx);
                    self.refresh_tabs(window, cx);
                    self.push_views(window, cx);
                }
            }
            RailAction::OpenSettings => {
                let items = actions::settings_items(&self.keymap);
                self.open_palette(Palette::open(Mode::Settings, items), window, cx);
            }
            RailAction::Leave => self.focus_terminal(window, cx),
            // Go to session (M2) and the usage popover (M3.U9) join with their tasks.
            RailAction::OpenSearch | RailAction::OpenUsage(_) => {}
        }
    }

    /// Focus back to the visible terminal, else the root.
    fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.session.as_ref().and_then(|s| s.active.clone()) {
            Some(id) => {
                if let Some(s) = self.session.as_ref() {
                    s.mirrors.focus(&id, window, cx);
                }
            }
            None => window.focus(&self.focus, cx),
        }
    }

    /// The banner's action `label`: "Restart core" retries at once (spawn-if-absent), "Open logs folder" opens
    /// the state dir, the update banner's action restarts the core.
    fn banner_action(&mut self, label: &str, cx: &mut Context<Self>) {
        if label == OPEN_LOGS {
            self.open_logs(cx);
            return;
        }
        let Some(s) = self.session.as_mut() else { return };
        let env = s.selected;
        match s.envs[env].state.phase() {
            Phase::Refused { .. } => {
                s.envs[env].restart_core();
            }
            _ => {
                s.envs[env].state.restart();
                self.schedule_retry(env, cx);
            }
        }
    }

    fn open_logs(&self, cx: &mut Context<Self>) {
        match crate::ui::window::state_dir() {
            Ok(dir) => cx.open_with_system(&dir),
            Err(e) => eprintln!("zookeepr-app: ERROR no logs folder: {e}"),
        }
    }

    fn open_palette(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PaletteView::new(palette, cx));
        window.focus(&view.focus_handle(cx), cx);
        self.palette = Some(view);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus_terminal(window, cx);
        cx.notify();
    }

    /// The first snapshot arrived: from now on the layout is drawn.
    pub fn show_layout(&mut self, cx: &mut Context<Self>) {
        self.snapshot = true;
        cx.notify();
    }

    pub fn ui_state(&self) -> &UiState {
        &self.ui
    }

    /// The project list, for the app to feed ([`RootView::set_projects`]) and for tests to read.
    pub fn projects(&self) -> &Entity<ProjectsView> {
        &self.projects
    }

    /// Replaces the project list's rows from `source`.
    pub fn set_projects(&mut self, source: &dyn ProjectsSource, cx: &mut Context<Self>) {
        self.projects.update(cx, |projects, cx| projects.refresh(source, cx));
    }

    /// The palette action `id` when the root owns it: `palette.open`, `sidebar.toggle`, `panel.reset_width`,
    /// `project.add`, `logs.open`, the zoom actions and rows, and once connected `tab.new`, `tab.close`,
    /// `tab.next`, `tab.prev`.
    pub fn run_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(action) = ZoomAction::from_id(id) {
            self.change_zoom(cx, |zoom| zoom.apply(ZoomTarget::Terminal, action));
            return true;
        }
        if let Some(pick) = ZoomPick::from_id(id) {
            self.change_zoom(cx, |zoom| zoom.set(pick.target, pick.step));
            return true;
        }
        match id {
            actions::PALETTE_OPEN => {
                let items = actions::command_items(&self.keymap);
                self.open_palette(Palette::open(Mode::Commands, items), window, cx);
            }
            SIDEBAR_TOGGLE => self.toggle_panel(cx),
            PANEL_RESET_WIDTH => self.reset_panel_width(cx),
            PROJECT_ADD => self.open_add_project(PathPrompt::new(), window, cx),
            LOGS_OPEN => self.open_logs(cx),
            CORE_STOP if self.session.is_some() => self.open_dialog(quit_stop_dialog(), window, cx),
            TAB_NEW if self.session.is_some() => self.new_tab(cx),
            TAB_CLOSE if self.session.is_some() => {
                if let Some(id) = self.active_tab().map(str::to_owned) {
                    self.close_tab(&id, window, cx);
                }
            }
            TAB_NEXT if self.session.is_some() => self.cycle_tab(true, window, cx),
            TAB_PREV if self.session.is_some() => self.cycle_tab(false, window, cx),
            _ => return false,
        }
        true
    }

    /// Both zoom levels as stored (clamped to the table).
    pub fn zoom(&self) -> ZoomState {
        self.ui.zoom_state()
    }

    /// The terminal cell at the current terminal zoom, in whole px at scale 1 (advance, height): the font every
    /// terminal view is given.
    pub fn terminal_cell(&self) -> Option<(u32, u32)> {
        CellMetrics::terminal(TERMINAL_FONT_PX, self.ui.zoom_state().terminal, 1.0).map(|m| (m.advance, m.height))
    }

    /// `Ctrl+wheel` over a terminal: `steps` zoom steps on the terminal level (positive zooms in).
    pub fn zoom_terminal_by(&mut self, steps: i32, cx: &mut Context<Self>) {
        self.change_zoom(cx, |zoom| zoom.step(ZoomTarget::Terminal, steps));
    }

    /// Applies `change` to the zoom levels; a change reaches the terminal views and the chrome and is written to
    /// `ui.json` (debounced).
    fn change_zoom(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ZoomState) -> bool) {
        let mut zoom = self.ui.zoom_state();
        if !change(&mut zoom) {
            return;
        }
        self.ui.set_zoom_state(zoom);
        cx.set_global(UiZoom(zoom.ui));
        if let Some(s) = self.session.as_mut() {
            s.mirrors.set_zoom(zoom.terminal, cx);
            s.tabs.update(cx, |_, cx| cx.notify());
            s.rail.update(cx, |_, cx| cx.notify());
        }
        self.projects.update(cx, |_, cx| cx.notify());
        self.changed(cx);
        cx.notify();
    }

    /// The panel's width as laid out: the running drag's, the stored one, or 0 while collapsed.
    fn panel_width(&self) -> u32 {
        if self.ui.panel.visible {
            self.resize.width(self.ui.panel.width)
        } else {
            0
        }
    }

    /// Restores the default width (double-click on the handle, `panel.reset_width`) and persists it.
    pub fn reset_panel_width(&mut self, cx: &mut Context<Self>) {
        self.resize.cancel();
        if let Some(width) = panel_vm::reset(self.ui.panel.width) {
            self.ui.panel.width = width;
            self.changed(cx);
        }
        cx.notify();
    }

    fn resize_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let x = f32::from(event.position.x);
        if self.resize.press(event.click_count, x, self.ui.panel.width) == Press::Reset {
            self.reset_panel_width(cx);
        }
    }

    fn resize_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.resize.active() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            // The release happened where no event reached us.
            self.finish_resize(cx);
        } else if self.resize.moved(f32::from(event.position.x)) {
            cx.notify();
        }
    }

    fn resize_release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_resize(cx);
    }

    /// Ends the drag: the final width is stored and written once (debounced) when it differs from the stored one.
    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if !self.resize.active() {
            return;
        }
        if let Some(width) = self.resize.release(self.ui.panel.width) {
            self.ui.panel.width = width;
            self.changed(cx);
        }
        cx.notify();
    }

    /// Opens the add-project path prompt and focuses its field.
    fn open_add_project(&mut self, prompt: PathPrompt, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| AddProjectView::new(prompt, window, cx));
        cx.subscribe_in(&view, window, |this, _, event: &PromptEvent, window, cx| {
            if let PromptEvent::Submit(path) = event {
                match this.session.as_mut() {
                    Some(s) => {
                        s.envs[s.selected].add_project(path);
                    }
                    None => cx.emit(RootEvent::AddProject(path.clone())),
                }
            }
            this.close_prompt(window, cx);
        })
        .detach();
        window.focus(&gpui::Focusable::focus_handle(&view, cx), cx);
        self.prompt = Some(view);
        cx.notify();
    }

    /// Closes the prompt and returns focus to the invoker of the palette step (the terminal, else the root).
    fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        self.focus_terminal(window, cx);
        cx.notify();
    }

    /// `project.add` refused `path`: the prompt opens again with `message` under the field.
    pub fn add_project_failed(&mut self, path: &str, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_add_project(PathPrompt::failed(path, message), window, cx);
    }

    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        if let Some(s) = self.session.as_mut() {
            s.mirrors.set_keymap(&keymap, cx);
        }
        self.keymap = keymap;
    }

    /// `sidebar.toggle` / `panel.head.hide` / `tabs.show_panel`: collapses or restores the panel; the rail stays.
    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        self.resize.cancel();
        self.ui.panel.visible = !self.ui.panel.visible;
        self.changed(cx);
        let label = self.worktree_label(cx);
        if let Some(s) = self.session.as_mut() {
            s.strip.worktree_label = label;
            let input = s.strip.clone();
            s.tabs.update(cx, |tabs, cx| tabs.set_input(input, cx));
        }
        cx.notify();
    }

    /// The selected project's name, shown before the tabs while the panel is collapsed.
    fn worktree_label(&self, cx: &gpui::App) -> Option<String> {
        if self.ui.panel.visible {
            return None;
        }
        self.projects.read(cx).list().selected().map(|p| p.name.clone())
    }

    /// Takes the window's current restore bounds into the state (on open and on every move or resize).
    pub fn record_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Fullscreen(b) => (b, false),
        };
        let geometry = ui_state::geometry(
            Rect {
                x: f32::from(bounds.origin.x),
                y: f32::from(bounds.origin.y),
                w: f32::from(bounds.size.width),
                h: f32::from(bounds.size.height),
            },
            maximized,
        );
        if self.ui.window != Some(geometry) {
            self.ui.window = Some(geometry);
            self.changed(cx);
        }
    }

    /// Schedules one debounced write for a burst of changes.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.store.is_none() || self.save_task.is_some() {
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SAVE_DEBOUNCE_MS))
                .await;
            // The view may be gone (window closed); its close handler already flushed.
            let _ = this.update(cx, |this, _| {
                this.save_task = None;
                this.flush();
            });
        }));
    }

    /// Writes `ui.json` now when the state changed since the last write.
    pub fn flush(&mut self) {
        if self.ui == self.saved {
            return;
        }
        let Some(store) = &self.store else { return };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        match store.save(&self.ui, now) {
            Ok(()) => self.saved = self.ui.clone(),
            Err(e) => eprintln!("zookeepr-app: {e}"),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let Some(key) = Key::parse(&stroke.key) else { return };
        let chord = Chord {
            ctrl: stroke.modifiers.control,
            shift: stroke.modifiers.shift,
            alt: stroke.modifiers.alt,
            key,
        };
        if let Route::Global(id) = keymap::dispatch(&self.keymap, false, Focus::Terminal, chord)
            && self.run_action(id, window, cx)
        {
            cx.stop_propagation();
        }
    }

    /// An open dialog takes its keys and swallows every other chord; while the palette is open its keys come
    /// first (palette → global → query field).
    fn capture_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let chord = actions::chord_from_keystroke(&event.keystroke);
        if let Some(dialog) = self.dialog.clone() {
            if let Some(key) = chord.and_then(DialogKey::from_chord) {
                dialog.update(cx, |view, cx| view.handle_key(key, cx));
            }
            cx.stop_propagation();
            return;
        }
        let Some(view) = self.palette.clone() else { return };
        let Some(chord) = chord else { return };
        match keymap::dispatch(&self.keymap, true, Focus::Field, chord) {
            Route::Palette(key) => match view.update(cx, |view, cx| view.handle_key(key, cx)) {
                Outcome::Stay => {}
                Outcome::Close => self.close_palette(window, cx),
                Outcome::Run(id) => {
                    self.close_palette(window, cx);
                    self.run_action(id, window, cx);
                }
            },
            Route::Global(id) => {
                self.close_palette(window, cx);
                self.run_action(id, window, cx);
            }
            Route::PaletteQuery | Route::Field | Route::List(_) | Route::Terminal | Route::Ignore => return,
        }
        cx.stop_propagation();
    }

    /// The connection banner above the terminal (`term.banner:<key>`).
    fn banner_row(&self, banner: &Banner, cx: &mut Context<Self>) -> impl IntoElement {
        let actions: Vec<AnyElement> = banner
            .actions()
            .into_iter()
            .map(|label| {
                let id = format!("term.banner.action:{label}");
                let action = label.clone();
                ui_id(
                    div()
                        .id(gpui::SharedString::from(id.clone()))
                        .flex_none()
                        .text_color(theme::FG)
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.banner_action(&action, cx))),
                    id,
                )
                .into_any_element()
            })
            .collect();
        ui_id(
            div()
                .w_full()
                .h(px(BANNER_HEIGHT))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(TERM_PADDING_X))
                .border_b(px(theme::HAIRLINE))
                .border_color(theme::LINE)
                .child(
                    div()
                        .font(fonts::ui_font(400))
                        .text_size(px(ICON_BOX))
                        .text_color(theme::ERROR.color)
                        .child(DISCONNECTED_GLYPH.to_string()),
                )
                .child(div().flex_1().text_color(theme::FG).child(banner.text()))
                .children(actions),
            format!("term.banner:{}", banner.key()),
        )
    }

    /// The work column's terminal slot once connected: the banner, then the visible tab's view.
    fn connected_term(&self, s: &Session, banner: Option<Banner>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut term = div().flex_1().min_h_0().w_full().flex().flex_col();
        if let Some(banner) = &banner {
            term = term.child(self.banner_row(banner, cx));
        }
        let body = div().flex_1().min_h_0().w_full();
        let body = match s.active.as_deref().and_then(|id| s.mirrors.element(id)) {
            Some(view) => body.child(view),
            None => body.py(px(TERM_PADDING_Y)).px(px(TERM_PADDING_X)),
        };
        ui_id(term.child(body), "term")
    }

    fn tool(&self, id: &'static str, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        ui_id(
            div()
                .id(id)
                .w(px(width))
                .h(px(PANEL_TOOL))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::MUTED)
                .child(
                    // Symbols Nerd Font cannot be a primary font (D28): the glyph comes from Geist's fallback.
                    div()
                        .font(fonts::ui_font(400))
                        .text_size(px(ICON_BOX))
                        .line_height(px(ICON_BOX))
                        .child(PANEL_TOGGLE_ICON.to_string()),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(cx))),
            id,
        )
    }

    /// The panel; `env` is the selected environment's label for the head (AC-PANEL-02), `None` before connecting.
    fn panel(&self, env: Option<SharedString>, cx: &mut Context<Self>) -> impl IntoElement {
        panel::slot(
            self.panel_width(),
            UiZoom::get(cx),
            env,
            self.tool("panel.head.hide", PANEL_TOOL, cx),
            self.projects.clone(),
        )
    }

    fn strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut strip = div()
            .w_full()
            .h(UiZoom::px(cx, HEAD_HEIGHT))
            .flex_none()
            .flex()
            .border_b(px(theme::HAIRLINE))
            .border_color(theme::LINE);
        if !self.ui.panel.visible {
            strip = strip.child(ui_id(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(COLLAPSED_LABEL_PADDING_LEFT))
                    .pr(px(COLLAPSED_LABEL_PADDING_RIGHT))
                    .border_r(px(theme::HAIRLINE))
                    .border_color(theme::LINE)
                    .child(self.tool("tabs.show_panel", COLLAPSED_TOGGLE_WIDTH, cx)),
                "tabs.worktree",
            ));
        }
        ui_id(strip, "tabs")
    }
}

impl EventEmitter<RootEvent> for RootView {}

/// A pixel metric as a whole number of px.
fn to_u16(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// A full-size overlay that dims what is under it to base × (1 − `colors.disconnected_dim_opacity`).
fn dim() -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .bg(theme::BG.alpha(theme::DISCONNECTED_DIM_OPACITY))
}

impl Render for RootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("window.root")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::capture_key))
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .bg(theme::BG);
        if !self.snapshot {
            return ui_id(root, "window.root").into_any_element();
        }
        if let Some(s) = self.session.take() {
            let element = self.render_connected(root, &s, cx);
            self.session = Some(s);
            return element;
        }
        let mut row = root
            .relative()
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::resize_release))
            .flex()
            .flex_row()
            .text_color(theme::FG)
            .font(fonts::ui_font(400))
            .text_size(UiZoom::px(cx, UI_TEXT_SIZE))
            .child(ui_id(div().w(px(RAIL_WIDTH)).h_full().flex_none(), "rail"))
            .child(div().w(px(theme::HAIRLINE)).h_full().flex_none().bg(theme::LINE));
        if self.ui.panel.visible {
            row = row.child(self.panel(None, cx));
        }
        let work = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.strip(cx))
            .child(ui_id(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(px(TERM_PADDING_Y))
                    .px(px(TERM_PADDING_X)),
                "term",
            ));
        row = row.child(work);
        if self.ui.panel.visible {
            row = row.child(panel::resize_handle(
                self.panel_width(),
                cx.listener(Self::resize_press),
            ));
        }
        if let Some(prompt) = &self.prompt {
            row = row.child(prompt.clone());
        }
        if let Some(palette) = &self.palette {
            row = row.child(palette.clone());
        }
        ui_id(row, "window.root").into_any_element()
    }
}

impl RootView {
    /// The layout once connected: the rail view, the panel, the tab strip view over the terminal; frozen and
    /// dimmed while the selected environment is disconnected.
    fn render_connected(&mut self, root: gpui::Stateful<gpui::Div>, s: &Session, cx: &mut Context<Self>) -> AnyElement {
        let now = self.now_ms_at(s, cx);
        let state = &s.env().state;
        let banner = state.banner(now, &s.env().spec.name);
        let frozen = state.frozen();
        let mut row = root
            .relative()
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::resize_release))
            .flex()
            .flex_row()
            .text_color(theme::FG)
            .font(fonts::ui_font(400))
            .text_size(UiZoom::px(cx, UI_TEXT_SIZE))
            .child(s.rail.clone());
        if self.ui.panel.visible {
            let env = env_label(&s.env().spec.id, &s.env().spec.name);
            let mut slot = div()
                .relative()
                .h_full()
                .flex_none()
                .child(self.panel(Some(env.into()), cx));
            if frozen {
                slot = slot.child(dim());
            }
            row = row.child(slot);
        }
        let mut term = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(self.connected_term(s, banner, cx));
        if frozen {
            term = term.child(dim());
        }
        let work = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(s.tabs.clone())
            .child(term);
        row = row.child(work);
        if self.ui.panel.visible {
            row = row.child(panel::resize_handle(
                self.panel_width(),
                cx.listener(Self::resize_press),
            ));
        }
        if let Some(prompt) = &self.prompt {
            row = row.child(prompt.clone());
        }
        if let Some(palette) = &self.palette {
            row = row.child(palette.clone());
        }
        if let Some(dialog) = &self.dialog {
            row = row.child(dialog.clone());
        }
        ui_id(row, "window.root").into_any_element()
    }

    fn now_ms_at(&self, s: &Session, cx: &Context<Self>) -> u64 {
        let elapsed = cx.background_executor().now().saturating_duration_since(s.epoch);
        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    }
}
