//! The PROJECTS tree (M2.U1; R1–R3, R8, R9, R16; `layout-c3.html` c3-main, c3-keyboard; `flows-v3.html` f3-empty).
//!
//! [`ProjectsView`] paints a [`Tree`] as the panel body: the `Projects` header with its count, then one
//! `metrics.row_height` row per visible project, group and worktree in a `uniform_list`, or the empty state (one
//! muted line and the `Add project…` text action, R16). A row is indented `indent_base + level × indent_step`;
//! projects and groups read chevron · icon · name, worktrees glyph slot · name · branch (aliased only) · counters
//! (AC-TREE-02, AC-TREE-04). The current worktree is filled `fill_selected` with its name `fg_strong` (R1), hover
//! fills `fill_hover` (R2), and the keyboard cursor is a 1 px inset `muted` outline drawn only while the tree has
//! keyboard focus from the keyboard (R3); no bars, no tinted blocks. The hovered row shows its actions right-aligned
//! over its end (`+` new worktree in its project, `⋯` its palette actions; R2, AC-TREE-11/12), and the header its
//! `+` (Add project) while hovered or keyboard-focused (R9, AC-PANEL-16). Text sizes and row heights follow the UI zoom
//! ([`UiZoom`]); widths, indents and icons do not. It emits [`ProjectsEvent`]s; the root view decides what they
//! do. What a key or click does to the tree is decided in `vm/tree.rs`. A tree drawn from an environment's cached
//! snapshot (M2.D2) is stale until its core answers: every row's text is `muted` (AC-STATE-25).

use std::ops::Range;

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, UniformListScrollHandle, Window, div, img,
    prelude::FluentBuilder as _, px, uniform_list,
};

use crate::{
    ui::{
        actions::chord_from_keystroke,
        fonts::{mono_font, ui_font},
        panel_search::{PanelSearch, SearchEvent},
        root::UiZoom,
        status::{self, Spinner},
        tabs::{note_tooltip, tooltip},
        test_ids::ui_id,
        theme::{self, Color, RowState},
    },
    vm::{
        filter::Marks,
        keymap::{self, Focus, Keymap, Route},
        metrics::ZoomStep,
        status::TreeStatus,
        tabs::{ADD_GLYPH, TabStatus},
        tree::{Folder, IconDraw, Outcome, Reorder, Row, RowKey, RowKind, Tree, WorktreeRow, icon_draw, tint},
    },
};
use zookeepr_proto::model::{ProjectView, Worktree};

/// `metrics.row_height`.
const ROW_HEIGHT: f32 = 24.0;
/// `metrics.panel_side_padding`.
const SIDE_PADDING: f32 = 12.0;
/// `metrics.panel.section_header_height` and `section_header_gap`; the header sits `filter_margin_bottom` below
/// the head until the filter row arrives (M2.U4), as f3-empty draws it.
const HEADER_HEIGHT: f32 = 24.0;
const HEADER_GAP: f32 = 4.0;
const HEADER_MARGIN_TOP: f32 = 8.0;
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
/// `limits.custom_icon_px`: an image icon, untinted (AC-TREE-09).
const CUSTOM_ICON: f32 = 16.0;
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
/// `copy.no_matches` (AC-PANEL-12).
pub const NO_MATCHES: &str = "No matches";
/// `type.roles.section_count` weight: a collapsed project's blocked count (AC-TREE-21).
const COUNT_WEIGHT: u16 = 500;
/// `type.roles.match`: matched characters (R4).
const MATCH_WEIGHT: f32 = 600.0;
/// `type.roles.ancestor`: a filtered row shown only for its matches (AC-PANEL-08).
const ANCESTOR_WEIGHT: u16 = 400;
/// The action that focuses the filter; its chord goes in the filter's tooltip (`copy.tooltip_filter`).
const PANEL_SEARCH: &str = "panel.search";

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
    /// A row's `⋯`: the palette of this row's actions; the row has the cursor, so they act on it (AC-TREE-12).
    Actions(RowKey),
}

pub struct ProjectsView {
    tree: Tree,
    /// The tree's keyboard focus (one stop; the cursor moves inside it).
    focus: FocusHandle,
    add_focus: FocusHandle,
    /// The header's `+` (Add project): a tab stop, drawn while it has keyboard focus or the header is hovered.
    header_add: FocusHandle,
    header_hovered: bool,
    scroll: UniformListScrollHandle,
    /// Which chords are global and so pass the focused tree by (D29).
    keymap: Keymap,
    /// The panel filter (M2.U4), above the tree while there are projects.
    search: Entity<PanelSearch>,
    /// The rows come from a cached snapshot, not (yet) from the core.
    stale: bool,
    /// Worktree glyphs and collapsed-project counts (M3.U3).
    status: TreeStatus,
}

impl EventEmitter<ProjectsEvent> for ProjectsView {}

impl ProjectsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(PanelSearch::new);
        cx.subscribe(&search, |this, _, event: &SearchEvent, cx| match event {
            SearchEvent::Changed(query) => {
                this.tree.set_query(query);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            SearchEvent::Leave => cx.emit(ProjectsEvent::Leave),
        })
        .detach();
        // The working arc turns with the spinner (M3.U10).
        cx.observe_global::<Spinner>(|this, cx| {
            if this.status.shows(TabStatus::Working) {
                cx.notify();
            }
        })
        .detach();
        let keymap = Keymap::defaults();
        let chord = keymap.chord_for(PANEL_SEARCH).map(|c| c.to_string());
        search.update(cx, |s, _| s.set_chord(chord));
        Self {
            tree: Tree::default(),
            focus: cx.focus_handle().tab_stop(true),
            add_focus: cx.focus_handle().tab_stop(true),
            header_add: cx.focus_handle().tab_stop(true),
            header_hovered: false,
            scroll: UniformListScrollHandle::new(),
            keymap,
            search,
            stale: false,
            status: TreeStatus::default(),
        }
    }

    /// The agents' status marks: worktree glyphs and blocked counts of collapsed projects.
    pub fn set_status(&mut self, status: TreeStatus, cx: &mut Context<Self>) {
        if self.status != status {
            self.status = status;
            cx.notify();
        }
    }

    /// Whether the rows come from a cached snapshot (drawn `muted`) rather than from the core.
    pub fn set_stale(&mut self, stale: bool, cx: &mut Context<Self>) {
        if self.stale != stale {
            self.stale = stale;
            cx.notify();
        }
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// `panel.search` (`Ctrl+Shift+F`, AC-PANEL-06): keyboard focus in the filter, when it is shown.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree.count().is_some() {
            window.focus(&self.search.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Whether the filter has keyboard focus.
    pub fn search_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.search.focus_handle(cx).is_focused(window)
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        let chord = keymap.chord_for(PANEL_SEARCH).map(|c| c.to_string());
        self.search.update(cx, |s, _| s.set_chord(chord));
        self.keymap = keymap;
    }

    /// Restores the folded projects and groups (`ui.json` `collapsed_projects`).
    pub fn set_collapsed(&mut self, keys: &[String], cx: &mut Context<Self>) {
        self.tree.set_collapsed(keys.iter().map(String::as_str));
        cx.notify();
    }

    /// Replaces the data; a current worktree that moved because its worktree went away is announced.
    pub fn refresh(&mut self, projects: &[ProjectView], worktrees: &[Worktree], cx: &mut Context<Self>) {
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
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Gives keyboard focus back to the tree with its cursor where it was (an overlay it opened closed, AC-KEY-07).
    pub fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether the tree has keyboard focus.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The palette's `project.move_up/down` (`project`) or `worktree.move_up/down`: the reorder for the cursor row
    /// of that kind, else for the current worktree or its project; `None` past the first or last sibling.
    pub fn move_request(&self, project: bool, down: bool) -> Option<Reorder> {
        match self.tree.reorder(&self.tree.move_target(project)?, down) {
            Outcome::Reorder(reorder) => Some(reorder),
            _ => None,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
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
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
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

    /// A row action's click: `+` asks for a worktree in the row's project, `⋯` puts the cursor on the row (where
    /// its actions act) and asks for its palette. The row's own click does not run.
    fn row_action(&mut self, key: &RowKey, more: bool, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if more {
            self.tree.set_cursor(key);
            cx.emit(ProjectsEvent::Actions(key.clone()));
        } else if let Some(project) = self.tree.project_of(key) {
            cx.emit(ProjectsEvent::NewWorktree(project.to_owned()));
        }
    }

    /// The `Projects` header: the title, once there are projects their count, and its `+` (Add project), drawn
    /// only while the header is hovered or the `+` has keyboard focus (it stays laid out, so it stays a tab stop).
    /// Below the filter it needs no margin of its own (the filter's `filter_margin_bottom` is the gap); without it,
    /// it keeps that gap itself.
    fn header(&self, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let margin_top = if self.tree.count().is_some() {
            0.0
        } else {
            HEADER_MARGIN_TOP
        };
        let count = self
            .tree
            .count()
            .map(|n| ui_id(div().child(n.to_string()), "panel.tree.header.count"));
        let focused = self.header_add.is_focused(window) && window.last_input_was_keyboard();
        let add = div()
            .id("panel.tree.header.add")
            .track_focus(&self.header_add)
            .ml_auto()
            .relative()
            .w(px(LEAD))
            .h(px(LEAD))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .opacity(if focused || self.header_hovered { 1.0 } else { 0.0 })
            .child(glyph(ADD_GLYPH, ICON_SMALL, theme::MUTED))
            .when(focused, |d| d.child(outline(theme::MUTED)))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ProjectsEvent::AddRequested)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                let stroke = &event.keystroke;
                if stroke.key == "enter" && !stroke.modifiers.modified() {
                    cx.stop_propagation();
                    cx.emit(ProjectsEvent::AddRequested);
                }
            }));
        ui_id(
            div()
                .id("panel.tree.header")
                .h(px(zoom.scaled(HEADER_HEIGHT)))
                .mt(px(zoom.scaled(margin_top)))
                .px(px(SIDE_PADDING))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(HEADER_GAP))
                .font(ui_font(HEADER_WEIGHT))
                .text_size(px(zoom.scaled(HEADER_SIZE)))
                .text_color(theme::MUTED)
                .child(HEADER_TITLE)
                .children(count)
                .child(ui_id(add, "panel.tree.header.add"))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if this.header_hovered != *hovered {
                        this.header_hovered = *hovered;
                        cx.notify();
                    }
                })),
            "panel.tree.header",
        )
    }

    fn rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let zoom = UiZoom::get(cx);
        let cursor = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let cursor = self.tree.cursor().filter(|_| cursor).cloned();
        let this = &*self;
        let start = range.start;
        this.tree
            .rows()
            .get(range)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let selected = matches!(&row.key, RowKey::Worktree(id) if this.tree.selected_id() == Some(id.as_str()));
                let state = RowState {
                    selected,
                    hovered: this.tree.hovered() == Some(&row.key),
                    cursor: cursor.as_ref() == Some(&row.key),
                };
                let marks = this.tree.marks().get(start + i);
                this.row(row, state, marks, zoom, cx)
            })
            .collect()
    }

    fn row(
        &self,
        row: &Row,
        state: RowState,
        marks: Option<&Marks>,
        zoom: ZoomStep,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ancestor = marks.is_some_and(|m| m.ancestor);
        let marks = marks.cloned().unwrap_or_default();
        let key = row.key.ui_key();
        let element_id = format!("panel.tree.row:{key}");
        let mut body = div()
            .id(SharedString::from(element_id.clone()))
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
                let count = match &row.key {
                    RowKey::Project(id) if !folder.open => self.status.project_count(id),
                    _ => None,
                };
                body.children(folder_cells(&key, folder, row, &marks))
                    .children(count.map(|count| project_count(&key, count, zoom)))
            }
            RowKind::Worktree(worktree) => {
                let tip = worktree.tooltip.clone();
                let glyph = self.status.glyph(&key).zip(self.status.tooltip(&key)).map(|(state, tip)| {
                    let id = format!("panel.tree.row.glyph:{key}");
                    ui_id(
                        status::glyph(state, cx)
                            .id(SharedString::from(id.clone()))
                            .tooltip(move |_, cx| note_tooltip(tip.clone(), cx)),
                        id,
                    )
                    .into_any_element()
                });
                body.children(worktree_cells(&key, worktree, glyph, &marks, zoom))
                    .tooltip(move |_, cx| tooltip(&tip, cx))
            }
        };
        let click = row.key.clone();
        let hover = row.key.clone();
        let body = body
            .when(state.hovered, |d| d.child(self.actions(&key, &row.key, state, cx)))
            .when_some(state.outline(), |d, ink| d.child(outline(ink)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.clicked(&click, window, cx)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if this.tree.hover(&hover, *hovered) {
                    cx.notify();
                }
            }));
        ui_id(body, element_id).into_any_element()
    }

    /// R2's row actions, right-aligned over the row's end on its own fill (they cover the counters while shown):
    /// `+` then `⋯`, `muted` `icon_small` glyphs in `lead` squares `lead_margin` apart.
    fn actions(&self, ui_key: &str, key: &RowKey, state: RowState, cx: &mut Context<Self>) -> impl IntoElement {
        let button = |id: String, c: char, more: bool, cx: &mut Context<Self>| {
            let key = key.clone();
            ui_id(
                div()
                    .id(SharedString::from(id.clone()))
                    .w(px(LEAD))
                    .h(px(LEAD))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(c, ICON_SMALL, theme::MUTED))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.row_action(&key, more, cx))),
                id,
            )
        };
        let add = button(format!("panel.tree.row.actions.add:{ui_key}"), ADD_GLYPH, false, cx);
        let more = button(
            format!("panel.tree.row.actions.more:{ui_key}"),
            theme::MORE_ICON,
            true,
            cx,
        );
        ui_id(
            div()
                .absolute()
                .top_0()
                .right_0()
                .h_full()
                .pl(px(LEAD_MARGIN))
                .pr(px(PADDING_RIGHT))
                .flex()
                .items_center()
                .gap(px(LEAD_MARGIN))
                .when_some(state.fill(), |d, fill| d.bg(fill))
                .child(add)
                .child(more),
            format!("panel.tree.row.actions:{ui_key}"),
        )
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
            .when_some(state.outline(), |d, ink| d.child(outline(ink)))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ProjectsEvent::AddRequested)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                let stroke = &event.keystroke;
                if stroke.key == "enter" && !stroke.modifiers.modified() {
                    cx.stop_propagation();
                    cx.emit(ProjectsEvent::AddRequested);
                }
            }));
        div()
            .flex()
            .flex_col()
            .child(line)
            .child(ui_id(action, "panel.tree.add_project"))
    }
}

/// The R3 keyboard cursor: a [`theme::FOCUS_OUTLINE`] px inset outline in `ink` over its parent (`relative`).
fn outline(ink: Color) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border(px(theme::FOCUS_OUTLINE))
        .border_color(ink)
}

/// The lead slot: `metrics.tree.lead` square with `lead_margin` after it; a chevron, or (M3) a status glyph.
fn lead(key: &str, content: Option<AnyElement>) -> impl IntoElement {
    ui_id(
        div()
            .w(px(LEAD))
            .h(px(LEAD))
            .mr(px(LEAD_MARGIN))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .children(content),
        format!("panel.tree.row.lead:{key}"),
    )
}

/// One Symbols Nerd Font glyph at `size` px in `color`.
fn glyph(c: char, size: f32, color: Color) -> impl IntoElement {
    div()
        .font(ui_font(400))
        .text_size(px(size))
        .line_height(px(size))
        .text_color(color)
        .child(c.to_string())
}

/// `text` with its filter match (R4, AC-PANEL-08): `fg_strong` at `type.roles.match` weight, no background.
fn matched(text: &str, range: Option<&Range<usize>>) -> StyledText {
    let highlight = HighlightStyle {
        color: Some(theme::FG_STRONG.into()),
        font_weight: Some(FontWeight(MATCH_WEIGHT)),
        ..Default::default()
    };
    let range = range.filter(|r| text.get((*r).clone()).is_some()).cloned();
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(range.map(|r| (r, highlight)))
}

/// The name cell: shrinks and ellipsizes after the branch has given way (AC-TREE-06).
fn name_cell(key: &str, name: &str, weight: u16, highlight: Option<&Range<usize>>) -> impl IntoElement {
    ui_id(
        div()
            .flex_shrink(1.0)
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .font(ui_font(weight))
            .child(matched(name, highlight)),
        format!("panel.tree.row.name:{key}"),
    )
}

/// chevron · icon · name (AC-TREE-02): the chevron `icon_small` `muted`; the icon in its `icon_box`, tinted by the
/// colour when it is a glyph (AC-TREE-08), the default folder `muted` (AC-TREE-07), an image untinted.
fn folder_cells(key: &str, folder: &Folder, row: &Row, marks: &Marks) -> Vec<AnyElement> {
    let chevron = if folder.open {
        theme::CHEVRON_DOWN
    } else {
        theme::CHEVRON_RIGHT
    };
    let ink = tint(folder.color.as_deref(), &theme::SWATCHES).map_or(theme::MUTED, Color::hex);
    let icon = match icon_draw(folder.icon.as_ref(), &theme::CURATED_ICONS) {
        Some(IconDraw::Glyph(c)) => glyph(c, ICON_BOX, ink).into_any_element(),
        Some(IconDraw::Image(path)) => img(std::path::PathBuf::from(path))
            .w(px(CUSTOM_ICON))
            .h(px(CUSTOM_ICON))
            .flex_none()
            .into_any_element(),
        None => glyph(theme::DEFAULT_PROJECT_ICON, ICON_BOX, theme::MUTED).into_any_element(),
    };
    let weight = if marks.ancestor {
        ANCESTOR_WEIGHT
    } else if matches!(row.key, RowKey::Project(_)) {
        PROJECT_WEIGHT
    } else {
        ROW_WEIGHT
    };
    let chevron = ui_id(
        glyph(chevron, ICON_SMALL, theme::MUTED),
        format!("panel.tree.row.chevron:{key}"),
    );
    vec![
        lead(key, Some(chevron.into_any_element())).into_any_element(),
        ui_id(
            div()
                .w(px(ICON_BOX))
                .h(px(ICON_BOX))
                .mr(px(ICON_MARGIN))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
            format!("panel.tree.row.icon:{key}"),
        )
        .into_any_element(),
        name_cell(key, &folder.name, weight, marks.name.as_ref()).into_any_element(),
    ]
}

/// A collapsed project's blocked agents (AC-TREE-21): right-aligned, `type.roles.section_count` metrics in
/// `status.blocked.color`, no plate.
fn project_count(key: &str, count: String, zoom: ZoomStep) -> AnyElement {
    ui_id(
        div()
            .ml_auto()
            .pl(px(COUNTERS_PADDING))
            .flex_none()
            .font(ui_font(COUNT_WEIGHT))
            .text_size(px(zoom.scaled(HEADER_SIZE)))
            .text_color(theme::BLOCKED.color)
            .child(count),
        format!("panel.tree.row.count:{key}"),
    )
    .into_any_element()
}

/// glyph slot · name · branch · counters (AC-TREE-04, AC-TREE-05): a worktree without an agent leaves its slot
/// empty (D27); the branch shows only for an aliased worktree; the counters only when non-zero, right-aligned.
fn worktree_cells(
    key: &str,
    worktree: &WorktreeRow,
    glyph: Option<AnyElement>,
    marks: &Marks,
    zoom: ZoomStep,
) -> Vec<AnyElement> {
    let mono = |d: gpui::Div| {
        d.font(mono_font(false))
            .text_size(px(zoom.scaled(MONO_SIZE)))
            .text_color(theme::MUTED)
    };
    let branch = worktree.branch.as_ref().map(|branch| {
        ui_id(
            mono(div())
                .ml(px(BRANCH_MARGIN))
                .flex_shrink(BRANCH_SHRINK)
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(matched(branch, marks.branch.as_ref())),
            format!("panel.tree.row.branch:{key}"),
        )
        .into_any_element()
    });
    let counters = (!worktree.counters.is_empty()).then(|| {
        ui_id(
            mono(div())
                .ml_auto()
                .pl(px(COUNTERS_PADDING))
                .flex_none()
                .child(worktree.counters.clone()),
            format!("panel.tree.row.git:{key}"),
        )
        .into_any_element()
    });
    let mut cells = vec![
        lead(key, glyph).into_any_element(),
        name_cell(key, &worktree.name, ROW_WEIGHT, marks.name.as_ref()).into_any_element(),
    ];
    cells.extend(branch);
    cells.extend(counters);
    cells
}

impl Render for ProjectsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let mut tree = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(self.tree.count().is_some(), |d| d.child(self.search.clone()))
            .child(self.header(zoom, window, cx));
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
            let list = uniform_list("panel.tree.list", self.tree.rows().len(), cx.processor(Self::rows))
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0();
            tree = tree.child(ui_id(
                div()
                    .id("panel.tree.list")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key_down))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list),
                "panel.tree.list",
            ));
        }
        ui_id(tree, "panel.tree")
    }
}
