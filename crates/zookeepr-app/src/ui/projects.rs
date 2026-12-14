//! The minimal project list (M1.U22; R1, R8, R9, R16; `layout-c3.html`, `flows-v3.html` f3-empty) and the palette
//! text step ("Add project" path, "Rename tab" name).
//!
//! [`ProjectsView`] paints a [`ProjectList`] as the panel body: the `Projects` header with its count, one 24 px row
//! per project with the current one filled (R1), or the empty state (one muted line and the `Add project…` text
//! action, R16). Text sizes and row heights follow the UI zoom ([`UiZoom`]); widths and icons do not. It emits
//! [`ProjectsEvent`]s; the root view decides what they do. [`TextPrompt`] is the one-line text step overlay in the
//! palette's geometry; it emits [`PromptEvent`]s. Which project is selected and what a key does in the prompt are
//! decided in `vm/projects.rs`.

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, font, prelude::FluentBuilder as _, px,
};

use crate::{
    font_files,
    ui::{
        fonts::ui_font,
        root::UiZoom,
        test_ids::ui_id,
        text_input::{TextInput, TextInputEvent, TextInputStyle},
        theme::{self, RowState},
    },
    vm::{
        keymap::PaletteKey,
        metrics::ZoomStep,
        projects::{PathPrompt, ProjectList, ProjectRow, ProjectsSource, PromptOutcome},
    },
};

/// `metrics.row_height`.
const ROW_HEIGHT: f32 = 24.0;
/// `metrics.panel_side_padding`.
const SIDE_PADDING: f32 = 12.0;
/// `metrics.panel.section_header_height` and `section_header_gap`; the header sits `filter_margin_bottom` below
/// the head until the filter row arrives (M2.U7), as f3-empty draws it.
const HEADER_HEIGHT: f32 = 24.0;
const HEADER_GAP: f32 = 4.0;
const HEADER_MARGIN_TOP: f32 = 8.0;
/// `type.roles.section_header` size, `type.weight_emphasis` is 600; the header weight is 500.
const HEADER_SIZE: f32 = 12.0;
const HEADER_WEIGHT: u16 = 500;
/// `metrics.icon_box` and `metrics.tree.project_icon_margin`.
const ICON_BOX: f32 = 14.0;
const ICON_MARGIN: f32 = 8.0;
/// `ui-spec [icons.project] default_project_icon = "folder"` (md-folder).
const FOLDER_GLYPH: char = '\u{f0256}';
/// `copy.section_projects`, `copy.empty_projects`, `copy.empty_projects_action`.
pub const HEADER_TITLE: &str = "Projects";
pub const EMPTY_LINE: &str = "No projects added.";
pub const EMPTY_ACTION: &str = "Add project…";
/// The prompt's step path, by symmetry with `copy.palette_new_worktree_path` (`New worktree ›`).
pub const PROMPT_PATH: &str = "Add project ›";

/// What the list asks of the root view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsEvent {
    /// The user selected the project with this id (the selection changed).
    Selected(String),
    /// `Add project…` was activated (click or Enter): open the path prompt.
    AddRequested,
}

pub struct ProjectsView {
    list: ProjectList,
    add_focus: FocusHandle,
}

impl EventEmitter<ProjectsEvent> for ProjectsView {}

impl ProjectsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            list: ProjectList::default(),
            add_focus: cx.focus_handle().tab_stop(true),
        }
    }

    pub fn list(&self) -> &ProjectList {
        &self.list
    }

    /// Replaces the rows from `source`; a selection that moved because its project went away is announced.
    pub fn refresh(&mut self, source: &dyn ProjectsSource, cx: &mut Context<Self>) {
        if self.list.refresh(source)
            && let Some(id) = self.list.selected_id()
        {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
        }
        cx.notify();
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.list.select(id) {
            cx.emit(ProjectsEvent::Selected(id.to_owned()));
            cx.notify();
        }
    }

    /// The `Projects` header: the title and, once there are projects, their count.
    fn header(&self, zoom: ZoomStep) -> impl IntoElement {
        let count = self
            .list
            .count()
            .map(|n| ui_id(div().child(n.to_string()), "panel.tree.header.count"));
        ui_id(
            div()
                .h(px(zoom.scaled(HEADER_HEIGHT)))
                .mt(px(zoom.scaled(HEADER_MARGIN_TOP)))
                .px(px(SIDE_PADDING))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(HEADER_GAP))
                .font(ui_font(HEADER_WEIGHT))
                .text_size(px(zoom.scaled(HEADER_SIZE)))
                .text_color(theme::MUTED)
                .child(HEADER_TITLE)
                .children(count),
            "panel.tree.header",
        )
    }

    fn row(&self, row: &ProjectRow, zoom: ZoomStep, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.list.selected_id() == Some(row.id.as_str());
        let state = RowState {
            selected,
            ..RowState::default()
        };
        let id = row.id.clone();
        let element_id = format!("panel.tree.row:{id}");
        let body = div()
            .id(SharedString::from(element_id.clone()))
            .h(px(zoom.scaled(ROW_HEIGHT)))
            .flex_none()
            .px(px(SIDE_PADDING))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .when_some(state.fill(), |d, fill| d.bg(fill))
            .when(!selected, |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
            .child(ui_id(
                div()
                    .w(px(ICON_BOX))
                    .h(px(ICON_BOX))
                    .mr(px(ICON_MARGIN))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font(ui_font(400))
                    .text_size(px(ICON_BOX))
                    .line_height(px(ICON_BOX))
                    .text_color(theme::MUTED)
                    .child(FOLDER_GLYPH.to_string()),
                format!("panel.tree.row.icon:{}", row.id),
            ))
            .child(ui_id(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .font(ui_font(HEADER_WEIGHT))
                    .text_color(state.label())
                    .child(row.name.clone()),
                format!("panel.tree.row.name:{}", row.id),
            ))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(&id, cx)));
        ui_id(body, element_id)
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
            .when_some(state.outline(), |d, outline| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .border(px(theme::FOCUS_OUTLINE))
                        .border_color(outline),
                )
            })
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

impl Render for ProjectsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let mut tree = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.header(zoom));
        if self.list.rows().is_empty() {
            tree = tree.child(self.empty(zoom, window, cx));
        } else {
            for row in self.list.rows() {
                tree = tree.child(self.row(row, zoom, cx));
            }
        }
        ui_id(tree, "panel.tree")
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The add-project path prompt

/// `metrics.palette.*` (the prompt is a palette step): width, top offset, query row, path margin.
const PROMPT_WIDTH: f32 = 560.0;
const PROMPT_TOP: f32 = 64.0;
const QUERY_HEIGHT: f32 = 36.0;
const QUERY_PADDING_X: f32 = 12.0;
const PATH_MARGIN: f32 = 8.0;
const ROW_PADDING_X: f32 = 12.0;
const LIST_PADDING_Y: f32 = 4.0;
const PROMPT_ROW_HEIGHT: f32 = 28.0;
/// `type.roles.palette_query` / `palette_path`, and `type.roles.row`.
const QUERY_SIZE: f32 = 15.0;
const QUERY_LINE: f32 = 20.0;
const ROW_SIZE: f32 = 13.0;

/// What the prompt asks of the root view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptEvent {
    /// Enter on a non-empty text, trimmed (the `project.add` path, the tab's new name).
    Submit(String),
    /// Escape: close and return focus to the invoker.
    Cancel,
}

/// A palette text step: the step `path` before a one-line field.
pub struct TextPrompt {
    prompt: PathPrompt,
    path: &'static str,
    input: Entity<TextInput>,
}

impl EventEmitter<PromptEvent> for TextPrompt {}

impl TextPrompt {
    /// The step `path` ([`PROMPT_PATH`], `Rename tab ›`) over `prompt`'s text and refusal; `select` selects that
    /// text, so typing replaces it (a rename's current name). The host focuses [`Focusable::focus_handle`] after
    /// opening.
    pub fn new(
        path: &'static str,
        prompt: PathPrompt,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new("", TextInputStyle::palette(), cx));
        let text = prompt.text().to_owned();
        input.update(cx, |input, cx| {
            input.set_text(&text, window, cx);
            if select {
                input.select_all_text(window, cx);
            }
        });
        cx.subscribe(&input, |this, input, _: &TextInputEvent, cx| {
            this.prompt.set_text(input.read(cx).text());
            cx.notify();
        })
        .detach();
        Self { prompt, path, input }
    }

    pub fn prompt(&self) -> &PathPrompt {
        &self.prompt
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() {
            return;
        }
        let key = match stroke.key.as_str() {
            "enter" => PaletteKey::Enter,
            "escape" => PaletteKey::Escape,
            "up" => PaletteKey::Up,
            "down" => PaletteKey::Down,
            _ => return,
        };
        cx.stop_propagation();
        match self.prompt.handle(key) {
            PromptOutcome::Stay => {}
            PromptOutcome::Close => cx.emit(PromptEvent::Cancel),
            PromptOutcome::Add(path) => cx.emit(PromptEvent::Submit(path)),
        }
    }
}

impl Focusable for TextPrompt {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for TextPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        let query = div()
            .h(px(QUERY_HEIGHT))
            .px(px(QUERY_PADDING_X))
            .flex()
            .items_center()
            .text_size(px(QUERY_SIZE))
            .line_height(px(QUERY_LINE))
            .border_b(px(theme::HAIRLINE))
            .border_color(if focused { theme::FG } else { theme::BG })
            .child(ui_id(
                div()
                    .mr(px(PATH_MARGIN))
                    .flex_none()
                    .text_color(theme::MUTED)
                    .child(self.path),
                "palette.query.path",
            ))
            .child(ui_id(div().flex_1().child(self.input.clone()), "palette.query.input"));

        let error = self.prompt.error().map(|message| {
            ui_id(
                div().py(px(LIST_PADDING_Y)).child(
                    div()
                        .h(px(PROMPT_ROW_HEIGHT))
                        .px(px(ROW_PADDING_X))
                        .flex()
                        .items_center()
                        .text_color(theme::ERROR.color)
                        .child(message.to_owned()),
                ),
                "palette.error",
            )
        });

        let panel = div()
            .w(px(PROMPT_WIDTH))
            .bg(theme::BG)
            .border(px(theme::HAIRLINE))
            .border_color(theme::LINE_STRONG)
            .rounded(px(theme::RADIUS_MAX))
            .font(font(font_files::UI_FAMILY))
            .text_size(px(ROW_SIZE))
            .on_key_down(cx.listener(Self::key_down))
            .child(ui_id(query, "palette.query"))
            .children(error);

        div()
            .absolute()
            .inset_0()
            .child(ui_id(
                div().absolute().inset_0().bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY)),
                "palette.scrim",
            ))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(PROMPT_TOP))
                    .child(ui_id(panel, "palette")),
            )
    }
}
