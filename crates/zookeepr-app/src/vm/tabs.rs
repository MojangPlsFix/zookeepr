//! Tab strip state: sizing, title sanitization, scroll-into-view, reorder, rename (M1.U13), and the caption map of
//! the custom titlebar (M1.U5).
//!
//! The strip follows `docs/mockups/layout-c3.html` (`.strip`, `.tab`, `.add`, `.drag`, `.ctl`) and R7: boxed tabs
//! sized by their content within [`TAB_MIN_WIDTH`, `TAB_MAX_WIDTH`], a `+` after the last tab, a drag gap, and the
//! caption buttons at the right end when the app draws its own chrome. Every length is a `ui-spec` value (the unit
//! tests compare them with the spec file). `ui/tabs.rs` measures text and paints [`StripLayout`]; what a tab reads,
//! how wide it is, where the strip scrolls, what a point of the strip is to the OS (AC-TABS-09) and which request a
//! drag, a move or a rename sends are decided here. Order and title changes leave through [`TabRequests`] as
//! `terminal.update {id, order}` and `terminal.update {id, title}`; the daemon owns the order (PLAN §Tab strip).

use crate::icons::Icon;
use crate::vm::command_sign::CommandSign;
use crate::vm::rail::{Tone, Tooltip};
use crate::vm::trail::Way;

// Metrics (`ui-spec [metrics.strip]`, `[metrics]`, `[limits]`; logical px at scale 1).

/// Strip height; the bottom hairline is its last row (y = 31).
pub const HEIGHT: f32 = 32.0;
pub const TAB_PADDING_X: f32 = 12.0;
pub const TAB_GAP: f32 = 8.0;
pub const TAB_MIN_WIDTH: f32 = 88.0;
pub const TAB_MAX_WIDTH: f32 = 200.0;
/// The `+` square.
pub const ADD_BUTTON: f32 = 32.0;
pub const CAPTION_BUTTON_WIDTH: f32 = 46.0;
/// The two arrows at the start, each as large as the `+`.
pub const NAV_WIDTH: f32 = 2.0 * ADD_BUTTON;
pub const CAPTION_BUTTON_HEIGHT: f32 = 32.0;
/// The show-panel tool of the collapsed-panel worktree label (`tabs.worktree`, AC-TABS-17).
pub const COLLAPSED_TOGGLE_WIDTH: f32 = 32.0;
pub const COLLAPSED_LABEL_PADDING_LEFT: f32 = 4.0;
pub const COLLAPSED_LABEL_PADDING_RIGHT: f32 = 12.0;
pub const COLLAPSED_LABEL_GAP: f32 = 4.0;
/// Harness icon box (`metrics.icon_box`).
pub const HARNESS_ICON: f32 = 14.0;
/// Status glyph box (R10).
pub const STATUS_GLYPH: f32 = 14.0;
/// `metrics.strip.fresh_dot`: new output, in the middle of a tab's right padding.
pub const FRESH_DOT: f32 = 5.0;
/// Close `×`, `+` and caption glyphs (`metrics.icon_small`).
pub const ICON_SMALL: f32 = 12.0;
pub const HAIRLINE: f32 = 1.0;
/// `type.roles.tab_active` / `tab_inactive` size.
pub const TITLE_SIZE: f32 = 13.0;
/// `limits.tab_title_max_chars` (grapheme clusters).
pub const TITLE_MAX_CHARS: usize = 40;
/// `limits.tab_tooltip_title_max_chars`: the tab tooltip's title, the longer cut of the same cleaned text.
pub const TOOLTIP_TITLE_MAX_CHARS: usize = 200;
/// `metrics.strip.tooltip_max_width`: the tab tooltip wraps at this width.
pub const TOOLTIP_MAX_WIDTH: f32 = 360.0;
/// The drag gap kept free when tabs overflow, so a custom-chrome window can always be moved: one caption button.
pub const MIN_DRAG_GAP: f32 = CAPTION_BUTTON_WIDTH;
/// `metrics.strip.narrow_drag_gap`: what is left of it where the tab in front would be less than [`FRONT_MIN_WIDTH`].
pub const NARROW_DRAG_GAP: f32 = 24.0;
/// `metrics.strip.front_min_width`: a tab with its sign, the beginning of its name and its cross.
pub const FRONT_MIN_WIDTH: f32 = 115.0;

// Copy (`ui-spec [copy]`).

pub const TOOLTIP_CLOSE_TAB: &str = "Close tab  Ctrl+Shift+W";
pub const TOOLTIP_NEW_TAB: &str = "New tab  Ctrl+Shift+T";
pub const TOOLTIP_SHOW_PANEL: &str = "Show panel  Ctrl+Shift+B";
pub const TOOLTIP_FILES: &str = "Files and changes  Ctrl+Shift+G";
/// `panel.head.hide` (AC-PANEL-02); the panel head shares the strip's toggle glyph.
pub const TOOLTIP_HIDE_PANEL: &str = "Hide panel  Ctrl+Shift+B";
/// The caption buttons' accessible names, minimize to close. They have no tooltip: over maximize Windows opens its snap
/// layouts there.
pub const CAPTION_NAMES: [&str; 3] = ["Minimize", "Maximize", "Close"];
/// `copy.palette_rename_tab_path`: the palette step of `tab.rename` (AC-TABS-23).
pub const RENAME_TAB_PATH: &str = "Rename tab ›";

/// The agent state a tab's status glyph shows (D27, R10). A tab without an agent has none (AC-TABS-12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStatus {
    Working,
    Blocked,
    Done,
    Idle,
    Error,
    Resuming,
}

/// Who draws the window frame (PLAN §Tab strip).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chrome {
    /// Windows: the strip is the caption; the OS answers its hit-test (drag, Snap Layouts, double-click).
    Windows,
    /// Linux, the compositor left decorations to the client (CSD): the app draws buttons, moves and resizes.
    LinuxClient,
    /// Linux with server-side decorations: the compositor's titlebar; the strip draws no caption buttons.
    LinuxServer,
    /// Full screen, on any system: there is nothing to move, and no caption button (AC-KEY-19).
    FullScreen,
}

impl Chrome {
    /// Whether the strip carries `tabs.ctl:min|max|close` and a drag gap (AC-TABS-07, AC-TABS-08).
    pub const fn caption_buttons(self) -> bool {
        matches!(self, Chrome::Windows | Chrome::LinuxClient)
    }

    /// Whether the app itself moves, maximizes and minimizes the window from the caption (Linux CSD). On
    /// Windows the OS does, from the control areas (`Hit`).
    pub const fn client_caption(self) -> bool {
        matches!(self, Chrome::LinuxClient)
    }
}

/// One terminal of the current worktree, as the daemon reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabInput {
    pub id: String,
    pub harness: Harness,
    /// The harness or shell name shown when there is no other title (`zsh`, `Claude Code`).
    pub name: String,
    /// The last OSC 0/2 title the program set, unsanitized.
    pub osc_title: Option<String>,
    /// `title_user` from `terminal.update {id, title}`.
    pub user_title: Option<String>,
    pub status: Option<TabStatus>,
    /// The agent's status message (`msg`), unsanitized; the glyph tooltip's second line (AC-STAT-16).
    pub msg: Option<String>,
    /// How the shell's command goes, where no agent has a state.
    pub command: Option<CommandSign>,
    /// Something was printed since the user looked.
    pub fresh: bool,
    /// The user pinned it: it stands before the others and does not scroll away.
    pub pinned: bool,
}

/// One new-tab chooser entry; `on_path = false` draws it `faint` (AC-TABS-21).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChooserEntry {
    pub harness: Harness,
    pub on_path: bool,
}

/// M1's chooser: a shell only (D29; harness entries arrive with M3.U7).
pub const M1_CHOOSER: [ChooserEntry; 1] = [ChooserEntry {
    harness: Harness::Shell,
    on_path: true,
}];

/// The new-tab chooser's entries (AC-TABS-21): the shell and each harness the core reports on PATH
/// (`welcome.harnesses`, `core.status`), in chooser order, those the app has no presentation of last. A program that
/// is not on PATH has no entry.
pub fn chooser_entries(harnesses: &[String]) -> Vec<ChooserEntry> {
    let built_in = Harness::ALL.into_iter().filter(|h| available(*h, harnesses));
    // A key no core described (none sends one) has no entry.
    let others = harnesses
        .iter()
        .filter_map(|key| Harness::from_id(key))
        .filter(|h| matches!(h, Harness::Other(_)));
    built_in
        .chain(others)
        .map(|harness| ChooserEntry { harness, on_path: true })
        .collect()
}

/// Whether `harness` can start a tab: the shell always, an agent when the core reports it.
pub fn available(harness: Harness, harnesses: &[String]) -> bool {
    harness == Harness::Shell || harnesses.iter().any(|h| h == harness.id())
}

/// What the strip shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripInput {
    /// The current worktree's tabs in the daemon's order, the pinned ones first.
    pub tabs: Vec<TabInput>,
    /// The terminal in front, also behind a page.
    pub active: Option<String>,
    pub chrome: Chrome,
    /// The worktree name shown before the tabs while the panel is collapsed (`tabs.worktree`, AC-TABS-17).
    pub worktree_label: Option<String>,
    /// The label carries the show-panel tool (`tabs.show_panel`); not while the window is too narrow for the panel
    /// (it collapsed on its own, AC-TABS-27).
    pub panel_toggle: bool,
    pub chooser: Vec<ChooserEntry>,
    /// The kind the chooser preselects (`last_harness` in `ui.json`).
    pub last_used: Option<Harness>,
    /// `tabs.add` is drawn: there is a current worktree for a new tab. Without a project there is none, and the
    /// strip holds only the caption buttons (AC-STATE-01; no terminals outside projects).
    pub add: bool,
    /// `project › worktree (branch)` of the tabs ([`place_line`]), the tab tooltip's second line; `None` while unknown.
    pub place: Option<String>,
}

impl StripInput {
    /// An empty strip with M1's chooser.
    pub fn new(chrome: Chrome) -> StripInput {
        StripInput {
            tabs: Vec::new(),
            active: None,
            chrome,
            worktree_label: None,
            panel_toggle: true,
            chooser: M1_CHOOSER.to_vec(),
            last_used: None,
            add: true,
            place: None,
        }
    }
}

/// `terminal.update` requests the strip sends; the daemon keeps order and title (PLAN §Wire methods).
pub trait TabRequests {
    /// `terminal.update {id, order}`: `order` is the tab's new index in its worktree's tab order.
    fn update_order(&mut self, id: &str, order: usize);
    /// `terminal.update {id, title}`: the user's name for the tab.
    fn update_title(&mut self, id: &str, title: &str);
}

/// What the strip asks its host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabsEvent {
    /// One of the arrows.
    Go(Way),
    /// A click on the tab.
    Activate(String),
    /// `×` or middle-click; the host applies the close rules (D12, M1.U14).
    Close(String),
    /// Right-click or the menu key: what can be done with the tab.
    Menu(String),
    /// The pin of a pinned tab.
    Unpin(String),
    /// Its tooltip comes: the last lines of its terminal are wanted.
    Peek(String),
    /// `+` or `tab.new` with a single chooser entry: create this kind at once.
    NewTab(Harness),
    /// `+` or `tab.new` with several entries: open the chooser in the palette.
    Choose(Chooser),
    /// The collapsed-panel show-panel tool (`sidebar.toggle`).
    ShowPanel,
    /// The tab of a file or the changes is chosen, or closed.
    Page,
    ClosePage,
    /// The button of the sidebar "Files and changes" (`files.toggle`).
    Files,
    /// The zoom label: the terminal zoom goes back to 100 %.
    ResetZoom,
    /// The caption close button (Linux CSD; on Windows the OS sends the close request).
    CloseWindow,
    /// A drag or `tab.move_left`/`tab.move_right` moved a tab and sent its order; the host's tab list follows the
    /// strip ([`follow_strip`]).
    Moved,
}

/// The tabs of `strip` take the places they had in `list`, in its order. True when one moved.
pub fn follow_strip<T: Clone>(list: &mut [T], id: impl Fn(&T) -> &str, strip: &[String]) -> bool {
    let slots: Vec<usize> = (0..list.len())
        .filter(|&i| strip.iter().any(|s| s == id(&list[i])))
        .collect();
    let wanted: Vec<usize> = strip
        .iter()
        .filter_map(|s| list.iter().position(|t| id(t) == s))
        .collect();
    if slots == wanted {
        return false;
    }
    let moved: Vec<T> = wanted.into_iter().map(|at| list[at].clone()).collect();
    for (slot, item) in slots.into_iter().zip(moved) {
        list[slot] = item;
    }
    true
}

#[path = "tabs/drag.rs"]
mod drag;
#[path = "tabs/edges.rs"]
mod edges;
#[path = "tabs/harness.rs"]
mod harness;
#[path = "tabs/layout.rs"]
mod layout;
#[path = "tabs/page.rs"]
mod page;
#[path = "tabs/peek.rs"]
mod peek;
#[path = "tabs/pending.rs"]
mod pending;
#[path = "tabs/title.rs"]
mod title;
use drag::Drag;
pub use drag::DragEnd;
pub use edges::{Edge, Edges, Lined, MORE_GAP, MORE_PADDING_X, More, more_label, more_text, more_width};
pub(crate) use harness::agents;
pub use harness::{ACTIONS, AGENTS, Harness, KEYS, TITLES, around};
pub use layout::{Files, LayoutInput, StripButton, StripLayout};
pub use page::{PAGE, PageSpots, StripPage};
pub use peek::{ASKED as PEEK_ASKED, Peek};
pub use pending::{PENDING_PREFIX, PendingTab, PendingTabs};
use title::{cut, full_title};
pub use title::{place_line, sanitize_title, short_name};

/// The new-tab chooser: entries and the preselected one (Enter creates it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chooser {
    pub entries: Vec<ChooserEntry>,
    pub selected: usize,
}

impl Chooser {
    /// Preselects `last_used` when it is an entry, else the first; `None` without entries.
    pub fn new(entries: Vec<ChooserEntry>, last_used: Option<Harness>) -> Option<Chooser> {
        if entries.is_empty() {
            return None;
        }
        let selected = last_used
            .and_then(|kind| entries.iter().position(|e| e.harness == kind))
            .unwrap_or(0);
        Some(Chooser { entries, selected })
    }

    pub fn preselected(&self) -> Harness {
        self.entries[self.selected].harness
    }

    /// Opening a chooser of one entry is choosing it (M1's shell-only chooser, AC-TABS-15).
    pub fn open(self) -> TabsEvent {
        if self.entries.len() == 1 {
            TabsEvent::NewTab(self.preselected())
        } else {
            TabsEvent::Choose(self)
        }
    }
}

/// The palette step `tab.rename` opens: its path and the selected query (AC-TABS-23).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenamePrompt {
    pub id: String,
    pub path: &'static str,
    pub query: String,
}

/// `tab.move_left` / `tab.move_right`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
}

/// The tab that takes the place of the closed active tab: the next one to its right that is still listed, else the
/// nearest to its left. `None` when `active` was not in `before` or nothing it neighboured remains.
pub fn neighbour_after_close<'a>(before: &[&str], active: &str, now: &'a [&str]) -> Option<&'a str> {
    let at = before.iter().position(|t| *t == active)?;
    let listed = |id: &&str| now.iter().copied().find(|n| n == id);
    before[at + 1..]
        .iter()
        .find_map(listed)
        .or_else(|| before[..at].iter().rev().find_map(listed))
}

/// A tab's width: padding · icon · gap · title · (gap · status) · (gap · close, on the active tab) · padding ·
/// right hairline, rounded up to whole px and clamped to [`TAB_MIN_WIDTH`, `TAB_MAX_WIDTH`] (AC-TABS-02). A
/// hovered tab shows its close button in its right padding, which is a gap wider for it: neither its width nor its title
/// changes (AC-TABS-05).
pub fn tab_width(title_width: f32, status: bool, active: bool) -> f32 {
    content_width(title_width, status, active).clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
}

fn content_width(title_width: f32, status: bool, close: bool) -> f32 {
    let status = if status { TAB_GAP + STATUS_GLYPH } else { 0.0 };
    (TAB_PADDING_X + HARNESS_ICON + TAB_GAP + title_width + status + end_width(close) + HAIRLINE).ceil()
}

/// What of a tab is behind its title and sign: the place of its close button, or of one that comes with the pointer.
pub fn end_width(close: bool) -> f32 {
    TAB_GAP + TAB_PADDING_X + if close { ICON_SMALL } else { 0.0 }
}

/// The collapsed-panel label's width, whole px: padding · tool · gap · name · padding · right hairline (no tool
/// and gap without `toggle`).
pub fn label_width(text_width: f32, toggle: bool) -> f32 {
    let tool = match toggle {
        true if text_width > 0.0 => COLLAPSED_TOGGLE_WIDTH + COLLAPSED_LABEL_GAP,
        true => COLLAPSED_TOGGLE_WIDTH,
        false => 0.0,
    };
    (COLLAPSED_LABEL_PADDING_LEFT + tool + text_width + COLLAPSED_LABEL_PADDING_RIGHT + HAIRLINE).ceil()
}

/// A horizontal extent, logical px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Span {
    pub x: f32,
    pub w: f32,
}

impl Span {
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn contains(self, x: f32) -> bool {
        x >= self.x && x < self.right()
    }
}

/// The offset that shows `span` whole in a `viewport` wide window now at `offset`, scrolling as little as
/// possible; a span wider than the viewport shows its left edge.
pub fn scroll_into_view(offset: f32, viewport: f32, span: Span) -> f32 {
    // Far enough right to reach the span's right edge, then no further than its left edge.
    offset.max(span.right() - viewport).min(span.x)
}

/// `offset` kept within the content.
pub fn clamp_offset(offset: f32, viewport: f32, content: f32) -> f32 {
    offset.clamp(0.0, (content - viewport).max(0.0))
}

/// Horizontal scroll of the tab viewport (AC-TABS-22). The active tab is brought into view whenever it, its
/// place or the viewport width changes; between those changes the wheel scrolls freely.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scroll {
    offset: f32,
    viewport: f32,
    content: f32,
    /// The active tab, its span and the viewport width last brought into view.
    revealed: Option<(String, Span, f32)>,
}

impl Scroll {
    pub fn offset(&self) -> f32 {
        self.offset
    }

    /// Fits the scroll to this frame and returns the offset. `pads` px at the left and the right end of the viewport may be
    /// covered.
    pub fn fit(&mut self, viewport: f32, content: f32, pads: [f32; 2], active: Option<(&str, Span)>) -> f32 {
        let [left, right] = pads;
        self.viewport = viewport;
        self.content = content;
        match active {
            Some((id, span)) => {
                let seen = matches!(&self.revealed, Some((rid, rspan, rview))
                    if rid == id && *rspan == span && *rview == viewport);
                if !seen {
                    self.offset = scroll_into_view(self.offset + left, viewport - left - right, span) - left;
                    self.revealed = Some((id.to_string(), span, viewport));
                }
            }
            None => self.revealed = None,
        }
        self.offset = clamp_offset(self.offset, viewport, content);
        self.offset
    }

    /// To `offset`, which [`More::offset`] gives.
    pub fn scroll_to(&mut self, offset: f32) {
        self.offset = clamp_offset(offset, self.viewport, self.content);
    }

    /// A wheel or touchpad step of `delta` px (positive shows tabs further right).
    pub fn scroll_by(&mut self, delta: f32) {
        self.offset = clamp_offset(self.offset + delta, self.viewport, self.content);
    }
}

/// What a point of the strip is to the window manager (AC-TABS-09): Windows answers `WM_NCHITTEST` from it
/// (`HTCAPTION`, `HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE`, Snap Layouts on Max); everything else is client area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Client,
    Caption,
    Min,
    Max,
    Close,
}

/// One tab as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub harness: Harness,
    pub title: String,
    /// The title the tooltip shows, cut only at [`TOOLTIP_TITLE_MAX_CHARS`].
    pub full_title: String,
    pub status: Option<TabStatus>,
    pub msg: Option<String>,
    pub command: Option<CommandSign>,
    pub fresh: bool,
    pub pinned: bool,
    /// It shows a file or the changes, by this icon: none of a core's terminals.
    pub page: Option<Icon>,
    pub active: bool,
}

impl Tab {
    /// Whether a sign stands behind its title, of its agent or its shell's command.
    pub fn has_sign(&self) -> bool {
        self.status.is_some() || self.command.is_some()
    }

    /// The `tabs.tab:<id>` element id, `tabs.page` of the page's.
    pub fn element_id(&self) -> String {
        match self.page {
            Some(_) => "tabs.page".to_owned(),
            None => format!("tabs.tab:{}", self.id),
        }
    }

    pub fn icon(&self) -> Icon {
        self.page.unwrap_or_else(|| self.harness.icon())
    }
}

/// The strip's state: tabs in the daemon's order, measured title widths, hover and a drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct TabStrip {
    /// With the page's, where there is one.
    tabs: Vec<Tab>,
    /// The terminal in front.
    front: Option<String>,
    page: Option<StripPage>,
    /// Title widths in `tabs` order, from the last [`TabStrip::set_title_widths`].
    widths: Vec<f32>,
    chrome: Chrome,
    label: Option<String>,
    panel_toggle: bool,
    chooser: Vec<ChooserEntry>,
    last_used: Option<Harness>,
    add: bool,
    place: Option<String>,
    hovered: Option<String>,
    drag: Option<Drag>,
}

impl TabStrip {
    pub fn new(input: StripInput) -> TabStrip {
        let tabs = input
            .tabs
            .into_iter()
            .map(|t| {
                let full_title = full_title(t.user_title.as_deref(), t.osc_title.as_deref(), &t.name);
                let mut title = full_title.clone();
                cut(&mut title, TITLE_MAX_CHARS);
                Tab {
                    title,
                    full_title,
                    id: t.id,
                    harness: t.harness,
                    command: t.command.filter(|_| t.status.is_none()),
                    fresh: t.fresh,
                    pinned: t.pinned,
                    page: None,
                    status: t.status,
                    msg: t.msg,
                    active: false,
                }
            })
            .collect();
        let mut strip = TabStrip {
            tabs,
            front: input.active,
            page: None,
            widths: Vec::new(),
            chrome: input.chrome,
            label: input.worktree_label,
            panel_toggle: input.panel_toggle,
            chooser: input.chooser,
            last_used: input.last_used,
            add: input.add,
            place: input.place,
            hovered: None,
            drag: None,
        };
        strip.compose();
        strip
    }

    /// Takes a new daemon snapshot; the pointer stays over whatever tab it hovers, a drag in progress ends. False for
    /// one that shows what the strip shows already: then nothing changes.
    pub fn set_input(&mut self, input: StripInput) -> bool {
        let mut next = TabStrip {
            widths: self.widths.clone(),
            hovered: self.hovered.clone(),
            drag: self.drag.clone(),
            page: self.page.clone(),
            ..TabStrip::new(input)
        };
        next.compose();
        if next == *self {
            return false;
        }
        *self = TabStrip {
            widths: Vec::new(),
            drag: None,
            ..next
        };
        true
    }

    /// What hovering `tab` says: its whole title, and on the second line where it is.
    pub fn tooltip(&self, tab: &Tab) -> Tooltip {
        let place = self.place.clone();
        let command = tab.command.map(CommandSign::words);
        Tooltip {
            title: tab.full_title.clone(),
            note: match (place, command) {
                (Some(place), Some(command)) => Some(format!("{place} · {command}")),
                (place, command) => place.or(command),
            },
        }
    }

    /// Whether the tooltip of `tab` shows what its terminal says; the one in front does so itself.
    pub fn peeks(&self, tab: &Tab) -> bool {
        !tab.active && tab.page.is_none() && !tab.id.starts_with(PENDING_PREFIX)
    }

    /// Tabs in the daemon's order.
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn chrome(&self) -> Chrome {
        self.chrome
    }

    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// Whether the label carries the show-panel tool.
    pub fn panel_toggle(&self) -> bool {
        self.panel_toggle
    }

    /// Whether `tabs.add` is drawn.
    pub fn add(&self) -> bool {
        self.add
    }

    pub fn active(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.active)
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Records the measured title widths, one per tab in [`TabStrip::tabs`] order.
    pub fn set_title_widths(&mut self, widths: Vec<f32>) {
        self.widths = widths;
    }

    fn width(&self, i: usize) -> f32 {
        let tab = &self.tabs[i];
        tab_width(
            self.widths.get(i).copied().unwrap_or(0.0),
            tab.has_sign(),
            tab.active || tab.pinned,
        )
    }

    /// Tab indices left to right as drawn: the daemon's order, with a dragged tab in its drop slot.
    pub fn display_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.tabs.len()).collect();
        if let Some(drag) = &self.drag {
            let tab = order.remove(drag.from);
            order.insert(drag.to, tab);
        }
        order
    }

    /// `(tab index, span)` left to right in content coordinates.
    pub fn spans(&self) -> Vec<(usize, Span)> {
        let mut x = 0.0;
        self.display_order()
            .into_iter()
            .map(|i| {
                let span = Span { x, w: self.width(i) };
                x = span.right();
                (i, span)
            })
            .collect()
    }

    /// The layout inputs of this frame; `label_width` is [`label_width`] of the measured label, if shown.
    pub fn layout_input(&self, label_width: Option<f32>) -> LayoutInput {
        let spans = self.spans();
        let pinned = spans.iter().filter(|(i, _)| self.tabs[*i].pinned);
        LayoutInput {
            chrome: self.chrome,
            add: self.add,
            nav: NAV_WIDTH,
            label_width,
            zoom_width: None,
            files: Files::default(),
            content: spans.last().map_or(0.0, |(_, s)| s.right()),
            pinned: pinned.map(|(_, span)| span.w).sum(),
            active: spans
                .iter()
                .find(|(i, _)| self.tabs[*i].active)
                .map(|(i, span)| (self.tabs[*i].id.clone(), *span)),
            edges: Edges {
                tabs: spans
                    .iter()
                    .map(|&(tab, span)| Lined {
                        tab,
                        span,
                        status: self.tabs[tab].status,
                        sign: self.tabs[tab].has_sign(),
                    })
                    .collect(),
                ..Edges::default()
            },
        }
    }

    /// [`TabStrip::layout_input`] bringing the keyboard-focused tab `focused` into view instead of the active one.
    pub fn layout_input_revealing(&self, label_width: Option<f32>, focused: &str) -> LayoutInput {
        let mut input = self.layout_input(label_width);
        if let Some((i, span)) = self.spans().into_iter().find(|(i, _)| self.tabs[*i].id == focused) {
            input.active = Some((self.tabs[i].id.clone(), span));
        }
        input
    }

    /// The pointer entered (`hovered`) or left tab `id`. Leaving a tab clears only that tab, so a late leave
    /// of the previous tab does not clear the next one. True when the hovered tab changed.
    pub fn hover(&mut self, id: &str, hovered: bool) -> bool {
        let current = self.hovered.as_deref() == Some(id);
        if hovered == current {
            return false;
        }
        self.hovered = hovered.then(|| id.to_string());
        true
    }

    /// Text and icon ink: `fg_strong` on the active tab, else `muted` (AC-TABS-04); a hovered inactive tab reads
    /// `fg`, its only hover state (no fill, AC-TABS-05; accepted default 2026-12-16).
    pub fn tone(&self, tab: &Tab) -> Tone {
        if tab.active {
            Tone::FgStrong
        } else if self.hovered.as_deref() == Some(tab.id.as_str()) {
            Tone::Fg
        } else {
            Tone::Muted
        }
    }

    /// The dot of new output, unless the user looks at the tab or its close button has taken the room.
    pub fn shows_fresh(&self, tab: &Tab) -> bool {
        tab.fresh && !tab.active && (tab.pinned || !self.shows_close(tab))
    }

    /// Whether the width of `tab` has room for the button at its end ([`tab_width`]).
    pub fn keeps_end(&self, tab: &Tab) -> bool {
        tab.pinned || tab.active
    }

    /// Whether the button at the end of tab `i` stands where the active tab's does: the tab keeps room for it, or is wider than
    /// what is in it.
    pub fn end_fits(&self, i: usize) -> bool {
        let tab = &self.tabs[i];
        let title = self.widths.get(i).copied().unwrap_or(0.0);
        let sign = tab.has_sign();
        self.keeps_end(tab) || content_width(title, sign, true) <= self.width(i)
    }

    /// `×` shows on the active and the hovered tab (AC-TABS-05); a pinned one has its pin there.
    pub fn shows_close(&self, tab: &Tab) -> bool {
        self.keeps_end(tab) || self.hovered.as_deref() == Some(tab.id.as_str())
    }

    /// `tab.rename`'s palette step for tab `id` (AC-TABS-23).
    pub fn rename_prompt(&self, id: &str) -> Option<RenamePrompt> {
        let tab = self.tabs.get(self.index(id)?).filter(|tab| tab.page.is_none())?;
        Some(RenamePrompt {
            id: tab.id.clone(),
            path: RENAME_TAB_PATH,
            query: tab.title.clone(),
        })
    }

    /// Enter in the rename step: a non-empty name becomes the tab's title and is sent once; an empty one
    /// sends nothing. True when sent.
    pub fn rename(&mut self, id: &str, name: &str, requests: &mut dyn TabRequests) -> bool {
        let title = sanitize_title(name);
        let Some(i) = self.index(id).filter(|_| !title.is_empty()) else {
            return false;
        };
        requests.update_title(id, &title);
        self.tabs[i].title = title;
        true
    }

    /// `+` and `tab.new`: create at once or open the chooser, preselecting the last-used kind.
    pub fn new_tab(&self) -> Option<TabsEvent> {
        Chooser::new(self.chooser.clone(), self.last_used).map(Chooser::open)
    }
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
