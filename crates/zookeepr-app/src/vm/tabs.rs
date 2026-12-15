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

use unicode_segmentation::UnicodeSegmentation;

use crate::vm::rail::{Tone, Tooltip};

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
/// Close `×`, `+` and caption glyphs (`metrics.icon_small`).
pub const ICON_SMALL: f32 = 12.0;
pub const HAIRLINE: f32 = 1.0;
/// `type.roles.tab_active` / `tab_inactive` size.
pub const TITLE_SIZE: f32 = 13.0;
/// `limits.tab_title_max_chars` (grapheme clusters).
pub const TITLE_MAX_CHARS: usize = 40;
/// The drag gap kept free when tabs overflow, so a custom-chrome window can always be moved: one caption button.
pub const MIN_DRAG_GAP: f32 = CAPTION_BUTTON_WIDTH;

// Glyphs (`ui-spec [icons]`, Symbols Nerd Font Mono).

pub const CLOSE_GLYPH: char = '\u{ea76}';
pub const ADD_GLYPH: char = '\u{ea60}';
pub const MINIMIZE_GLYPH: char = '\u{eaba}';
pub const MAXIMIZE_GLYPH: char = '\u{eab9}';
pub const WINDOW_CLOSE_GLYPH: char = '\u{eab8}';
pub const PANEL_TOGGLE_GLYPH: char = '\u{ebf3}';

// Copy (`ui-spec [copy]`).

pub const TOOLTIP_CLOSE_TAB: &str = "Close tab  Ctrl+Shift+W";
pub const TOOLTIP_NEW_TAB: &str = "New tab  Ctrl+Shift+T";
pub const TOOLTIP_SHOW_PANEL: &str = "Show panel  Ctrl+Shift+B";
pub const TOOLTIP_MINIMIZE: &str = "Minimize";
pub const TOOLTIP_MAXIMIZE: &str = "Maximize";
pub const TOOLTIP_CLOSE: &str = "Close";
/// `copy.palette_rename_tab_path`: the palette step of `tab.rename` (AC-TABS-23).
pub const RENAME_TAB_PATH: &str = "Rename tab ›";

/// What a tab runs: its icon, its fallback name and its new-tab chooser entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Harness {
    Shell,
    Claude,
    Codex,
    Omp,
    Pi,
}

impl Harness {
    /// Chooser order (PLAN §Tab strip: Shell, Claude Code, Codex, omp, Pi).
    pub const ALL: [Harness; 5] = [
        Harness::Shell,
        Harness::Claude,
        Harness::Codex,
        Harness::Omp,
        Harness::Pi,
    ];

    /// The wire and `ui-spec [icons]` key.
    pub const fn id(self) -> &'static str {
        match self {
            Harness::Shell => "shell",
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Omp => "omp",
            Harness::Pi => "pi",
        }
    }

    pub fn from_id(id: &str) -> Option<Harness> {
        Harness::ALL.into_iter().find(|h| h.id() == id)
    }

    /// `ui-spec [icons]`.
    pub const fn glyph(self) -> char {
        match self {
            Harness::Shell => '\u{ea85}',
            Harness::Claude => '\u{ec82}',
            Harness::Codex => '\u{ec81}',
            Harness::Omp => '\u{f0400}',
            Harness::Pi => '\u{f03ff}',
        }
    }

    /// `ui-spec [copy] harness_names`.
    pub const fn name(self) -> &'static str {
        match self {
            Harness::Shell => "Shell",
            Harness::Claude => "Claude Code",
            Harness::Codex => "Codex",
            Harness::Omp => "omp",
            Harness::Pi => "Pi",
        }
    }
}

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
}

impl Chrome {
    /// Whether the strip carries `tabs.ctl:min|max|close` and a drag gap (AC-TABS-07, AC-TABS-08).
    pub const fn caption_buttons(self) -> bool {
        !matches!(self, Chrome::LinuxServer)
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

/// What the strip shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripInput {
    /// The current worktree's tabs in the daemon's order.
    pub tabs: Vec<TabInput>,
    pub active: Option<String>,
    pub chrome: Chrome,
    /// The worktree name shown before the tabs while the panel is collapsed (`tabs.worktree`, AC-TABS-17).
    pub worktree_label: Option<String>,
    pub chooser: Vec<ChooserEntry>,
    /// The kind the chooser preselects (`last_harness` in `ui.json`).
    pub last_used: Option<Harness>,
}

impl StripInput {
    /// An empty strip with M1's chooser.
    pub fn new(chrome: Chrome) -> StripInput {
        StripInput {
            tabs: Vec::new(),
            active: None,
            chrome,
            worktree_label: None,
            chooser: M1_CHOOSER.to_vec(),
            last_used: None,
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
    /// A click on the tab.
    Activate(String),
    /// `×` or middle-click; the host applies the close rules (D12, M1.U14).
    Close(String),
    /// `+` or `tab.new` with a single chooser entry: create this kind at once.
    NewTab(Harness),
    /// `+` or `tab.new` with several entries: open the chooser in the palette.
    Choose(Chooser),
    /// The collapsed-panel show-panel tool (`sidebar.toggle`).
    ShowPanel,
    /// The caption close button (Linux CSD; on Windows the OS sends the close request).
    CloseWindow,
    /// A drag or `tab.move_left`/`tab.move_right` moved a tab and sent its order; the host's tab list follows the
    /// strip ([`follow_strip`]), since the daemon sends no event for an order change.
    Moved,
}

/// The host's tab list after the strip moved its tabs: the tabs the strip shows (ids in `strip`, in its order)
/// take the list positions they held, in the strip's order; every other tab keeps its place.
pub fn follow_strip<T: Clone>(list: &mut [T], id: impl Fn(&T) -> &str, strip: &[String]) {
    let slots: Vec<usize> = (0..list.len())
        .filter(|&i| strip.iter().any(|s| s == id(&list[i])))
        .collect();
    let moved: Vec<T> = strip
        .iter()
        .filter_map(|s| list.iter().find(|t| id(t) == s).cloned())
        .collect();
    for (slot, item) in slots.into_iter().zip(moved) {
        list[slot] = item;
    }
}

/// Prefix of a pending tab's id; daemon terminal ids (`t_…`) never start with it.
pub const PENDING_PREFIX: &str = "pending:";

/// One tab whose `terminal.new` is in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTab {
    /// Its tab and mirror id until the terminal exists.
    pub key: String,
    /// The tab that was visible before it opened, shown again when the terminal is not created.
    pub previous: Option<String>,
    env: usize,
    request: u64,
}

/// Tabs opened before their terminal exists (`tab.new`, `+`, Restart): selected and focused at once, so keys
/// typed right after the chord wait in the new tab (and go out after its first paint) instead of reaching the
/// previous tab's program. Each is bound to its `terminal.new` request in environment `env`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingTabs(Vec<PendingTab>);

impl PendingTabs {
    /// A pending tab for `request` in environment `env`, opened while `previous` was visible; returns its key.
    pub fn open(&mut self, env: usize, request: u64, previous: Option<String>) -> String {
        let key = format!("{PENDING_PREFIX}{env}:{request}");
        self.0.push(PendingTab {
            key: key.clone(),
            previous,
            env,
            request,
        });
        key
    }

    /// Whether `id` is a pending tab's key.
    pub fn contains(&self, id: &str) -> bool {
        self.0.iter().any(|p| p.key == id)
    }

    /// The pending tabs of environment `env`, oldest first.
    pub fn of_env(&self, env: usize) -> impl Iterator<Item = &PendingTab> {
        self.0.iter().filter(move |p| p.env == env)
    }

    /// `request` of `env` was answered (created or refused): its pending tab is over.
    pub fn take(&mut self, env: usize, request: u64) -> Option<PendingTab> {
        let at = self.0.iter().position(|p| p.env == env && p.request == request)?;
        Some(self.0.remove(at))
    }

    /// The link of `env` ended: no answer comes for its requests, so its pending tabs are over.
    pub fn take_env(&mut self, env: usize) -> Vec<PendingTab> {
        let (over, keep) = std::mem::take(&mut self.0).into_iter().partition(|p| p.env == env);
        self.0 = keep;
        over
    }

    /// Every pending tab is over (the window that showed them closed).
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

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

/// Spinner glyphs programs animate in their title: Braille dots, Claude Code's asterisks, circle quarters.
fn is_spinner(c: char) -> bool {
    matches!(c,
        '\u{2800}'..='\u{28ff}'
        | '\u{2722}' | '\u{2733}' | '\u{2736}' | '\u{273b}' | '\u{273d}'
        | '\u{25d0}'..='\u{25d3}' | '\u{25f4}'..='\u{25f7}')
}

/// Invisible characters a title could use to hide or reorder text: zero-width space, bidi marks and controls.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// A title as the strip shows it: controls, invisible marks and spinner glyphs removed, whitespace runs
/// collapsed to one space, trimmed, at most [`TITLE_MAX_CHARS`] grapheme clusters (AC-TABS-10).
pub fn sanitize_title(raw: &str) -> String {
    let mut clean = String::with_capacity(raw.len());
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !clean.is_empty();
        } else if !is_spinner(c) && !is_invisible(c) {
            if space {
                clean.push(' ');
                space = false;
            }
            clean.push(c);
        }
    }
    if let Some((cut, _)) = clean.grapheme_indices(true).nth(TITLE_MAX_CHARS) {
        clean.truncate(cut);
        clean.truncate(clean.trim_end().len());
    }
    clean
}

/// Title precedence: the user's name, else the sanitized OSC title, else the harness or shell name.
pub fn display_title(user: Option<&str>, osc: Option<&str>, name: &str) -> String {
    [user, osc]
        .into_iter()
        .flatten()
        .map(sanitize_title)
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| sanitize_title(name))
}

/// A tab's width: padding · icon · gap · title · (gap · status) · (gap · close, on the active tab) · padding ·
/// right hairline, rounded up to whole px and clamped to [`TAB_MIN_WIDTH`, `TAB_MAX_WIDTH`] (AC-TABS-02). A
/// hovered tab shows its close slot inside this width, shortening the title rather than growing (AC-TABS-05).
pub fn tab_width(title_width: f32, status: bool, active: bool) -> f32 {
    let status = if status { TAB_GAP + STATUS_GLYPH } else { 0.0 };
    let close = if active { TAB_GAP + ICON_SMALL } else { 0.0 };
    let content = TAB_PADDING_X + HARNESS_ICON + TAB_GAP + title_width + status + close + TAB_PADDING_X + HAIRLINE;
    content.ceil().clamp(TAB_MIN_WIDTH, TAB_MAX_WIDTH)
}

/// The collapsed-panel label's width, whole px: padding · tool · gap · name · padding · right hairline.
pub fn label_width(text_width: f32) -> f32 {
    (COLLAPSED_LABEL_PADDING_LEFT
        + COLLAPSED_TOGGLE_WIDTH
        + COLLAPSED_LABEL_GAP
        + text_width
        + COLLAPSED_LABEL_PADDING_RIGHT
        + HAIRLINE)
        .ceil()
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

    /// Fits the scroll to this frame and returns the offset.
    pub fn fit(&mut self, viewport: f32, content: f32, active: Option<(&str, Span)>) -> f32 {
        self.viewport = viewport;
        self.content = content;
        match active {
            Some((id, span)) => {
                let seen = matches!(&self.revealed, Some((rid, rspan, rview))
                    if rid == id && *rspan == span && *rview == viewport);
                if !seen {
                    self.offset = scroll_into_view(self.offset, viewport, span);
                    self.revealed = Some((id.to_string(), span, viewport));
                }
            }
            None => self.revealed = None,
        }
        self.offset = clamp_offset(self.offset, viewport, content);
        self.offset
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

/// The strip's regions for one width, strip-relative logical px.
#[derive(Clone, Debug, PartialEq)]
pub struct StripLayout {
    pub label: Option<Span>,
    /// The clipped window onto the tabs; as wide as the tabs until they overflow.
    pub viewport: Span,
    /// The tabs' scroll offset inside the viewport.
    pub offset: f32,
    pub add: Span,
    /// The free gap between `+` and the caption buttons.
    pub drag: Span,
    /// Minimize, maximize, close.
    pub caption: Option<[Span; 3]>,
}

impl StripLayout {
    /// Strip x → tab content x (the coordinates of [`TabStrip::spans`]).
    pub fn content_x(&self, strip_x: f32) -> f32 {
        strip_x - self.viewport.x + self.offset
    }

    /// Hit-test of a strip-relative point.
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        if !(0.0..HEIGHT).contains(&y) {
            return Hit::Client;
        }
        if let Some([min, max, close]) = self.caption {
            for (span, hit) in [(min, Hit::Min), (max, Hit::Max), (close, Hit::Close)] {
                if span.contains(x) {
                    return hit;
                }
            }
        }
        if self.drag.contains(x) {
            Hit::Caption
        } else {
            Hit::Client
        }
    }
}

/// Everything [`StripLayout`] needs besides the width, so a view can lay out once its width is known.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutInput {
    pub chrome: Chrome,
    pub label_width: Option<f32>,
    /// Total width of the tabs.
    pub content: f32,
    /// The active tab and its span in content coordinates.
    pub active: Option<(String, Span)>,
}

impl LayoutInput {
    /// Lays the strip out in `width` and fits `scroll`: label, viewport (shrinks once tabs overflow, keeping
    /// [`MIN_DRAG_GAP`] free with custom chrome), `+` right after it, the drag gap, caption buttons at the end.
    pub fn layout(&self, width: f32, scroll: &mut Scroll) -> StripLayout {
        let caption_width = if self.chrome.caption_buttons() {
            3.0 * CAPTION_BUTTON_WIDTH
        } else {
            0.0
        };
        let min_drag = if self.chrome.caption_buttons() {
            MIN_DRAG_GAP
        } else {
            0.0
        };
        let label = self.label_width.map(|w| Span { x: 0.0, w });
        let start = label.map_or(0.0, Span::right);
        let room = (width - start - ADD_BUTTON - min_drag - caption_width).max(0.0);
        let viewport = Span {
            x: start,
            w: self.content.min(room),
        };
        let add = Span {
            x: viewport.right(),
            w: ADD_BUTTON,
        };
        let caption_x = (width - caption_width).max(add.right());
        let drag = Span {
            x: add.right(),
            w: caption_x - add.right(),
        };
        let caption = self.chrome.caption_buttons().then(|| {
            [0.0, 1.0, 2.0].map(|i| Span {
                x: caption_x + i * CAPTION_BUTTON_WIDTH,
                w: CAPTION_BUTTON_WIDTH,
            })
        });
        let active = self.active.as_ref().map(|(id, span)| (id.as_str(), *span));
        let offset = scroll.fit(viewport.w, self.content, active);
        StripLayout {
            label,
            viewport,
            offset,
            add,
            drag,
            caption,
        }
    }
}

/// One tab as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub harness: Harness,
    pub title: String,
    pub status: Option<TabStatus>,
    pub active: bool,
}

impl Tab {
    /// Text and icon ink: `fg_strong` on the active tab, else `muted` (AC-TABS-04).
    pub fn tone(&self) -> Tone {
        if self.active { Tone::FgStrong } else { Tone::Muted }
    }

    /// The `tabs.tab:<id>` element id.
    pub fn element_id(&self) -> String {
        format!("tabs.tab:{}", self.id)
    }
}

/// A tab being dragged: where it started, where the pointer holds it and the slot it would drop into.
#[derive(Clone, Debug, PartialEq)]
struct Drag {
    from: usize,
    /// Pointer x minus the tab's left edge when the drag began.
    grab: f32,
    to: usize,
}

/// The strip's state: tabs in the daemon's order, measured title widths, hover and a drag in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct TabStrip {
    tabs: Vec<Tab>,
    /// Title widths in `tabs` order, from the last [`TabStrip::set_title_widths`].
    widths: Vec<f32>,
    chrome: Chrome,
    label: Option<String>,
    chooser: Vec<ChooserEntry>,
    last_used: Option<Harness>,
    hovered: Option<String>,
    drag: Option<Drag>,
}

impl TabStrip {
    pub fn new(input: StripInput) -> TabStrip {
        let tabs = input
            .tabs
            .into_iter()
            .map(|t| Tab {
                active: input.active.as_deref() == Some(t.id.as_str()),
                title: display_title(t.user_title.as_deref(), t.osc_title.as_deref(), &t.name),
                id: t.id,
                harness: t.harness,
                status: t.status,
            })
            .collect();
        TabStrip {
            tabs,
            widths: Vec::new(),
            chrome: input.chrome,
            label: input.worktree_label,
            chooser: input.chooser,
            last_used: input.last_used,
            hovered: None,
            drag: None,
        }
    }

    /// Takes a new daemon snapshot; the pointer stays over whatever tab it hovers, a drag in progress ends.
    pub fn set_input(&mut self, input: StripInput) {
        let hovered = self.hovered.take();
        *self = TabStrip::new(input);
        self.hovered = hovered;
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
            tab.status.is_some(),
            tab.active,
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
        LayoutInput {
            chrome: self.chrome,
            label_width,
            content: spans.last().map_or(0.0, |(_, s)| s.right()),
            active: spans
                .iter()
                .find(|(i, _)| self.tabs[*i].active)
                .map(|(i, span)| (self.tabs[*i].id.clone(), *span)),
        }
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

    /// `×` shows on the active and the hovered tab (AC-TABS-05).
    pub fn shows_close(&self, tab: &Tab) -> bool {
        tab.active || self.hovered.as_deref() == Some(tab.id.as_str())
    }

    /// Starts dragging tab `id`, held `grab` px right of its left edge.
    pub fn begin_drag(&mut self, id: &str, grab: f32) {
        if let Some(from) = self.index(id) {
            self.drag = Some(Drag { from, grab, to: from });
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Moves the drop slot to follow the pointer at content x `pointer`: the slot whose left edge is closest
    /// to the dragged tab's left edge among the other tabs. True when the slot changed.
    pub fn drag_to(&mut self, pointer: f32) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        let (from, left) = (drag.from, pointer - drag.grab);
        let mut best = (0, left.abs());
        let mut edge = 0.0;
        for (slot, i) in (0..self.tabs.len()).filter(|i| *i != from).enumerate() {
            edge += self.width(i);
            let distance = (edge - left).abs();
            if distance < best.1 {
                best = (slot + 1, distance);
            }
        }
        match &mut self.drag {
            Some(drag) if drag.to != best.0 => {
                drag.to = best.0;
                true
            }
            _ => false,
        }
    }

    /// Ends a drag: a tab dropped in a new slot moves there and its order is sent (AC-TABS-14). True when it
    /// moved.
    pub fn end_drag(&mut self, requests: &mut dyn TabRequests) -> bool {
        match self.drag.take() {
            Some(Drag { from, to, .. }) if from != to => {
                self.move_tab(from, to, requests);
                true
            }
            _ => false,
        }
    }

    fn move_tab(&mut self, from: usize, to: usize, requests: &mut dyn TabRequests) {
        let tab = self.tabs.remove(from);
        requests.update_order(&tab.id, to);
        self.tabs.insert(to, tab);
        if self.widths.len() == self.tabs.len() {
            let width = self.widths.remove(from);
            self.widths.insert(to, width);
        }
    }

    /// `tab.move_left` / `tab.move_right`: moves the active tab one place; nothing at either end (AC-TABS-24).
    pub fn move_active(&mut self, direction: Move, requests: &mut dyn TabRequests) -> bool {
        let Some(from) = self.tabs.iter().position(|t| t.active) else {
            return false;
        };
        let to = match direction {
            Move::Left => from.checked_sub(1),
            Move::Right => Some(from + 1).filter(|to| *to < self.tabs.len()),
        };
        match to {
            Some(to) => {
                self.move_tab(from, to, requests);
                true
            }
            None => false,
        }
    }

    /// `tab.rename`'s palette step for tab `id` (AC-TABS-23).
    pub fn rename_prompt(&self, id: &str) -> Option<RenamePrompt> {
        let tab = self.tabs.get(self.index(id)?)?;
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

    /// The caption buttons' tooltips, minimize to close.
    pub fn caption_tooltips() -> [Tooltip; 3] {
        [TOOLTIP_MINIMIZE, TOOLTIP_MAXIMIZE, TOOLTIP_CLOSE].map(|title| Tooltip {
            title: title.to_string(),
            note: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> toml::Table {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
        toml::from_str(&text).expect("parse ui-spec.toml")
    }

    fn table<'a>(t: &'a toml::Table, path: &str) -> &'a toml::Table {
        path.split('.')
            .try_fold(t, |t, key| t.get(key)?.as_table())
            .unwrap_or_else(|| panic!("ui-spec has no [{path}]"))
    }

    fn num(t: &toml::Table, key: &str) -> f32 {
        match &t[key] {
            toml::Value::Float(f) => *f as f32,
            toml::Value::Integer(i) => *i as f32,
            other => panic!("{key}: {other:?}"),
        }
    }

    fn glyph(icons: &toml::Table, key: &str) -> char {
        let cp = u32::from_str_radix(icons[key].as_str().expect("codepoint"), 16).expect("hex codepoint");
        char::from_u32(cp).expect("scalar value")
    }

    #[derive(Debug, Default, PartialEq)]
    struct Sent(Vec<(String, String)>);

    impl TabRequests for Sent {
        fn update_order(&mut self, id: &str, order: usize) {
            self.0.push((id.into(), format!("order={order}")));
        }
        fn update_title(&mut self, id: &str, title: &str) {
            self.0.push((id.into(), format!("title={title}")));
        }
    }

    fn tab(id: &str, harness: Harness, name: &str) -> TabInput {
        TabInput {
            id: id.into(),
            harness,
            name: name.into(),
            osc_title: None,
            user_title: None,
            status: None,
        }
    }

    /// c3-main: Update UI plan (claude, blocked, active), zsh, nvim.
    fn c3() -> StripInput {
        let mut update = tab("t_update_ui_plan", Harness::Claude, "Claude Code");
        update.osc_title = Some("Update UI plan".into());
        update.status = Some(TabStatus::Blocked);
        StripInput {
            tabs: vec![
                update,
                tab("t_zsh", Harness::Shell, "zsh"),
                tab("t_nvim", Harness::Shell, "nvim"),
            ],
            active: Some("t_update_ui_plan".into()),
            ..StripInput::new(Chrome::Windows)
        }
    }

    /// c3-main with every title measured `w` px wide.
    fn strip(input: StripInput, w: f32) -> TabStrip {
        let mut strip = TabStrip::new(input);
        strip.set_title_widths(vec![w; strip.tabs().len()]);
        strip
    }

    fn ids(strip: &TabStrip) -> Vec<&str> {
        strip.tabs().iter().map(|t| t.id.as_str()).collect()
    }

    fn drawn(strip: &TabStrip) -> Vec<&str> {
        strip
            .display_order()
            .into_iter()
            .map(|i| strip.tabs()[i].id.as_str())
            .collect()
    }

    #[test]
    fn metrics_icons_and_copy_equal_ui_spec() {
        let spec = spec();
        let s = table(&spec, "metrics.strip");
        for (key, ours) in [
            ("height", HEIGHT),
            ("tab_padding_x", TAB_PADDING_X),
            ("tab_gap", TAB_GAP),
            ("tab_min_width", TAB_MIN_WIDTH),
            ("tab_max_width", TAB_MAX_WIDTH),
            ("add_button", ADD_BUTTON),
            ("caption_button_width", CAPTION_BUTTON_WIDTH),
            ("caption_button_height", CAPTION_BUTTON_HEIGHT),
            ("collapsed_toggle_width", COLLAPSED_TOGGLE_WIDTH),
            ("collapsed_label_padding_left", COLLAPSED_LABEL_PADDING_LEFT),
            ("collapsed_label_padding_right", COLLAPSED_LABEL_PADDING_RIGHT),
            ("collapsed_label_gap", COLLAPSED_LABEL_GAP),
        ] {
            assert_eq!(num(s, key), ours, "metrics.strip.{key}");
        }
        let m = table(&spec, "metrics");
        assert_eq!(num(m, "icon_box"), HARNESS_ICON);
        assert_eq!(num(m, "icon_small"), ICON_SMALL);
        assert_eq!(num(m, "hairline"), HAIRLINE);
        let limits = table(&spec, "limits");
        assert_eq!(num(limits, "tab_min_width"), TAB_MIN_WIDTH);
        assert_eq!(num(limits, "tab_max_width"), TAB_MAX_WIDTH);
        assert_eq!(num(limits, "tab_title_max_chars") as usize, TITLE_MAX_CHARS);
        let roles = table(&spec, "type.roles");
        for role in ["tab_active", "tab_inactive"] {
            assert_eq!(num(table(roles, role), "size"), TITLE_SIZE, "{role}");
        }
        let icons = table(&spec, "icons");
        for (key, ours) in [
            ("close", CLOSE_GLYPH),
            ("add", ADD_GLYPH),
            ("minimize", MINIMIZE_GLYPH),
            ("maximize", MAXIMIZE_GLYPH),
            ("window_close", WINDOW_CLOSE_GLYPH),
            ("panel_toggle", PANEL_TOGGLE_GLYPH),
        ] {
            assert_eq!(glyph(icons, key), ours, "icons.{key}");
        }
        for harness in Harness::ALL {
            assert_eq!(glyph(icons, harness.id()), harness.glyph(), "{harness:?}");
        }
        let copy = table(&spec, "copy");
        for (key, ours) in [
            ("tooltip_close_tab", TOOLTIP_CLOSE_TAB),
            ("tooltip_new_tab", TOOLTIP_NEW_TAB),
            ("tooltip_show_panel", TOOLTIP_SHOW_PANEL),
            ("tooltip_minimize", TOOLTIP_MINIMIZE),
            ("tooltip_maximize", TOOLTIP_MAXIMIZE),
            ("tooltip_close", TOOLTIP_CLOSE),
            ("palette_rename_tab_path", RENAME_TAB_PATH),
        ] {
            assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
        }
        let names: Vec<&str> = copy["harness_names"]
            .as_array()
            .expect("harness_names")
            .iter()
            .filter_map(toml::Value::as_str)
            .collect();
        for harness in Harness::ALL {
            assert!(names.contains(&harness.name()), "{harness:?}");
        }
    }

    #[test]
    fn harness_ids_round_trip() {
        for harness in Harness::ALL {
            assert_eq!(Harness::from_id(harness.id()), Some(harness));
        }
        assert_eq!(Harness::from_id("copilot"), None);
    }

    #[test]
    fn ac_tabs_02_width_is_content_clamped_to_88_200() {
        // 12 + 14 + 8 + title + 12 + 1 = title + 47; a status glyph adds 8 + 14, the active close 8 + 12.
        assert_eq!(tab_width(0.0, false, false), TAB_MIN_WIDTH);
        assert_eq!(
            tab_width(41.0, false, false),
            TAB_MIN_WIDTH,
            "88 exactly at a 41 px title"
        );
        assert_eq!(tab_width(42.0, false, false), 89.0);
        assert_eq!(tab_width(41.2, false, false), 89.0, "rounded up to whole px");
        assert_eq!(tab_width(42.0, true, false), 111.0);
        assert_eq!(tab_width(42.0, false, true), 109.0);
        assert_eq!(tab_width(42.0, true, true), 131.0);
        assert_eq!(tab_width(153.0, false, false), TAB_MAX_WIDTH);
        assert_eq!(tab_width(152.0, false, false), 199.0);
        assert_eq!(tab_width(111.0, true, true), TAB_MAX_WIDTH);
        assert_eq!(tab_width(110.0, true, true), 199.0);
        assert_eq!(tab_width(500.0, true, true), TAB_MAX_WIDTH);
        assert_eq!(label_width(70.0), 4.0 + 32.0 + 4.0 + 70.0 + 12.0 + 1.0);
        assert_eq!(label_width(69.5), 123.0);
    }

    #[test]
    fn ac_tabs_02_spans_are_contiguous_in_order() {
        let mut s = TabStrip::new(c3());
        s.set_title_widths(vec![90.0, 20.0, 30.0]);
        let spans: Vec<Span> = s.spans().into_iter().map(|(_, s)| s).collect();
        assert_eq!(
            spans,
            [
                Span { x: 0.0, w: 179.0 },
                Span { x: 179.0, w: 88.0 },
                Span { x: 267.0, w: 88.0 },
            ]
        );
        let input = s.layout_input(None);
        assert_eq!(input.content, 355.0);
        assert_eq!(input.active, Some(("t_update_ui_plan".into(), spans[0])));
        // Unmeasured titles count as empty: every tab at its minimum.
        let unmeasured = TabStrip::new(c3());
        assert_eq!(unmeasured.layout_input(None).content, 89.0 + 88.0 + 88.0);
    }

    #[test]
    fn ac_tabs_10_title_precedence_and_sanitization() {
        let long = "⠋ Update the UI section of docs/PLAN.md to match the round 3 design notes";
        assert_eq!(sanitize_title(long), "Update the UI section of docs/PLAN.md to");
        assert_eq!(sanitize_title(long).chars().count(), TITLE_MAX_CHARS);
        // The user's name wins over the OSC title, which wins over the harness or shell name.
        assert_eq!(display_title(Some("build"), Some(long), "zsh"), "build");
        assert_eq!(
            display_title(None, Some(long), "zsh"),
            "Update the UI section of docs/PLAN.md to"
        );
        assert_eq!(display_title(None, None, "zsh"), "zsh");
        // A title that sanitizes to nothing falls through.
        assert_eq!(
            display_title(Some("  "), Some("⠙⠹ \u{1b}"), "Claude Code"),
            "Claude Code"
        );
        assert_eq!(display_title(Some(""), Some("✳ Fix login"), "x"), "Fix login");
    }

    #[test]
    fn sanitize_strips_spinners_controls_and_invisible_marks() {
        assert_eq!(sanitize_title("✶ Thinking ✻"), "Thinking");
        assert_eq!(sanitize_title("◐ build ◓"), "build");
        assert_eq!(sanitize_title("\u{2722}\u{2733}\u{273d}◴◷ a"), "a");
        assert_eq!(sanitize_title("a\u{7}b\tc\n\u{9b}d"), "a b c d");
        assert_eq!(
            sanitize_title("evil\u{202e}gpj.exe\u{200b}\u{feff}\u{2066}"),
            "evilgpj.exe"
        );
        assert_eq!(sanitize_title("\u{200e}\u{200f}\u{202a}\u{2069}ok"), "ok");
        assert_eq!(sanitize_title("   a    b   "), "a b");
        assert_eq!(sanitize_title(""), "");
        // Characters next to the spinner set survive.
        assert_eq!(
            sanitize_title("\u{27ff}\u{2900}\u{25cf}\u{25d4}·"),
            "\u{27ff}\u{2900}\u{25cf}\u{25d4}·"
        );
        // The cap counts grapheme clusters, so an accent stays on its letter; the cut drops a trailing space.
        let accents = "e\u{301}".repeat(45);
        assert_eq!(sanitize_title(&accents), "e\u{301}".repeat(40));
        let spaced = format!("{} b", "a".repeat(40));
        assert_eq!(sanitize_title(&spaced), "a".repeat(40));
        let edge = format!("{} b", "a".repeat(39));
        assert_eq!(sanitize_title(&edge), "a".repeat(39));
        assert_eq!(sanitize_title(&"x".repeat(40)), "x".repeat(40));
    }

    #[test]
    fn scroll_into_view_scrolls_least() {
        let span = Span { x: 300.0, w: 100.0 };
        assert_eq!(scroll_into_view(0.0, 500.0, span), 0.0, "already visible");
        assert_eq!(scroll_into_view(0.0, 400.0, span), 0.0, "right edge exactly in view");
        assert_eq!(scroll_into_view(0.0, 350.0, span), 50.0, "right edge aligns");
        assert_eq!(scroll_into_view(350.0, 200.0, span), 300.0, "left edge aligns");
        assert_eq!(scroll_into_view(300.0, 200.0, span), 300.0);
        assert_eq!(scroll_into_view(250.0, 100.0, span), 300.0, "as wide as the viewport");
        assert_eq!(scroll_into_view(0.0, 80.0, span), 300.0, "wider than the viewport");
        assert_eq!(clamp_offset(-5.0, 100.0, 300.0), 0.0);
        assert_eq!(clamp_offset(250.0, 100.0, 300.0), 200.0);
        assert_eq!(clamp_offset(120.0, 100.0, 300.0), 120.0);
        assert_eq!(clamp_offset(50.0, 300.0, 100.0), 0.0);
    }

    #[test]
    fn ac_tabs_22_scroll_reveals_active_then_wheel_is_free() {
        let mut scroll = Scroll::default();
        let last = Span { x: 1500.0, w: 100.0 };
        assert_eq!(scroll.fit(600.0, 1600.0, Some(("t18", last))), 1000.0);
        // The wheel moves freely while the active tab, its span and the viewport stay put.
        scroll.scroll_by(-400.0);
        assert_eq!(scroll.offset(), 600.0);
        assert_eq!(scroll.fit(600.0, 1600.0, Some(("t18", last))), 600.0);
        scroll.scroll_by(-1000.0);
        assert_eq!(scroll.offset(), 0.0);
        scroll.scroll_by(5000.0);
        assert_eq!(scroll.offset(), 1000.0);
        // A new active tab is brought into view.
        let first = Span { x: 0.0, w: 120.0 };
        assert_eq!(scroll.fit(600.0, 1600.0, Some(("t1", first))), 0.0);
        // So is the same tab once its span or the viewport changes.
        scroll.scroll_by(300.0);
        let moved = Span { x: 100.0, w: 120.0 };
        assert_eq!(scroll.fit(600.0, 1600.0, Some(("t1", moved))), 100.0);
        scroll.scroll_by(300.0);
        assert_eq!(scroll.fit(500.0, 1600.0, Some(("t1", moved))), 100.0);
        // Without an active tab the offset is only clamped, and a returning tab is revealed again even with
        // the same span and viewport as before.
        let far = Span { x: 900.0, w: 100.0 };
        assert_eq!(scroll.fit(500.0, 1600.0, Some(("t1", far))), 500.0);
        scroll.scroll_by(-500.0);
        assert_eq!(scroll.fit(500.0, 400.0, None), 0.0);
        assert_eq!(scroll.fit(500.0, 1600.0, Some(("t1", far))), 500.0);
    }

    fn layout(chrome: Chrome, label: Option<f32>, content: f32, width: f32) -> StripLayout {
        let input = LayoutInput {
            chrome,
            label_width: label,
            content,
            active: None,
        };
        input.layout(width, &mut Scroll::default())
    }

    #[test]
    fn ac_tabs_07_add_follows_tabs_caption_at_right_end() {
        let l = layout(Chrome::Windows, None, 364.0, 970.0);
        assert_eq!(l.label, None);
        assert_eq!(l.viewport, Span { x: 0.0, w: 364.0 });
        assert_eq!(l.add, Span { x: 364.0, w: 32.0 });
        assert_eq!(
            l.drag,
            Span {
                x: 396.0,
                w: 970.0 - 138.0 - 396.0
            }
        );
        assert_eq!(
            l.caption,
            Some([
                Span { x: 832.0, w: 46.0 },
                Span { x: 878.0, w: 46.0 },
                Span { x: 924.0, w: 46.0 },
            ])
        );
        // The collapsed-panel label comes first.
        let l = layout(Chrome::LinuxClient, Some(80.0), 364.0, 970.0);
        assert_eq!(l.label, Some(Span { x: 0.0, w: 80.0 }));
        assert_eq!(l.viewport, Span { x: 80.0, w: 364.0 });
        assert_eq!(l.add.x, 444.0);
    }

    #[test]
    fn ac_tabs_08_server_decorations_draw_no_caption() {
        let l = layout(Chrome::LinuxServer, None, 364.0, 970.0);
        assert_eq!(l.caption, None);
        assert_eq!(l.drag, Span { x: 396.0, w: 574.0 });
        // Overflowing tabs then use the whole width but `+`.
        let l = layout(Chrome::LinuxServer, None, 2000.0, 970.0);
        assert_eq!(l.viewport.w, 938.0);
        assert_eq!(l.drag.w, 0.0);
        assert!(!Chrome::LinuxServer.caption_buttons());
        assert!(Chrome::LinuxClient.caption_buttons() && Chrome::Windows.caption_buttons());
        assert!(Chrome::LinuxClient.client_caption());
        assert!(!Chrome::Windows.client_caption() && !Chrome::LinuxServer.client_caption());
    }

    #[test]
    fn ac_tabs_22_overflow_shrinks_viewport_keeps_drag_gap() {
        let l = layout(Chrome::Windows, None, 2000.0, 970.0);
        assert_eq!(
            l.viewport,
            Span {
                x: 0.0,
                w: 970.0 - 32.0 - 46.0 - 138.0
            }
        );
        assert_eq!(l.add.x, l.viewport.right());
        assert_eq!(
            l.drag,
            Span {
                x: l.add.right(),
                w: MIN_DRAG_GAP
            }
        );
        // A window too narrow for the chrome: nothing goes negative, the caption stays right of `+`.
        let l = layout(Chrome::Windows, Some(100.0), 2000.0, 200.0);
        assert_eq!(l.viewport, Span { x: 100.0, w: 0.0 });
        assert_eq!(l.drag.w, 0.0);
        assert_eq!(l.caption.map(|c| c[0].x), Some(l.add.right()));
    }

    #[test]
    fn ac_tabs_09_windows_hit_test() {
        let l = layout(Chrome::Windows, None, 364.0, 970.0);
        for (x, y, want) in [
            (10.0, 16.0, Hit::Client),  // a tab
            (380.0, 16.0, Hit::Client), // `+`
            (395.9, 16.0, Hit::Client),
            (396.0, 16.0, Hit::Caption), // the drag gap starts at `+`'s right edge
            (600.0, 0.0, Hit::Caption),
            (831.9, 31.9, Hit::Caption),
            (832.0, 16.0, Hit::Min),
            (877.9, 16.0, Hit::Min),
            (878.0, 16.0, Hit::Max),
            (924.0, 16.0, Hit::Close),
            (969.9, 16.0, Hit::Close),
            (970.0, 16.0, Hit::Client), // beyond the strip
            (600.0, 32.0, Hit::Client), // below it
            (600.0, -0.1, Hit::Client),
            (-1.0, 16.0, Hit::Client),
        ] {
            assert_eq!(l.hit(x, y), want, "({x}, {y})");
        }
        // Without caption buttons the gap is still a drag region and nothing is a button.
        let l = layout(Chrome::LinuxServer, None, 364.0, 970.0);
        assert_eq!(l.hit(969.0, 16.0), Hit::Caption);
        assert_eq!(l.hit(396.0, 16.0), Hit::Caption);
    }

    #[test]
    fn layout_scrolls_active_into_view_and_maps_pointer() {
        let mut s = strip(
            StripInput {
                tabs: (0..18).map(|i| tab(&format!("t{i}"), Harness::Shell, "zsh")).collect(),
                active: Some("t17".into()),
                ..StripInput::new(Chrome::Windows)
            },
            21.0,
        );
        let input = s.layout_input(None);
        assert_eq!(input.content, 18.0 * 88.0);
        let mut scroll = Scroll::default();
        let l = input.layout(970.0, &mut scroll);
        assert_eq!(l.viewport.w, 754.0);
        assert_eq!(l.offset, 18.0 * 88.0 - 754.0);
        assert_eq!(l.content_x(l.viewport.x), l.offset);
        assert_eq!(l.content_x(100.0), 100.0 + l.offset);
        // The label shifts the viewport and the mapping.
        s.set_title_widths(vec![21.0; 18]);
        let l = s.layout_input(Some(50.0)).layout(970.0, &mut Scroll::default());
        assert_eq!(l.content_x(50.0), l.offset);
    }

    #[test]
    fn active_tone_and_close() {
        let mut s = TabStrip::new(c3());
        let (active, zsh) = (s.tabs()[0].clone(), s.tabs()[1].clone());
        assert_eq!(active.tone(), Tone::FgStrong);
        assert_eq!(zsh.tone(), Tone::Muted);
        assert_eq!(s.active().map(|t| t.id.as_str()), Some("t_update_ui_plan"));
        assert_eq!(active.title, "Update UI plan");
        assert_eq!(zsh.element_id(), "tabs.tab:t_zsh");
        assert!(s.shows_close(&active));
        assert!(!s.shows_close(&zsh));
        assert!(s.hover("t_zsh", true));
        assert!(!s.hover("t_zsh", true));
        assert!(s.shows_close(&zsh));
        // Entering nvim before zsh's leave arrives: the late leave keeps nvim hovered.
        assert!(s.hover("t_nvim", true));
        assert!(!s.shows_close(&zsh));
        assert!(!s.hover("t_zsh", false));
        assert!(s.shows_close(&s.tabs()[2].clone()));
        assert!(s.hover("t_nvim", false));
        assert!(!s.shows_close(&s.tabs()[2].clone()));
        assert!(!s.hover("t_nvim", false));
        // A new snapshot keeps the hover and drops a drag.
        s.hover("t_nvim", true);
        s.begin_drag("t_zsh", 0.0);
        s.set_input(StripInput {
            active: Some("t_zsh".into()),
            ..c3()
        });
        assert!(!s.dragging());
        assert!(s.shows_close(&s.tabs()[2].clone()));
        assert_eq!(s.active().map(|t| t.id.as_str()), Some("t_zsh"));
        assert_eq!(s.chrome(), Chrome::Windows);
        assert_eq!(s.label(), None);
        let collapsed = TabStrip::new(StripInput {
            worktree_label: Some("ui-mockups".into()),
            ..c3()
        });
        assert_eq!(collapsed.label(), Some("ui-mockups"));
        let no_active = TabStrip::new(StripInput { active: None, ..c3() });
        assert!(no_active.active().is_none());
        assert_eq!(no_active.layout_input(None).active, None);
    }

    #[test]
    fn ac_tabs_14_drag_reorders_and_sends_order() {
        // Widths 179 (claude, blocked, active), 88, 88.
        let mut s = TabStrip::new(c3());
        s.set_title_widths(vec![90.0, 20.0, 30.0]);
        let mut sent = Sent::default();
        assert!(!s.drag_to(100.0), "no drag in progress");
        assert!(!s.end_drag(&mut sent));
        s.begin_drag("t_update_ui_plan", 50.0);
        assert!(s.dragging());
        // Its left edge at 40: the slot edges among zsh, nvim are 0, 88, 176; 0 is closest.
        assert!(!s.drag_to(90.0));
        assert_eq!(drawn(&s), ["t_update_ui_plan", "t_zsh", "t_nvim"]);
        // Left edge 45 is nearer 88 than 0.
        assert!(s.drag_to(95.0));
        assert_eq!(drawn(&s), ["t_zsh", "t_update_ui_plan", "t_nvim"]);
        assert_eq!(s.spans()[1], (0, Span { x: 88.0, w: 179.0 }));
        assert!(s.drag_to(250.0));
        assert_eq!(drawn(&s), ["t_zsh", "t_nvim", "t_update_ui_plan"]);
        assert!(!s.drag_to(5000.0));
        assert!(s.end_drag(&mut sent));
        assert!(!s.dragging());
        assert_eq!(ids(&s), ["t_zsh", "t_nvim", "t_update_ui_plan"]);
        assert_eq!(sent.0, [("t_update_ui_plan".to_string(), "order=2".to_string())]);
        // Widths travel with their tabs.
        assert_eq!(s.spans()[2].1, Span { x: 176.0, w: 179.0 });
        // Dropped where it started: nothing is sent.
        s.begin_drag("t_zsh", 10.0);
        assert!(!s.drag_to(-500.0));
        assert!(!s.end_drag(&mut sent));
        assert_eq!(sent.0.len(), 1);
        // Leftwards, with a tie at equal distance keeping the lower slot.
        s.begin_drag("t_update_ui_plan", 0.0);
        assert!(s.drag_to(44.0));
        assert_eq!(drawn(&s), ["t_update_ui_plan", "t_zsh", "t_nvim"]);
        assert!(s.end_drag(&mut sent));
        assert_eq!(sent.0[1], ("t_update_ui_plan".to_string(), "order=0".to_string()));
        // An unknown id starts nothing.
        s.begin_drag("t_gone", 0.0);
        assert!(!s.dragging());
    }

    #[test]
    fn ac_tabs_24_move_active_left_right() {
        let mut s = TabStrip::new(c3());
        let mut sent = Sent::default();
        assert!(
            !s.move_active(Move::Left, &mut sent),
            "first tab: Move left sends nothing"
        );
        assert!(sent.0.is_empty());
        assert!(s.move_active(Move::Right, &mut sent));
        assert!(s.move_active(Move::Right, &mut sent));
        assert_eq!(ids(&s), ["t_zsh", "t_nvim", "t_update_ui_plan"]);
        assert!(
            !s.move_active(Move::Right, &mut sent),
            "last tab: Move right sends nothing"
        );
        assert!(s.move_active(Move::Left, &mut sent));
        assert_eq!(ids(&s), ["t_zsh", "t_update_ui_plan", "t_nvim"]);
        let orders: Vec<&str> = sent.0.iter().map(|(_, o)| o.as_str()).collect();
        assert_eq!(orders, ["order=1", "order=2", "order=1"]);
        assert!(sent.0.iter().all(|(id, _)| id == "t_update_ui_plan"));
        let mut none = TabStrip::new(StripInput { active: None, ..c3() });
        assert!(!none.move_active(Move::Right, &mut sent));
        // Measured widths move with the tab.
        let mut m = TabStrip::new(c3());
        m.set_title_widths(vec![90.0, 20.0, 30.0]);
        assert!(m.move_active(Move::Right, &mut sent));
        let widths: Vec<f32> = m.spans().into_iter().map(|(_, s)| s.w).collect();
        assert_eq!(widths, [88.0, 179.0, 88.0]);
    }

    /// AC-TABS-24: the host's list follows a move made in the strip; tabs the strip does not show keep their place.
    #[test]
    fn the_tab_list_follows_the_strip_order() {
        let strip = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let mut list = ["a", "x", "b", "y", "c"];
        follow_strip(&mut list, |t: &&str| *t, &strip(&["c", "a", "b"]));
        assert_eq!(list, ["c", "x", "a", "y", "b"]);
        follow_strip(&mut list, |t: &&str| *t, &strip(&["c", "a", "b"]));
        assert_eq!(list, ["c", "x", "a", "y", "b"], "unchanged order: unchanged list");
        follow_strip(&mut list, |t: &&str| *t, &strip(&["y", "gone", "x"]));
        assert_eq!(list, ["c", "y", "a", "x", "b"], "an id the list lacks is skipped");
    }

    /// A pending tab is keyed by its request, ends with its answer or its environment's link, and restores the
    /// tab that was visible before it.
    #[test]
    fn pending_tabs_follow_their_requests() {
        let mut p = PendingTabs::default();
        let a = p.open(0, 7, Some("t_a".into()));
        let b = p.open(0, 8, None);
        let c = p.open(1, 7, Some("t_c".into()));
        assert_eq!(
            (a.as_str(), b.as_str(), c.as_str()),
            ("pending:0:7", "pending:0:8", "pending:1:7")
        );
        assert!(p.contains(&a) && p.contains(&c) && !p.contains("t_a"));
        let keys = |p: &PendingTabs, env| p.of_env(env).map(|t| t.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&p, 0), [a.clone(), b.clone()]);
        assert_eq!(p.take(0, 9), None, "unknown request");
        assert_eq!(p.take(1, 8), None, "request of another environment");
        let taken = p.take(0, 7).expect("pending");
        assert_eq!((taken.key, taken.previous.as_deref()), (a.clone(), Some("t_a")));
        assert!(!p.contains(&a));
        assert_eq!(p.take(0, 7), None, "answered once");
        let lost: Vec<String> = p.take_env(0).into_iter().map(|t| t.key).collect();
        assert_eq!(lost, [b]);
        assert_eq!(keys(&p, 1), std::slice::from_ref(&c));
        p.clear();
        assert!(!p.contains(&c));
    }

    #[test]
    fn ac_tabs_23_rename_sends_one_title_update() {
        let mut s = TabStrip::new(c3());
        let mut sent = Sent::default();
        let prompt = s.rename_prompt("t_zsh").expect("tab");
        assert_eq!(
            prompt,
            RenamePrompt {
                id: "t_zsh".into(),
                path: "Rename tab ›",
                query: "zsh".into(),
            }
        );
        assert_eq!(s.rename_prompt("t_gone"), None);
        assert!(!s.rename("t_zsh", "   ", &mut sent), "an empty name sends nothing");
        assert!(!s.rename("t_zsh", "⠋", &mut sent));
        assert!(!s.rename("t_gone", "x", &mut sent));
        assert!(sent.0.is_empty());
        assert!(s.rename("t_zsh", "  build\n", &mut sent));
        assert_eq!(sent.0, [("t_zsh".to_string(), "title=build".to_string())]);
        assert_eq!(s.tabs()[1].title, "build");
        assert_eq!(s.rename_prompt("t_zsh").map(|p| p.query), Some("build".into()));
        // A restart reads `title_user` back, which beats any OSC title.
        let mut zsh = tab("t_zsh", Harness::Shell, "zsh");
        zsh.user_title = Some("build".into());
        zsh.osc_title = Some("vim README.md".into());
        let restarted = TabStrip::new(StripInput {
            tabs: vec![zsh],
            ..StripInput::new(Chrome::Windows)
        });
        assert_eq!(restarted.tabs()[0].title, "build");
    }

    #[test]
    fn ac_tabs_15_new_tab_in_m1_is_a_shell_at_once() {
        let s = TabStrip::new(c3());
        assert_eq!(s.new_tab(), Some(TabsEvent::NewTab(Harness::Shell)));
        let empty = TabStrip::new(StripInput {
            chooser: Vec::new(),
            ..c3()
        });
        assert_eq!(empty.new_tab(), None);
    }

    #[test]
    fn chooser_preselects_last_used_kind() {
        let all: Vec<ChooserEntry> = Harness::ALL
            .into_iter()
            .map(|harness| ChooserEntry {
                harness,
                on_path: harness != Harness::Pi,
            })
            .collect();
        let chooser = Chooser::new(all.clone(), Some(Harness::Codex)).expect("entries");
        assert_eq!((chooser.selected, chooser.preselected()), (2, Harness::Codex));
        assert_eq!(chooser.clone().open(), TabsEvent::Choose(chooser));
        let first = Chooser::new(all.clone(), None).expect("entries");
        assert_eq!(first.preselected(), Harness::Shell);
        // A last-used kind that is not offered falls back to the first entry.
        let shell_only = Chooser::new(M1_CHOOSER.to_vec(), Some(Harness::Codex)).expect("entries");
        assert_eq!(shell_only.preselected(), Harness::Shell);
        assert_eq!(shell_only.open(), TabsEvent::NewTab(Harness::Shell));
        assert_eq!(Chooser::new(Vec::new(), Some(Harness::Shell)), None);
        let s = TabStrip::new(StripInput {
            chooser: all,
            last_used: Some(Harness::Omp),
            ..c3()
        });
        match s.new_tab() {
            Some(TabsEvent::Choose(c)) => assert_eq!(c.preselected(), Harness::Omp),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn caption_tooltips_in_button_order() {
        let titles = TabStrip::caption_tooltips().map(|t| t.title);
        assert_eq!(titles, ["Minimize", "Maximize", "Close"]);
    }

    #[test]
    fn span_edges() {
        let s = Span { x: 10.0, w: 5.0 };
        assert_eq!(s.right(), 15.0);
        assert!(s.contains(10.0) && s.contains(14.99));
        assert!(!s.contains(15.0) && !s.contains(9.99));
    }
}
