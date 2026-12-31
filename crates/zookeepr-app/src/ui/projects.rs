//! The PROJECTS tree (M2.U1; R1–R3, R8, R9, R16; `layout-c3.html` c3-main, c3-keyboard; `flows-v3.html` f3-empty).
//!
//! [`ProjectsView`] paints a [`Tree`] as the panel body: the `Projects` header with its count, then one
//! `metrics.row_height` row per visible project, group and worktree in a `uniform_list`, or the empty state (one
//! muted line and the `Add project…` text action, R16). A row is indented `indent_base + level × indent_step`;
//! projects and groups read chevron · icon · name, worktrees glyph slot · name · branch (aliased only) · counters
//! (AC-TREE-02, AC-TREE-04). The current worktree is filled `fill_selected` with its name `fg_strong` (R1), hover
//! fills `fill_hover` (R2), and the keyboard cursor is a 1 px inset `muted` outline drawn only while the tree has
//! keyboard focus from the keyboard (R3); no bars, no tinted blocks. The hovered row and the keyboard cursor row show
//! their actions right-aligned over their end (`+` new worktree in its project, `⋯` its palette actions, also opened by
//! a right-click on the row; R2, AC-TREE-11/12, DECISIONS 2026-12-16 hover states), and the header its filter glyph
//! and `+` (Add project) while hovered or keyboard-focused (R9, AC-PANEL-16). The filter's line stands under the
//! header while it is in use (AC-PANEL-46). Text sizes and row heights follow the UI zoom
//! ([`UiZoom`]); widths, indents and icons do not. It emits [`ProjectsEvent`]s; the root view decides what they
//! do. What a key or click does to the tree is decided in `vm/tree.rs`. A tree drawn from an environment's cached
//! snapshot (M2.D2) is stale until its core answers: every row's text is `muted` (AC-STATE-25).

use std::ops::Range;

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, Role, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::ui::scrollbar::scrollbar;
use crate::ui::{menu, press};
use crate::{
    icons::Icon,
    ui::{
        actions::{chord_from_keystroke, is_menu_key},
        button::MORE,
        fonts::{mono_font, tabular_font, ui_font},
        icons,
        panel_filter::{self, FilterEvent, PanelFilter},
        root::UiZoom,
        status,
        tabs::{note_tooltip, tooltip},
        test_ids::{ui_focus_id, ui_id},
        theme::{self, Color, RowState},
    },
    vm::{
        a11y,
        filter::Marks,
        keymap::{self, Focus, Keymap, Route},
        metrics::ZoomStep,
        status::TreeStatus,
        tree::{Folder, Outcome, Reorder, Row, RowKey, RowKind, Tree, WorktreeRow},
    },
};
use zookeepr_proto::model::{ProjectView, Worktree};

/// `metrics.row_height`.
const ROW_HEIGHT: f32 = 24.0;
/// `metrics.panel_side_padding`.
const SIDE_PADDING: f32 = 12.0;
/// `metrics.panel.section_header_height` and `section_header_gap`.
const HEADER_HEIGHT: f32 = 24.0;
const HEADER_GAP: f32 = 4.0;
/// `type.roles.section_header` size and weight.
const HEADER_SIZE: f32 = 12.0;
const HEADER_WEIGHT: u16 = 500;
/// `metrics.indent_base`, `metrics.indent_step`: a row's content starts at `base + level × step` (AC-TREE-01).
const INDENT_BASE: f32 = 12.0;
const INDENT_STEP: f32 = 16.0;
/// `metrics.tree.padding_right`.
const PADDING_RIGHT: f32 = 12.0;
/// `metrics.tree.lead` (the glyph or chevron slot) and `metrics.tree.lead_margin`.
const LEAD: f32 = 16.0;
const LEAD_MARGIN: f32 = 4.0;
/// `metrics.icon_small`: the chevron.
const ICON_SMALL: f32 = 12.0;
/// `metrics.icon_box` and `metrics.tree.project_icon_margin`.
const ICON_BOX: f32 = 14.0;
const ICON_MARGIN: f32 = 8.0;
/// `metrics.tree.branch_margin`, `metrics.tree.counters_padding`.
const BRANCH_MARGIN: f32 = 8.0;
const COUNTERS_PADDING: f32 = 8.0;
/// `type.roles.row` (groups, worktrees) and `type.roles.project_name`: 13 px, weight 400 / 500.
const ROW_TEXT_SIZE: f32 = 13.0;
const ROW_WEIGHT: u16 = 400;
const PROJECT_WEIGHT: u16 = 500;
/// `type.roles.branch`, `type.roles.git_counters`: JetBrains Mono 12 px, `muted`.
const MONO_SIZE: f32 = 12.0;
/// The branch gives way before the name (AC-TREE-06): CSS `flex: 0 1000 auto` against the name's `0 1 auto`.
const BRANCH_SHRINK: f32 = 1000.0;
/// `copy.section_projects`, `copy.empty_projects`, `copy.empty_projects_action`.
pub const HEADER_TITLE: &str = "Projects";
pub const EMPTY_LINE: &str = "No projects added.";
pub const EMPTY_ACTION: &str = "Add project…";
/// The name of the header's `+`; the palette row is `Add project…`.
const HEADER_ADD_NAME: &str = "Add project";
/// `copy.tooltip_add_worktree`: a row's `+`; its action carries the chord.
const ADD_WORKTREE: &str = "New worktree";
const WORKTREE_CREATE: &str = "worktree.create";
/// `copy.no_matches` (AC-PANEL-12).
pub const NO_MATCHES: &str = "No matches";
/// `type.roles.section_count` weight: the blocked count of a folded row (AC-TREE-21).
const COUNT_WEIGHT: u16 = 500;
/// `type.roles.match`: matched characters (R4).
const MATCH_WEIGHT: f32 = 600.0;
/// `type.roles.ancestor`: a filtered row shown only for its matches (AC-PANEL-08).
const ANCESTOR_WEIGHT: u16 = 400;
/// The action that opens the filter; its chord goes in the header glyph's tooltip (`copy.tooltip_filter`).
const PANEL_SEARCH: &str = "panel.search";

mod cells;
mod drag;
mod header;
mod name_on_top;

pub(crate) use cells::dim_branch;
use cells::{folder_cells, waits_inside, worktree_cells};
pub(crate) use drag::landing_line;

/// What the tree asks of the root view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsEvent {
    /// The current worktree changed (a click, Enter, `worktree.next/prev`, or the previous one went away): the
    /// strip shows its tabs.
    Selected(String),
    /// A worktree was opened (click, Enter): focus goes to its terminal.
    Opened(String),
    /// Escape in the tree: focus returns to the terminal.
    Leave,
    /// `Delete` on a project or worktree row: its remove action with the row as target.
    Remove(RowKey),
    /// `Ctrl+Shift+↑/↓`: `project.update` / `worktree.update {id, order}`.
    Reorder(Reorder),
    /// A project or group folded or unfolded: the folded set (`ui.json` `collapsed_projects`).
    Folded(Vec<String>),
    /// `Add project…` or the header's `+` was activated (click or Enter): open the path prompt.
    AddRequested,
    /// A row's `+`: the `New worktree ›` step for this project (AC-TREE-12).
    NewWorktree(String),
    /// A row's `⋯`: the menu of this row's actions (AC-TREE-12).
    Actions(RowKey),
}

pub struct ProjectsView {
    tree: Tree,
    /// The tree's keyboard focus (one stop; the cursor moves inside it).
    focus: FocusHandle,
    add_focus: FocusHandle,
    header_hovered: bool,
    scroll: UniformListScrollHandle,
    /// Which chords are global and so pass the focused tree by (D29).
    keymap: Keymap,
    /// The project filter (M2.U4), under the header while it is in use ([`ProjectsView::filter_shown`]).
    filter: Entity<PanelFilter>,
    /// The rows come from a cached snapshot, not (yet) from the core.
    stale: bool,
    /// The connection is lost: the rows are as they were then.
    frozen: bool,
    /// Worktree glyphs and what waits in each project and group (M3.U3).
    status: TreeStatus,
    /// The Attention strip (M3.U2), above the header while there are projects.
    attention: Option<gpui::AnyView>,
    /// The row on its way to another place.
    dragging: Option<drag::Dragging>,
}

impl EventEmitter<ProjectsEvent> for ProjectsView {}

/// The id of the row `key`.
fn row_id(key: &RowKey) -> String {
    format!("panel.tree.row:{}", key.ui_key())
}

impl ProjectsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let filter = cx.new(PanelFilter::new);
        cx.subscribe(&filter, |this, _, event: &FilterEvent, cx| match event {
            FilterEvent::Changed(query) => {
                this.tree.set_query(query);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            FilterEvent::Leave => cx.emit(ProjectsEvent::Leave),
        })
        .detach();
        Self {
            tree: Tree::default(),
            focus: cx.focus_handle().tab_stop(true),
            add_focus: cx.focus_handle().tab_stop(true),
            // Focusable (a screen reader can focus it) but off the Tab cycle, which goes Attention → tree
            // (FIXTURES §7.2.1); the keyboard reaches Add project from the palette (`project.add`) and the filter by
            // its chord.
            header_hovered: false,
            scroll: UniformListScrollHandle::new(),
            keymap: Keymap::defaults(),
            filter,
            stale: false,
            frozen: false,
            status: TreeStatus::default(),
            attention: None,
            dragging: None,
        }
    }

    /// The agents' status marks: worktree glyphs and blocked counts of collapsed projects.
    pub fn set_status(&mut self, status: TreeStatus, cx: &mut Context<Self>) {
        if self.status != status {
            self.status = status;
            cx.notify();
        }
    }

    /// The agents' status marks as drawn.
    pub fn status(&self) -> &TreeStatus {
        &self.status
    }

    /// Whether the rows come from a cached snapshot (drawn `muted`) rather than from the core.
    pub fn set_stale(&mut self, stale: bool, cx: &mut Context<Self>) {
        if self.stale != stale {
            self.stale = stale;
            cx.notify();
        }
    }

    /// Whether the connection these rows came over is lost (drawn dimmed, AC-STATE-08).
    pub fn set_frozen(&mut self, frozen: bool, cx: &mut Context<Self>) {
        if self.frozen != frozen {
            self.frozen = frozen;
            cx.notify();
        }
    }

    /// Places the Attention strip above the `Projects` header.
    pub fn set_attention(&mut self, attention: gpui::AnyView, cx: &mut Context<Self>) {
        self.attention = Some(attention);
        cx.notify();
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// `panel.search` (`Ctrl+Shift+S`, AC-PANEL-06): the filter line opens with keyboard focus, when there are projects.
    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree.count().is_some() {
            window.focus(&self.filter.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The field of the filter.
    #[cfg(feature = "ui-test")]
    pub fn filter_input(&self, cx: &gpui::App) -> Entity<crate::ui::text_input::TextInput> {
        self.filter.read(cx).input().clone()
    }

    /// Whether the filter has keyboard focus.
    pub fn filter_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.filter.focus_handle(cx).is_focused(window)
    }

    /// Whether the filter line is drawn: while it has keyboard focus or a text (AC-PANEL-46).
    pub fn filter_shown(&self, window: &Window, cx: &gpui::App) -> bool {
        self.tree.count().is_some() && (!self.tree.query().is_empty() || self.filter_focused(window, cx))
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        self.keymap = keymap;
        cx.notify();
    }

    /// Restores the folded projects and groups (`ui.json` `collapsed_projects`).
    pub fn set_collapsed(&mut self, keys: &[String], cx: &mut Context<Self>) {
        self.tree.set_collapsed(keys.iter().map(String::as_str));
        cx.notify();
    }

    /// Replaces the data; a current worktree that moved because its worktree went away is announced. Equal data changes
    /// nothing.
    pub fn refresh(&mut self, projects: &[ProjectView], worktrees: &[Worktree], cx: &mut Context<Self>) {
        if self.tree.projects() == projects && self.tree.worktrees() == worktrees {
            return;
        }
        if self.tree.refresh(projects, worktrees)
            && let Some(id) = self.tree.selected_id()
        {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
        }
        cx.notify();
    }

    /// Makes worktree `id` current.
    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tree.select(id) {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
            cx.notify();
        }
    }

    /// Makes the first worktree of project `id` current.
    pub fn select_project(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tree.select_project(id)
            && let Some(id) = self.tree.selected_id()
        {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
            cx.notify();
        }
    }

    /// `worktree.next` / `worktree.prev`.
    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.tree.step(forward) {
            cx.emit(ProjectsEvent::Selected(id));
            cx.notify();
        }
    }

    /// `sidebar.focus`: keyboard focus with the cursor on the current row (AC-TREE-15).
    pub fn focus_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.tree.focus() {
            self.reveal(index);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether the tree has keyboard focus.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The palette's `project.move_up/down` or `worktree.move_up/down` of `row`; `None` past the first or last sibling.
    pub fn move_request(&self, row: &RowKey, down: bool) -> Option<Reorder> {
        match self.tree.reorder(row, down) {
            Outcome::Reorder(reorder) => Some(reorder),
            _ => None,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if is_menu_key(&event.keystroke)
            && let Some(row) = self.tree.cursor().cloned()
        {
            cx.stop_propagation();
            menu::from(&row_id(&row), cx);
            cx.emit(ProjectsEvent::Actions(row));
            return;
        }
        let Some(chord) = chord_from_keystroke(&event.keystroke) else {
            return;
        };
        let Route::List(key) = keymap::dispatch(&self.keymap, false, Focus::List, chord) else {
            return;
        };
        cx.stop_propagation();
        let before = self.tree.selected_id().map(str::to_owned);
        let outcome = self.tree.handle(key);
        self.apply(outcome, before, cx);
    }

    fn apply(&mut self, outcome: Outcome, before: Option<String>, cx: &mut Context<Self>) {
        match outcome {
            Outcome::None => return,
            Outcome::Moved => {}
            Outcome::Folded => {
                let keys = self.tree.collapsed().map(str::to_owned).collect();
                cx.emit(ProjectsEvent::Folded(keys));
            }
            Outcome::Open(id) => {
                if before.as_deref() != Some(id.as_str()) {
                    cx.emit(ProjectsEvent::Selected(id.clone()));
                }
                cx.emit(ProjectsEvent::Opened(id));
            }
            Outcome::Leave => cx.emit(ProjectsEvent::Leave),
            Outcome::Remove(key) => cx.emit(ProjectsEvent::Remove(key)),
            Outcome::Reorder(reorder) => cx.emit(ProjectsEvent::Reorder(reorder)),
        }
        if let Some(index) = self.tree.cursor_index() {
            self.reveal(index);
        }
        cx.notify();
    }

    /// A click: a worktree opens; a project or group folds or unfolds and takes the cursor (drawn only after
    /// keyboard input, AC-TREE-14).
    fn clicked(&mut self, key: &RowKey, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.tree.selected_id().map(str::to_owned);
        self.tree.set_cursor(key);
        let outcome = match key {
            RowKey::Worktree(id) => {
                self.tree.select(id);
                Outcome::Open(id.clone())
            }
            _ => {
                self.tree.toggle(key);
                window.focus(&self.focus, cx);
                Outcome::Folded
            }
        };
        self.apply(outcome, before, cx);
    }

    /// A row action's click: `+` asks for a worktree in the row's project, `⋯` puts the cursor on the row and
    /// asks for its menu. The row's own click does not run.
    fn row_action(&mut self, key: &RowKey, more: bool, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if more {
            self.tree.set_cursor(key);
            menu::from(&row_id(key), cx);
            cx.emit(ProjectsEvent::Actions(key.clone()));
        } else if let Some(project) = self.tree.project_of(key) {
            cx.emit(ProjectsEvent::NewWorktree(project.to_owned()));
        }
    }

    fn rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The row that stands on top of the list is drawn there alone. Its place keeps its height, which the list takes
        // that of all its rows from.
        let on_top = self.on_top(range.start);
        let height = px(UiZoom::get(cx).scaled(ROW_HEIGHT));
        let empty = || div().h(height).into_any_element();
        range
            .map(|index| {
                let row = (on_top != Some(index)).then(|| self.draw(index, window, cx));
                row.flatten().unwrap_or_else(empty)
            })
            .collect()
    }

    /// Row `index` as it is now.
    fn draw(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = self.tree.rows().get(index)?;
        let at = self.tree.cursor() == Some(&row.key) && self.focus.is_focused(window);
        let state = RowState {
            selected: matches!(&row.key, RowKey::Worktree(id) if self.tree.selected_id() == Some(id.as_str())),
            hovered: self.tree.hovered() == Some(&row.key),
            cursor: at && window.last_input_was_keyboard(),
        };
        Some(self.row(row, state, at, self.tree.marks().get(index), window, cx))
    }

    fn row(
        &self,
        row: &Row,
        state: RowState,
        focused: bool,
        marks: Option<&Marks>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let ancestor = marks.is_some_and(|m| m.ancestor);
        let marks = marks.cloned().unwrap_or_default();
        let key = row.key.ui_key();
        let element_id = row_id(&row.key);
        let state = RowState {
            hovered: state.hovered || menu::held(&element_id, cx),
            ..state
        };
        let (name, open) = match &row.kind {
            RowKind::Folder(folder) => (folder.name.clone(), Some(folder.open)),
            RowKind::Worktree(worktree) => match &worktree.branch {
                Some(branch) => (format!("{}, {branch}", worktree.name), None),
                None => (worktree.name.clone(), None),
            },
        };
        // The actions stand over the row's end, however wide it is: that gives way whole.
        let acts = state.hovered || state.cursor;
        let shown_name = match &row.kind {
            RowKind::Folder(folder) => &folder.name,
            RowKind::Worktree(worktree) => &worktree.name,
        };
        let body = div().id(SharedString::from(element_id.clone()));
        let mut body = self
            .draggable(body, &row.key, shown_name, cx)
            .role(Role::TreeItem)
            .aria_label(name)
            .aria_level(row.level + 1)
            .aria_selected(state.selected)
            .when(focused, |d| d.aria_active_descendant())
            .when_some(open, |d, open| d.aria_expanded(open))
            .relative()
            .w_full()
            .h(px(zoom.scaled(ROW_HEIGHT)))
            .flex()
            .items_center()
            .pl(px(INDENT_BASE + row.level as f32 * INDENT_STEP))
            .pr(px(PADDING_RIGHT))
            .whitespace_nowrap()
            .font(ui_font(ROW_WEIGHT))
            .text_size(px(zoom.scaled(ROW_TEXT_SIZE)))
            .text_color(if ancestor || self.stale {
                theme::MUTED
            } else {
                state.label()
            })
            .when_some(state.fill(), |d, fill| d.bg(fill));
        body = match &row.kind {
            RowKind::Folder(folder) => {
                let inside = (!folder.open).then(|| self.status.inside(&key));
                let waits = inside.and_then(|inside| waits_inside(&key, inside, zoom, cx));
                let tip = folder.tooltip.clone();
                body.children(folder_cells(&key, folder, row, &marks))
                    .children(waits.map(|waits| waits.when(acts, |d| d.invisible())))
                    .tooltip(move |_, cx| tooltip(&tip, cx))
            }
            RowKind::Worktree(worktree) => {
                let tip = worktree.tooltip.clone();
                let glyph = self
                    .status
                    .glyph(&key)
                    .zip(self.status.tooltip(&key))
                    .map(|(state, tip)| {
                        let id = format!("panel.tree.row.glyph:{key}");
                        ui_id(
                            status::glyph(state, SharedString::from(id.clone()), cx)
                                .tooltip(move |_, cx| note_tooltip(tip.clone(), cx)),
                            id,
                        )
                        .into_any_element()
                    });
                // The list is laid out before its rows: this frame's width.
                let width = f32::from(self.scroll.0.borrow().base_handle.bounds().size.width);
                let before = INDENT_BASE + row.level as f32 * INDENT_STEP + LEAD + LEAD_MARGIN;
                let room = width - before - PADDING_RIGHT;
                body.children(worktree_cells(
                    &key,
                    worktree,
                    glyph,
                    &marks,
                    (room, acts),
                    window,
                    zoom,
                ))
                .tooltip(move |_, cx| tooltip(&tip, cx))
            }
        };
        let (click, pressed) = (row.key.clone(), element_id.clone());
        let menu = row.key.clone();
        let hover = row.key.clone();
        let body = body
            .child(self.actions(&key, &row.key, state, cx))
            .children(menu::stand(&element_id, cx))
            .when_some(state.outline(), |d, ink| d.child(outline(ink, window)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if press::means(&pressed, event.click_count(), cx) {
                    this.clicked(&click, window, cx);
                }
            }))
            // A right-click opens the `⋯` menu, as on any desktop list.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| this.row_action(&menu, true, cx)),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if this.tree.hover(&hover, *hovered) {
                    cx.notify();
                }
            }));
        ui_focus_id(body, element_id, focused).into_any_element()
    }

    /// R2's row actions, right-aligned over the row's end on its own fill, `bg` on a cursor row without one (they
    /// cover the counters while shown):
    /// `+` then `⋯`, `muted` `icon_small` glyphs in `lead` squares `lead_margin` apart. Each glyph's click target
    /// is the full row height and reaches half way into the margin between them; the `⋯` target runs on through
    /// `padding_right` to the row's end (30 px), so the targets tile the strip and no click on it folds the row.
    /// They have no hover state of their own: moving within a row repaints nothing (AC-PERF-08). The targets are laid
    /// out on every row, drawn or not, so a click there acts by where it lands, not by a hover an earlier pointer move
    /// left: a first click with no move before it (the window just activated, a menu just closed over the row) opens
    /// the menu too. A folder project has no `+`: there are no worktrees to make.
    fn actions(&self, ui_key: &str, key: &RowKey, state: RowState, cx: &mut Context<Self>) -> AnyElement {
        let shown = state.hovered || state.cursor;
        let half = LEAD_MARGIN / 2.0;
        let button = |part: &str, tip: String, c: Icon, more: bool, cx: &mut Context<Self>| {
            let key = key.clone();
            let hit = format!("panel.tree.row.actions.{part}.hit:{ui_key}");
            let pressed = hit.clone();
            let target = div()
                .id(SharedString::from(hit.clone()))
                .role(Role::Button)
                .aria_label(a11y::Name::of(&tip).label.to_owned())
                .tooltip(move |_, cx| tooltip(&tip, cx))
                .h_full()
                .pl(px(if more { half } else { LEAD_MARGIN }))
                .pr(px(if more { PADDING_RIGHT } else { half }))
                .flex_none()
                .flex()
                .items_center()
                .child({
                    let square = div().w(px(LEAD)).h(px(LEAD));
                    if shown {
                        let glyph = square.flex().items_center().justify_center().child(icons::icon(
                            c,
                            ICON_SMALL,
                            theme::MUTED,
                        ));
                        ui_id(glyph, format!("panel.tree.row.actions.{part}:{ui_key}")).into_any_element()
                    } else {
                        square.into_any_element()
                    }
                })
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if press::means(&pressed, event.click_count(), cx) {
                        this.row_action(&key, more, cx);
                    }
                }));
            if shown {
                ui_id(target, hit).into_any_element()
            } else {
                target.into_any_element()
            }
        };
        let worktrees = self.tree.has_worktrees(key);
        let add = worktrees.then(|| {
            let tip = a11y::tooltip(ADD_WORKTREE, self.keymap.chord_for(WORKTREE_CREATE));
            button("add", tip, Icon::Add, false, cx)
        });
        let more = button("more", MORE.to_owned(), Icon::More, true, cx);
        let strip = div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .flex()
            .when(shown, |d| d.bg(state.fill().unwrap_or(theme::BG)))
            .children(add)
            .child(more);
        if shown {
            ui_id(strip, format!("panel.tree.row.actions:{ui_key}")).into_any_element()
        } else {
            strip.into_any_element()
        }
    }

    /// R16: the reason as one muted line and the one text action, in the order f3-empty draws them.
    fn empty(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.add_focus.is_focused(window) && window.last_input_was_keyboard();
        let state = RowState {
            cursor: focused,
            ..RowState::default()
        };
        let line = ui_id(
            div()
                .h(px(zoom.scaled(ROW_HEIGHT)))
                .px(px(SIDE_PADDING))
                .flex_none()
                .flex()
                .items_center()
                .text_color(theme::MUTED)
                .child(EMPTY_LINE),
            "panel.tree.empty",
        );
        let action = div()
            .id("panel.tree.add_project")
            .role(Role::Button)
            .aria_label(EMPTY_ACTION)
            .track_focus(&self.add_focus)
            .h(px(zoom.scaled(ROW_HEIGHT)))
            .px(px(SIDE_PADDING))
            .flex_none()
            .relative()
            .flex()
            .items_center()
            .text_color(theme::FG)
            .hover(|s| s.bg(theme::FILL_HOVER))
            .child(EMPTY_ACTION)
            .when_some(state.outline(), |d, ink| d.child(outline(ink, window)))
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    cx.emit(ProjectsEvent::AddRequested);
                }
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                let stroke = &event.keystroke;
                if a11y::activates(&stroke.key, !stroke.modifiers.modified()) {
                    cx.stop_propagation();
                    cx.emit(ProjectsEvent::AddRequested);
                }
            }));
        div().flex().flex_col().child(line).child(ui_focus_id(
            action,
            "panel.tree.add_project",
            self.add_focus.is_focused(window),
        ))
    }
}

/// The R3 keyboard cursor: a [`theme::FOCUS_OUTLINE`] px inset outline in `ink` over its parent (`relative`).
fn outline(ink: Color, window: &Window) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border(theme::hairline(window))
        .border_color(ink)
}

impl Render for ProjectsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        // Tab entered the tree with its cursor on no visible row: the cursor goes where `sidebar.focus` puts it.
        if self.focus.is_focused(window) && self.tree.cursor_index().is_none() {
            self.tree.focus();
        }
        let mut tree = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(self.tree.count().is_some(), |d| d.children(self.attention.clone()))
            .child(self.header(zoom, cx))
            .when(self.filter_shown(window, cx), |d| d.child(self.filter.clone()));
        if self.tree.count().is_none() {
            tree = tree.child(self.empty(zoom, window, cx));
        } else if self.tree.rows().is_empty() && !self.tree.query().is_empty() {
            tree = tree.child(ui_id(
                div()
                    .h(px(zoom.scaled(ROW_HEIGHT)))
                    .px(px(SIDE_PADDING))
                    .flex_none()
                    .flex()
                    .items_center()
                    .text_color(theme::MUTED)
                    .child(NO_MATCHES),
                "panel.tree.no_matches",
            ));
        } else {
            let landing = self.landing_line(window, cx);
            let list = uniform_list("panel.tree.list", self.tree.rows().len(), cx.processor(Self::rows))
                .with_decoration(name_on_top::NameOnTop(cx.entity()))
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0();
            tree = tree.child(ui_id(
                Self::drop_target(div().id("panel.tree.list"), cx)
                    .role(Role::Tree)
                    .aria_label("Projects")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list)
                    .children(landing)
                    // Muted rows are weak enough.
                    .when(self.frozen && !self.stale, |d| d.child(theme::dim()))
                    .child(scrollbar("panel.tree.scrollbar", &self.scroll.0.borrow().base_handle)),
                "panel.tree.list",
            ));
        }
        ui_id(tree, "panel.tree")
    }
}
