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
    /// The agent's status message (`msg`), unsanitized; the glyph tooltip's second line (AC-STAT-16).
    pub msg: Option<String>,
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
/// (`welcome.harnesses`, `core.status`), in chooser order. A program that is not on PATH has no entry.
pub fn chooser_entries(harnesses: &[String]) -> Vec<ChooserEntry> {
    Harness::ALL
        .into_iter()
        .filter(|h| available(*h, harnesses))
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
    /// The current worktree's tabs in the daemon's order.
    pub tabs: Vec<TabInput>,
    pub active: Option<String>,
    pub chrome: Chrome,
    /// The worktree name shown before the tabs while the panel is collapsed (`tabs.worktree`, AC-TABS-17).
    pub worktree_label: Option<String>,
    pub chooser: Vec<ChooserEntry>,
    /// The kind the chooser preselects (`last_harness` in `ui.json`).
    pub last_used: Option<Harness>,
    /// `tabs.add` is drawn: there is a current worktree for a new tab. Without a project there is none, and the
    /// strip holds only the caption buttons (AC-STATE-01; no terminals outside projects).
    pub add: bool,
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
            add: true,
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
    /// Opened by `agent.spawn` rather than `terminal.new`: a refusal is shown in the notice bar.
    pub agent: bool,
    /// The failed tab a Start fresh spawn replaces: closed once the spawn is answered ok.
    pub replaces: Option<String>,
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
        self.push(env, request, previous, false, None)
    }

    /// As [`Self::open`] for an `agent.spawn` `request`, which replaces the failed tab `replaces` when given.
    pub fn open_agent(
        &mut self,
        env: usize,
        request: u64,
        previous: Option<String>,
        replaces: Option<String>,
    ) -> String {
        self.push(env, request, previous, true, replaces)
    }

    fn push(
        &mut self,
        env: usize,
        request: u64,
        previous: Option<String>,
        agent: bool,
        replaces: Option<String>,
    ) -> String {
        let key = format!("{PENDING_PREFIX}{env}:{request}");
        self.0.push(PendingTab {
            key: key.clone(),
            previous,
            agent,
            replaces,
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
    /// `tabs.add` takes its square (see [`StripInput::add`]).
    pub add: bool,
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
        let add_width = if self.add { ADD_BUTTON } else { 0.0 };
        let room = (width - start - add_width - min_drag - caption_width).max(0.0);
        let viewport = Span {
            x: start,
            w: self.content.min(room),
        };
        let add = Span {
            x: viewport.right(),
            w: add_width,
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
    pub msg: Option<String>,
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
    add: bool,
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
                msg: t.msg,
            })
            .collect();
        TabStrip {
            tabs,
            widths: Vec::new(),
            chrome: input.chrome,
            label: input.worktree_label,
            chooser: input.chooser,
            last_used: input.last_used,
            add: input.add,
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
            add: self.add,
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
#[path = "tabs_tests.rs"]
mod tests;
