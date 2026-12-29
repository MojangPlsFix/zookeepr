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
//!
//! Config (M1.U19, M1.U20): the keymap comes from `[keys]` of the [`AppConfig`] global and is rebuilt, with the
//! rail, after every applied reload (`config.reload`, or a focus with a changed file). The rail lists the
//! discovered distros; at start a stopped one connects (boots) only when its snapshot had live agents or it is the
//! selected environment (D42, `vm/boot.rs`), afterwards only once the user confirms its start from the panel notice
//! (M1.U16, M1.U17, D37), and a connecting one shows `Starting <env>` (AC-STATE-07). Without the global (fixtures,
//! tests) the defaults apply and only the given environments exist.
//!
//! Tabs (M1.U13, M1.U14): the selected project's tabs are those started in its worktree, wherever they `cd`
//! since; `tab.rename` opens a palette text step, `tab.move_left`/`tab.move_right` move the visible tab, and a tab
//! whose program exited non-zero keeps its screen under an `Exited with code N` bar with Restart and Close tab.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, AnyWindowHandle, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    px,
};
use serde_json::json;
use zookeepr_proto::msg::TerminalInfo;

use crate::conn::env::{EnvConn, Update};
use crate::conn::{Inbox, Incoming, Wire};
use crate::ui::theme::Hairlines as _;
use crate::ui::window::dev_mark;
use crate::ui::{
    close_confirm::ConfirmView,
    palette::PaletteView,
    projects::{ProjectsEvent, ProjectsView},
    rail::Rail,
    skills::SkillsView,
    tabs::{Tabs, TabsEvent},
    test_ids::ui_id,
    text_input, theme,
    window::AppConfig,
};
use crate::vm::close::QuitStop;
use crate::vm::conn_state::{Banner, Phase, ViewInput, view_for};
use crate::vm::env_chooser::{Chooser, StartPrompt};
use crate::vm::keymap::Keymap;
use crate::vm::metrics::{TerminalFont, ZoomStep};
use crate::vm::panel as panel_vm;
use crate::vm::rail::{EnvState, NativeOs, RailAction, wsl_env_id};
use crate::vm::saver::Saver;
use crate::vm::search::Search;
use crate::vm::tabs::{Chrome, PendingTabs, StripInput, TabRequests};
use crate::vm::ui_state::UiState;

mod agents;
mod app_asks;
mod app_config;
mod apply;
mod ask;
/// The cores' updates, batch by batch, and what of them is drawn.
mod batch;
/// Opening a closed tab again.
mod clones;
mod closed;
mod commands;
mod comment_actions;
/// The banner about problems in `config.toml` (AC-CONFIG-01).
mod config;
/// WSL distros installed or unregistered while the app runs (D37).
mod distro_add;
mod distros;
/// The E2E invariant checker's facts (`$.facts`, testing/E2E.md §2.6).
#[cfg(feature = "test-hooks")]
mod e2e_facts;
/// The Edit modal's actions, keys and saves (M2.U5).
mod editing;
mod env_edit;
mod envs;
/// The kept errors: the count at the gear and the list.
mod errors;
mod file_actions;
/// "Files and changes": the sidebar and the page of its tab.
mod files;
mod flows;
mod focus;
mod front;
mod held_note;
mod keyboard;
mod keys;
mod layout;
mod links;
mod overlays;
mod paste;
/// The user's own programs in the new-tab menu and the palette.
mod programs;
/// `Quit zookeepr`: the question, the stop and its answers.
mod quit_stop;
mod render;
mod search;
mod send;
/// Linux servers over SSH: their dialog and what it does.
mod server_remove;
mod servers;
mod session;
/// The settings page (AC-CONFIG-07).
mod set_up;
mod settings;
/// The agents' setup: the question, the bar and "Set up all" (User decisions 2026-12-22).
mod setup;
/// The Agents page (M3.U12).
mod skills;
/// The environment snapshots (`envs/*.json`, M2.D2), and the writes of them and of `ui.json`.
mod snapshots;
mod sounds;
/// Agent status: glyphs, badges, the spinner timer (M3.U3, M3.U4, M3.U10).
mod status;
/// A tab's menu, and its pin.
mod tab_menu;
mod tabs;
mod taskbar;
mod terminal_actions;
/// OS notifications (M3.U9): toasts from `attention` and `notify`, a click opening the exact tab.
mod toasts;
/// The tray menu's content, and where a click outside the window leads.
mod tray;
/// Closing the window without dropping the root (M1.U23): binding to a window, tray-only event handling.
mod tray_life;
mod tree;
/// `Update agents before they resume?` (User decisions 2026-12-22).
mod update_first;
/// The app's own update (D55): the check, the notice and "Update now".
mod updates;
/// The rail's usage buttons, the usage popover and the reload (M4.U2, M4.U3, M4.U6).
mod usage;
mod variables;
/// Which terminal the user sees (`app.view`).
mod view;
/// The terminal zoom pill.
mod zoom;

pub use distros::follow_distros;
pub use sounds::Sounds;
pub use taskbar::Taskbar;
pub use toasts::Toasts;
pub use tray::Errand;
pub use updates::{Jobs as UpdateJobs, follow_updates};

/// `metrics.rail.width`: the rail, excluding its right hairline (D26).
pub const RAIL_WIDTH: f32 = 44.0;

/// A running panel slide: `opening` (expanding) or collapsing.
struct PanelSlide {
    opening: bool,
    slide: crate::ui::motion::Slide,
}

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
pub const TERM_PADDING_Y: f32 = 8.0;
pub const TERM_PADDING_X: f32 = 8.0;
/// `metrics.icon_box`.
pub const ICON_BOX: f32 = 14.0;
/// The `type.roles.panel_head` size, the chrome default.
const UI_TEXT_SIZE: f32 = 13.0;
/// The `sidebar.toggle` action id (PLAN §Keybindings).
const SIDEBAR_TOGGLE: &str = "sidebar.toggle";
/// The palette actions the root runs for the panel (AC-PANEL-33) and the project list (M1.U22).
const PANEL_RESET_WIDTH: &str = "panel.reset_width";
const PROJECT_ADD: &str = "project.add";
/// The palette's New worktree step (M2.U2).
const WORKTREE_CREATE: &str = "worktree.create";
/// The PROJECTS tree's actions (M2.U1, PLAN §Keybindings).
const SIDEBAR_FOCUS: &str = "sidebar.focus";
/// The project filter (M2.U4, `Ctrl+Shift+S`).
const PANEL_SEARCH: &str = "panel.search";
const WORKTREE_NEXT: &str = "worktree.next";
const WORKTREE_PREV: &str = "worktree.prev";
const PROJECT_MOVE_UP: &str = "project.move_up";
const PROJECT_MOVE_DOWN: &str = "project.move_down";
const WORKTREE_MOVE_UP: &str = "worktree.move_up";
const WORKTREE_MOVE_DOWN: &str = "worktree.move_down";
/// The remove actions `Delete` in the tree runs on its row (AC-TREE-16); their confirmations are M2.U3's.
pub const WORKTREE_REMOVE: &str = "worktree.remove";
pub const PROJECT_REMOVE: &str = "project.remove";
/// The last removal from a list (AC-PROJ-42).
const PROJECT_UNDO_REMOVE: &str = "project.undo_remove";
/// Tab and settings actions the root runs once connected.
const TAB_NEW: &str = "tab.new";
const TAB_CLOSE: &str = "tab.close";
const TAB_REOPEN: &str = "tab.reopen";
const TAB_CLOSED: &str = "tab.closed";
const TAB_NEXT: &str = "tab.next";
const TAB_PREV: &str = "tab.prev";
const TAB_RENAME: &str = "tab.rename";
const TAB_MOVE_LEFT: &str = "tab.move_left";
const TAB_MOVE_RIGHT: &str = "tab.move_right";
const CONFIG_OPEN: &str = "config.open";
const CONFIG_RELOAD: &str = "config.reload";
const SETTINGS_OPEN: &str = "settings.open";
const LOGS_OPEN: &str = "logs.open";
const SKILLS_OPEN: &str = "skills.open";
const ERRORS_OPEN: &str = "errors.open";
/// Full screen and back (`F11`, AC-KEY-19).
const FULL_SCREEN: &str = "window.full_screen";
const AGENTS_INSTALL_ALL: &str = "agents.install_all";
const CORE_STOP: &str = "core.stop";
/// The grid an attach asks for before the terminal area was laid out.
const DEFAULT_GRID: (u16, u16) = (80, 24);
/// The banner row above the terminal (`metrics.strip.height`).
const BANNER_HEIGHT: f32 = 32.0;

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

/// The OS the rail names and draws the native environment as (AC-RAIL-17): this build's host, unless the UI harness
/// set a fixture's (`base-c3`'s native environment is Windows on every host).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeHost(NativeOs);

impl gpui::Global for NativeHost {}

/// The rail's native OS: [`NativeOs::CURRENT`], or the harness's.
fn native_host(cx: &gpui::App) -> NativeOs {
    cx.try_global::<NativeHost>().map_or(NativeOs::CURRENT, |host| host.0)
}

/// Under the UI harness: the rail names and draws the native environment as `os`'s, as the fixture declares it.
#[cfg(feature = "ui-test")]
pub fn set_test_native_os(cx: &mut gpui::App, os: NativeOs) {
    cx.set_global(NativeHost(os));
}

/// What the root asks of the app: requests for the daemon and selection changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootEvent {
    /// The add-project prompt was submitted: send `project.add {path}`.
    AddProject(String),
    /// This worktree became current; its tabs fill the strip.
    SelectWorktree(String),
    /// A row action of the tree (`worktree.remove`, `project.remove` on `Delete`) with the row's id as target.
    RowAction { action: &'static str, target: String },
    /// The tray icon says something new ([`RootView::tray_view`]).
    Tray,
    /// Tray-only, `app.activate` or `focus_requested` arrived: the app shows its window again (M1.U23).
    ShowWindow,
    /// An update is installed or waits for the app to go, or the user chose `Quit, keep them running`: exit, leaving the
    /// cores running.
    Exit,
    /// Without a connection (tests, fixtures): the Edit modal's save, for the app to send (M2.U5).
    Request {
        method: &'static str,
        params: serde_json::Value,
    },
}

/// The attached tabs' mirrors: a [`TerminalView`] per attachment, fed by its [`StreamPort`].
mod mirrors;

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
            wire.request(id, zookeepr_proto::terminal::TERMINAL_UPDATE, params);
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
    /// The terminal area (logical width, height, scale) as last laid out, tab or not: the size a new terminal
    /// starts at and an attach asks for ([`Session::area_grid`]).
    area: Rc<Cell<Option<(f32, f32, f32)>>>,
    mirrors: Mirrors,
    tabs: Entity<Tabs>,
    rail: Entity<Rail>,
    tab_wire: Rc<RefCell<Option<Wire>>>,
    /// The id of the strip's next request.
    tab_request: Rc<Cell<u64>>,
    /// What the strip shows.
    strip: StripInput,
    /// The visible tab.
    active: Option<String>,
    /// The armed reconnects, by environment.
    retry: BTreeMap<usize, Task<()>>,
    /// The banner's "Core not running" fallback.
    fallback: Option<Task<()>>,
    /// `app.activate` and `focus_requested` handled.
    activations: u64,
    /// `Quit zookeepr` was chosen and nothing is stopped yet.
    asking: Option<quit_stop::Asking>,
    /// The environment whose core is to start again from this desktop (`vm/network_login.rs`), and whether it told what runs.
    restarting: Option<(String, bool)>,
    /// The stop of `Quit zookeepr` runs: no reconnects; the app exits once every core answered.
    quit: Option<QuitStop>,
    /// Tabs whose `terminal.new` is in flight: shown, focused and holding typed keys until their terminal exists.
    pending: PendingTabs,
    /// Which tabs printed something nobody looked at.
    unseen: crate::vm::unseen::Unseen,
    /// The environments' `envs/*.json` (M2.D2); `None` where nothing is persisted.
    snapshots: Option<crate::vm::env_snapshot::Snapshots>,
    /// The armed debounced snapshot write.
    snapshot_task: Option<Task<()>>,
    /// The worktree the strip was last built for (AC-RAIL-19: the first one shows its remembered tab).
    strip_worktree: Option<String>,
    _pump: Task<()>,
}

impl Session {
    fn env(&self) -> &EnvConn {
        &self.envs[self.selected]
    }

    /// The banner over the terminal at `now`.
    fn banner(&self, now: u64) -> Option<Banner> {
        self.env().banner_over(self.active.as_deref(), now)
    }

    /// The visible tab, while another app shows it.
    fn taken(&self) -> Option<&str> {
        self.active.as_deref().filter(|id| self.env().is_taken(id))
    }

    /// The grid a terminal view fits into the terminal area at `font` and terminal zoom `zoom`: what a new terminal
    /// starts at; `None` before the area was laid out.
    fn area_grid(&self, font: TerminalFont, zoom: ZoomStep) -> Option<(u16, u16)> {
        let (width, height, scale) = self.area.get()?;
        let metrics = crate::vm::metrics::CellMetrics::terminal(font, zoom, scale)?;
        Some(crate::vm::terminal_input::grid_size(
            (width, height),
            (crate::ui::grid_paint::PADDING_X, crate::ui::grid_paint::PADDING_Y),
            (metrics.advance as f32 / scale, metrics.height as f32 / scale),
        ))
    }

    /// The grid an attach asks for: the one its view will fit, so attaching never resizes the program and back
    /// (a relaunched app attaching at a default size made the shell redraw over its own output).
    fn attach_grid(&self, font: TerminalFont, zoom: ZoomStep) -> (u16, u16) {
        self.area_grid(font, zoom).unwrap_or(DEFAULT_GRID)
    }

    /// The rail's state of environment `id`, while the rail lists it.
    fn rail_state(&self, id: &str, cx: &gpui::App) -> Option<EnvState> {
        self.rail
            .read(cx)
            .model()
            .envs
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.state)
    }
}

/// What discovery reported for environment `id` (M1.W1): the native environment is always up, and so is a distro
/// discovery did not list (no [`AppConfig`]: fixtures and tests that bring their own environments).
fn discovered(id: &str, cx: &gpui::App) -> EnvState {
    cx.try_global::<AppConfig>()
        .and_then(|c| c.distros().iter().find(|d| wsl_env_id(&d.name) == id))
        .map_or(EnvState::Connected, |d| d.state)
}

/// Registers the text inputs' key bindings (Backspace, word jumps, clipboard) once per app, with the first root.
fn bind_text_keys(cx: &mut gpui::App) {
    let bound = cx
        .key_bindings()
        .borrow()
        .bindings_for_action(&text_input::Backspace)
        .next()
        .is_some();
    if bound {
        return;
    }
    if let Err(e) = text_input::bind_keys(cx) {
        tracing::error!("text input key bindings: {e:?}");
    }
}

/// The app's root view.
pub struct RootView {
    ui: UiState,
    /// The panel's edge drag (M1.U25); its width shows until release.
    resize: panel_vm::Resize,
    projects: Entity<ProjectsView>,
    /// The state last loaded or given to `store` to write; it gets `ui` only when that differs.
    saved: UiState,
    store: Option<Saver<UiState>>,
    /// The wall clock ages and saves read (`ui::clock`): the test clock under the harness.
    clock: crate::ui::clock::WallClock,
    save_task: Option<Task<()>>,
    /// The first snapshot arrived: draw the layout instead of the all-bg first frame.
    snapshot: bool,
    keymap: Keymap,
    focus: FocusHandle,
    /// The open palette.
    palette: Option<Entity<PaletteView>>,
    /// The open destructive confirmation (close a busy tab, quit).
    dialog: Option<Entity<ConfirmView>>,
    /// The open Agents page (M3.U12).
    skills: Option<Entity<SkillsView>>,
    /// The kept errors and their open list.
    errors: errors::Errors,
    /// The dialog that adds or changes a server, and what it began.
    servers: servers::Servers,
    /// What terminals asked of the app and wait for.
    app_asks: app_asks::AppAsks,
    /// The sidebar "Files and changes" and its tab.
    files: files::FilesUi,
    /// The button of the note about waiting messages (`held_note`), and since when it is that one.
    held: Cell<Option<(String, u64)>>,
    /// The open settings page, in the terminal's place.
    settings: Option<settings::OpenSettings>,
    /// The category the settings page last showed.
    settings_category: Option<&'static str>,
    /// The "Set up all" that waits for its environments.
    setup_run: Option<crate::vm::setup::Run>,
    /// What `ssh` asks for a connection the user started.
    asking: ask::Asking,
    /// Since when `Update agents before they resume?` is due, and whether a timer asks it.
    update_first: Option<(u64, bool)>,
    /// The `Environment: <name>` rows of the open command palette.
    chooser: Option<Chooser>,
    /// The environment whose menu is the open palette.
    menu_env: Option<String>,
    /// The project of the tree row whose menu is the open palette.
    menu_project: Option<String>,
    /// The tab whose menu is the open palette, with its environment.
    menu_tab: Option<(String, String)>,
    /// Where the rows of the open search go.
    search: Option<Search>,
    /// The open palette confirmation to start a stopped distro.
    start_prompt: Option<StartPrompt>,
    /// The panel notice's action (`Start Arch`).
    notice_focus: FocusHandle,
    /// The question which distros run, while it is open.
    finding_distros: Option<gpui::Task<()>>,
    /// The panel toggle of the panel head (`panel.head.hide`) or, while disconnected, of the strip.
    tool_focus: FocusHandle,
    /// The panel head's `⋯`.
    menu_focus: FocusHandle,
    /// The panel's search row.
    search_focus: FocusHandle,
    /// The chrome focus stop the open palette or dialog was opened from (the tree, a rail button, …): closing it
    /// returns focus there, the tree with its cursor, instead of the terminal (AC-KEY-07, AC-PAL-11).
    invoker: Option<FocusHandle>,
    /// The [`AppConfig::generation`] the keymap and the rail were built from; `None` without the global.
    config_generation: Option<u64>,
    /// The banner about problems in `config.toml`.
    config_notice: crate::vm::config::Notice,
    _config: Option<Subscription>,
    /// Follows the keyboard layout (PLAN §Keybindings, layout rule).
    _key_layout: Subscription,
    /// `config [terminal]`'s font (size and line height), followed on reload (M1.U8).
    font: TerminalFont,
    /// What the cores were told the size of a cell for: the font, the terminal zoom and the window's scale.
    measured: (TerminalFont, ZoomStep, f32),
    session: Option<Session>,
    /// A registry reading that arrived before the session started.
    registrations: Option<Vec<crate::vm::distro_list::Registered>>,
    /// The window the root is shown in; `None` while tray-only (M1.U23).
    window: Option<AnyWindowHandle>,
    /// The subscriptions bound to that window, dropped with it.
    window_subs: Vec<Subscription>,
    /// The open Edit modal (M2.U5).
    editing: editing::Editing,
    /// The create/remove notice above the terminal (M2.U3, `term.notice`).
    notice: Option<crate::vm::notice::Notice>,
    /// What was taken off a list last, for `Undo last removal`.
    removed: Option<crate::vm::notice::OffList>,
    /// The user typed in a terminal since he had something cloned: a step does not open under his hands.
    typed_since: bool,
    /// What comes to the front, and whether by him.
    front: front::Front,
    /// What agents did to the servers, the oldest first, until the user dismisses each: shown when `notice` is empty.
    agent_notices: Vec<crate::vm::notice::Notice>,
    /// The notice that goes by itself, and the timer that ends it, while it shows.
    passing: Option<(crate::vm::notice::Notice, Task<()>)>,
    /// The window fills the screen, as of its last change.
    full_screen: bool,
    /// The panel's collapse or expand slide while it runs (`motion.panel_slide_ms`).
    panel_slide: Option<PanelSlide>,
    /// Closed overlays while they slide out (`motion.close_slide_ms`).
    leaving: Vec<crate::ui::motion::Leaving>,
    /// The widest the panel may be drawn in the window as it is now; `None` while the window is too narrow for it,
    /// when it is collapsed on its own (AC-TABS-27). Set before each frame.
    panel_room: Option<u32>,
    /// The timers that show held status changes (AC-STAT-13).
    releases: status::Releases,
    /// The Attention strip and the Agents list, and the jump on its way (M3.U1, M3.U2, M3.U11, M3.U13).
    lists: agents::Lists,
    /// The open usage popover (M4.U6).
    usage: Option<usage::OpenUsage>,
    /// The update notice; `None` in an instance that does not look for updates.
    updates: Option<updates::UpdateNotice>,
    /// The terminal zoom pill while it shows.
    pill: Option<zoom::Pill>,
    /// The image paste in flight.
    image_paste: paste::ImagePaste,
    /// The files on their way to servers.
    sends: send::Sends,
    /// What the last frame showed of the lists, but for what the views draw.
    drawn: batch::Drawn,
    /// Whether something covered what opens on its own when last looked ([`RootView::follow_cover`]).
    was_covered: bool,
    /// The bound window's title as last set.
    os_title: Option<String>,
    /// The number on the taskbar's button now.
    taskbar_count: u32,
    /// What the tray icon says.
    tray: crate::vm::tray::menu::Menu,
}

impl RootView {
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

    /// Where the selected environment's core stands against this app's build (M5.D1).
    pub fn upgrade(&self) -> Option<crate::vm::upgrade::Upgrade> {
        self.session.as_ref().map(|s| s.env().upgrade())
    }

    /// Whether the selected environment's connection is subscribed and its first lists arrived ([`EnvConn::listed`]).
    pub fn listed(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.env().listed())
    }

    /// Whether the selected environment's tab close still waits for the foreground read that decides it.
    pub fn close_checking(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.env().close_checking())
    }

    /// The banner shown now, if any.
    pub fn banner(&self, cx: &Context<Self>) -> Option<Banner> {
        let s = self.session.as_ref()?;
        s.banner(self.now_ms(cx))
    }

    /// The visible tab.
    pub fn active_tab(&self) -> Option<&str> {
        self.session.as_ref().and_then(|s| s.active.as_deref())
    }

    /// The selected worktree, where a new tab opens (a terminal belongs to a project).
    pub fn selected_worktree(&self, cx: &gpui::App) -> Option<String> {
        self.projects
            .read(cx)
            .tree()
            .selected()
            .map(|w| w.id.as_str().to_owned())
    }

    /// The terminals of the strip, in order.
    pub fn tab_ids(&self, cx: &gpui::App) -> Vec<String> {
        let tabs = self.strip_tabs(cx).into_iter();
        tabs.filter(|tab| tab.page.is_none()).map(|tab| tab.id).collect()
    }

    /// The tab strip's tabs (id, drawn title, glyph), in strip order, with the one of a file.
    pub fn strip_tabs(&self, cx: &gpui::App) -> Vec<crate::vm::tabs::Tab> {
        self.session
            .as_ref()
            .map_or_else(Vec::new, |s| s.tabs.read(cx).model().tabs().to_vec())
    }

    /// The open palette (commands, a confirmation).
    pub fn palette(&self) -> Option<&Entity<PaletteView>> {
        self.palette.as_ref()
    }

    /// The selected environment's tabs as the daemon lists them, in order.
    pub fn terminals(&self) -> &[TerminalInfo] {
        self.session.as_ref().map_or(&[], |s| &s.env().terminals)
    }

    /// The selected environment's id (the panel and the tab strip show it), once connected.
    pub fn selected_env(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.env().spec.id.as_str())
    }

    /// The rail's environments (visible ones, in rail order).
    pub fn rail_envs(&self, cx: &gpui::App) -> Vec<crate::vm::rail::EnvButton> {
        self.session
            .as_ref()
            .map_or_else(Vec::new, |s| s.rail.read(cx).model().envs.clone())
    }

    /// The terminal view of tab `id`, while it is attached.
    pub fn terminal_view(&self, id: &str) -> Option<Entity<crate::ui::terminal_view::TerminalView>> {
        self.session.as_ref().and_then(|s| s.mirrors.view(id))
    }

    /// The window title for the selected environment's phase (what [`Window::set_window_title`] last got).
    pub fn title(&self, cx: &gpui::App) -> Option<String> {
        self.session
            .as_ref()
            .map(|s| dev_mark(cx).window_title(s.env().title(self.title_count())))
    }

    /// `(env id, pid)` of every environment's running bridge (`core connect` / `wsl.exe`).
    pub fn bridge_pids(&self) -> Vec<(String, u32)> {
        self.session.as_ref().map_or_else(Vec::new, |s| {
            s.envs
                .iter()
                .filter_map(|e| e.bridge_pid().map(|pid| (e.spec.id.clone(), pid)))
                .collect()
        })
    }

    /// The first snapshot arrived: from now on the layout is drawn.
    pub fn show_layout(&mut self, cx: &mut Context<Self>) {
        self.snapshot = true;
        cx.notify();
    }

    pub fn ui_state(&self) -> &UiState {
        &self.ui
    }

    /// The PROJECTS tree, for the app to feed ([`RootView::set_tree`]) and for tests to read.
    pub fn projects(&self) -> &Entity<ProjectsView> {
        &self.projects
    }
}

impl EventEmitter<RootEvent> for RootView {}

/// A pixel metric as a whole number of px.
fn to_u16(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// A bar above the terminal (`metrics.strip.height`): the connection banner, the exited bar. Its children paint no
/// fill, so its bottom hairline can come first.
fn bar(window: &Window) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .h(px(BANNER_HEIGHT))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(TERM_PADDING_X))
        .hairlines(theme::Sides::BOTTOM, theme::LINE, window)
}

/// One text action of a [`bar`], with element and `ui_id` `id`, run by `on_click`.
fn bar_action(
    id: String,
    label: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    ui_id(
        div()
            .id(SharedString::from(id.clone()))
            .flex_none()
            .text_color(theme::FG)
            .hover(|s| s.text_color(theme::FG_STRONG))
            .child(label)
            .on_click(on_click),
        id,
    )
    .into_any_element()
}
