//! The Agent skills page (M3.U12, D47; `docs/mockups/skills-page.html`): a modal over the dimmed window with one
//! section per environment and, for a connected one, a row for each skill target.
//!
//! Paints a [`Page`] and decides nothing: which stops exist, what Enter on one asks for and how the answers merge
//! are in `vm/skills.rs`. The view emits [`SkillsEvent::Run`] for a click or Enter that asks for a request or for
//! a distro start, and [`SkillsEvent::Close`] for Escape, the close button and the scrim; the root view sends
//! the requests and restores focus to the invoker.

use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use zookeepr_proto::skill::{SkillState, SkillTarget};

use crate::ui::motion::{Slide, open_offset};
use crate::ui::{
    fonts::{mono_font, ui_font},
    test_ids::ui_id,
    theme,
};
use crate::vm::motion::OPEN_SLIDE_MS;
use crate::vm::skills::{
    ABOUT, Body, Command, Page, PageKey, Row, Section, Stop, TITLE, display_path, status_label, target_harnesses,
    target_key, target_label,
};

// `skills-page.html`: `.modal.skills` and its children.
const WIDTH: f32 = 736.0;
const TOP: f32 = 160.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 15.0;
const TITLE_WEIGHT: u16 = 600;
const BODY_SIZE: f32 = 13.0;
const PATH_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const PATH_LINE_HEIGHT: f32 = 16.0;
const SECTION_GAP: f32 = 16.0;
const HEADER_HEIGHT: f32 = 24.0;
const ROW_GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 8.0;
const ICONS_WIDTH: f32 = 50.0;
const STATUS_WIDTH: f32 = 136.0;
const ACTION_WIDTH: f32 = 76.0;
const ACTION_HEIGHT: f32 = 28.0;
const NOTICE_HEIGHT: f32 = 24.0;
const ICON_BOX: f32 = 14.0;
const ICON_GAP: f32 = 4.0;
/// Space kept below the modal.
const BOTTOM_MARGIN: f32 = 24.0;
/// The room the title, the intro and the paddings take above the sections.
const CHROME_HEIGHT: f32 = 2.0 * PADDING + 28.0 + 24.0 + 16.0;
/// Codicon `close`, `check`, `arrow-circle-up`-like `ebff`, `edit`-like `ea73` (skills-page.html `STATUS`).
const CLOSE_GLYPH: char = '\u{ea76}';
const INSTALLED_GLYPH: char = '\u{eab2}';
const UPDATE_GLYPH: char = '\u{ebff}';
const MODIFIED_GLYPH: char = '\u{ea73}';
const LOADING: &str = "Reading skills";

/// What the page tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillsEvent {
    /// A request or a start the host carries out.
    Run(Command),
    Close,
}

pub struct SkillsView {
    page: Page,
    focus: FocusHandle,
    /// The open slide (`motion.open_slide_ms`).
    slide: Option<Slide>,
}

impl SkillsView {
    /// Builds the overlay over `page`; the host focuses [`Focusable::focus_handle`] after opening.
    pub fn new(page: Page, cx: &mut Context<Self>) -> Self {
        Self {
            page,
            focus: cx.focus_handle(),
            slide: None,
        }
    }

    /// The page opened: it slides in.
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slide = Slide::start(OPEN_SLIDE_MS, cx);
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    /// Changes the page (an answer arrived, an environment changed) and repaints.
    pub fn update_page<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Page) -> R) -> R {
        let result = f(&mut self.page);
        cx.notify();
        result
    }

    /// A key from the root dispatcher (see [`PageKey::from_chord`]).
    pub fn handle_key(&mut self, key: PageKey, cx: &mut Context<Self>) {
        match key {
            PageKey::Next => self.page.step(true),
            PageKey::Prev => self.page.step(false),
            PageKey::Activate => {
                if let Some(command) = self.page.activate_focused() {
                    cx.emit(SkillsEvent::Run(command));
                }
            }
            PageKey::Close => cx.emit(SkillsEvent::Close),
        }
        cx.notify();
    }

    /// A click on `stop`: focuses it and runs it.
    fn click(&mut self, stop: &Stop, cx: &mut Context<Self>) {
        self.page.focus_on(stop);
        if let Some(command) = self.page.activate(stop) {
            cx.emit(SkillsEvent::Run(command));
        }
        cx.notify();
    }

    fn focused(&self, stop: &Stop) -> bool {
        self.page.focused().as_ref() == Some(stop)
    }

    fn header(&self, section: &Section) -> impl IntoElement {
        let stopped = matches!(section.body, Body::Stopped(_) | Body::Starting(_));
        ui_id(
            div()
                .h(px(HEADER_HEIGHT))
                .flex()
                .items_center()
                .font(ui_font(500))
                .text_size(px(PATH_SIZE))
                .text_color(if stopped { theme::FAINT } else { theme::MUTED })
                .child(SharedString::from(section.label.clone())),
            format!("skills.env:{}", section.env),
        )
    }

    fn icons(target: SkillTarget) -> impl IntoElement {
        div()
            .w(px(ICONS_WIDTH))
            .flex_none()
            .flex()
            .justify_end()
            .gap(px(ICON_GAP))
            .children(target_harnesses(target).iter().map(|harness| {
                div()
                    .size(px(ICON_BOX))
                    .flex_none()
                    .font(ui_font(400))
                    .text_size(px(ICON_BOX))
                    .line_height(px(ICON_BOX))
                    .text_color(theme::MUTED)
                    .child(harness.glyph().to_string())
            }))
    }

    fn status(env: &str, row: &Row) -> impl IntoElement {
        let (glyph, ink) = match row.state {
            SkillState::NotInstalled => (None, theme::MUTED),
            SkillState::Installed => (Some(INSTALLED_GLYPH), theme::DONE.color),
            SkillState::UpdateAvailable => (Some(UPDATE_GLYPH), theme::BLOCKED.color),
            SkillState::Modified => (Some(MODIFIED_GLYPH), theme::MUTED),
        };
        ui_id(
            div()
                .w(px(STATUS_WIDTH))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(COLUMN_GAP))
                .text_color(if glyph.is_some() { theme::FG } else { theme::MUTED })
                .children(glyph.map(|g| {
                    div()
                        .size(px(ICON_BOX))
                        .flex_none()
                        .font(ui_font(400))
                        .text_size(px(ICON_BOX))
                        .line_height(px(ICON_BOX))
                        .text_color(ink)
                        .child(g.to_string())
                }))
                .child(status_label(row.state)),
            format!("skills.row.status:{env}:{}", target_key(row.target)),
        )
    }

    fn action(&self, env: &str, row: &Row, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(action) = row.action() else {
            return div().w(px(ACTION_WIDTH)).flex_none().into_any_element();
        };
        let stop = Stop::Action {
            env: env.to_owned(),
            target: row.target,
        };
        let focused = self.focused(&stop);
        let id = stop.id();
        ui_id(
            div()
                .id(SharedString::from(id.clone()))
                .w(px(ACTION_WIDTH))
                .h(px(ACTION_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .border(px(theme::HAIRLINE))
                .border_color(if focused { theme::FG_STRONG } else { theme::LINE_STRONG })
                .rounded(px(theme::RADIUS_MAX))
                .text_color(if focused { theme::FG_STRONG } else { theme::FG })
                .when(row.busy, |d| d.text_color(theme::MUTED))
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(action.label())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click(&stop, cx))),
            id,
        )
        .into_any_element()
    }

    fn row(&self, env: &str, home: &str, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let key = target_key(row.target);
        // A row without an action is itself the stop.
        let stop = Stop::Row {
            env: env.to_owned(),
            target: row.target,
        };
        let cursor = row.action().is_none() && self.focused(&stop);
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .line_height(px(LINE_HEIGHT))
                    .text_color(theme::FG)
                    .child(target_label(row.target)),
            )
            .child(
                div()
                    .font(mono_font(false))
                    .text_size(px(PATH_SIZE))
                    .line_height(px(PATH_LINE_HEIGHT))
                    .text_color(theme::MUTED)
                    .truncate()
                    .child(SharedString::from(display_path(&row.path, home))),
            )
            .children(row.error.as_ref().map(|error| {
                ui_id(
                    div()
                        .text_size(px(PATH_SIZE))
                        .line_height(px(PATH_LINE_HEIGHT))
                        .text_color(theme::BLOCKED.color)
                        .child(SharedString::from(error.clone())),
                    format!("skills.row.error:{env}:{key}"),
                )
            }));
        ui_id(
            div()
                .id(SharedString::from(format!("skills.row:{env}:{key}")))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(COLUMN_GAP))
                .py(px(4.0))
                .text_size(px(BODY_SIZE))
                .child(Self::icons(row.target))
                .child(names)
                .child(Self::status(env, row))
                .child(self.action(env, row, cx))
                .when(cursor, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .border(px(theme::FOCUS_OUTLINE))
                            .border_color(theme::MUTED),
                    )
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.page.focus_on(&stop);
                    cx.notify();
                })),
            format!("skills.row:{env}:{key}"),
        )
    }

    /// The line of a section that has no rows: loading, failed, starting, or the stopped distro's start line.
    fn line(&self, section: &Section, cx: &mut Context<Self>) -> gpui::AnyElement {
        let env = &section.env;
        match &section.body {
            Body::Rows(_) => div().into_any_element(),
            Body::Loading => Self::muted_line(format!("skills.loading:{env}"), LOADING.to_owned()),
            Body::Failed(message) => Self::muted_line(format!("skills.failed:{env}"), message.clone()),
            Body::Starting(text) => Self::muted_line(format!("skills.starting:{env}"), text.clone()),
            Body::Stopped(text) => {
                let stop = Stop::Notice { env: env.clone() };
                let cursor = self.focused(&stop);
                let id = stop.id();
                ui_id(
                    div()
                        .id(SharedString::from(id.clone()))
                        .relative()
                        .h(px(NOTICE_HEIGHT))
                        .px(px(COLUMN_GAP))
                        .flex()
                        .items_center()
                        .text_color(theme::FG)
                        .hover(|s| s.bg(theme::FILL_HOVER))
                        .child(SharedString::from(text.clone()))
                        .when(cursor, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                    .border(px(theme::FOCUS_OUTLINE))
                                    .border_color(theme::MUTED),
                            )
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click(&stop, cx))),
                    id,
                )
                .into_any_element()
            }
        }
    }

    fn muted_line(id: String, text: String) -> gpui::AnyElement {
        ui_id(
            div()
                .h(px(NOTICE_HEIGHT))
                .px(px(COLUMN_GAP))
                .flex()
                .items_center()
                .text_color(theme::MUTED)
                .child(SharedString::from(text)),
            id,
        )
        .into_any_element()
    }

    fn section(&self, section: &Section, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<gpui::AnyElement> = match &section.body {
            Body::Rows(rows) => rows
                .iter()
                .map(|row| self.row(&section.env, &section.home, row, cx).into_any_element())
                .collect(),
            _ => vec![self.line(section, cx)],
        };
        div()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(self.header(section))
            .children(rows)
    }
}

impl EventEmitter<SkillsEvent> for SkillsView {}

impl Focusable for SkillsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SkillsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = ui_id(
            div()
                .font(ui_font(TITLE_WEIGHT))
                .text_size(px(TITLE_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG_STRONG)
                .child(TITLE),
            "skills.title",
        );
        let close = ui_id(
            div()
                .id("skills.close")
                .absolute()
                .top(px(14.0))
                .right(px(12.0))
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .font(ui_font(400))
                .text_size(px(12.0))
                .text_color(theme::MUTED)
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(CLOSE_GLYPH.to_string())
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SkillsEvent::Close))),
            "skills.close",
        );
        let about = div()
            .text_size(px(BODY_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::MUTED)
            .child(ABOUT);
        let sections: Vec<gpui::AnyElement> = self
            .page
            .sections()
            .iter()
            .map(|s| self.section(s, cx).into_any_element())
            .collect();
        let room = f32::from(window.viewport_size().height) - TOP - BOTTOM_MARGIN - CHROME_HEIGHT;
        let body = div()
            .id("skills.body")
            .mt(px(PADDING))
            .max_h(px(room.max(HEADER_HEIGHT)))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .children(sections);
        let modal = div()
            .id("skills.page")
            .relative()
            .top(px(-open_offset(self.slide.as_ref(), cx)))
            .w(px(WIDTH))
            .p(px(PADDING))
            .bg(theme::BG)
            .border(px(theme::HAIRLINE))
            .border_color(theme::LINE_STRONG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .text_size(px(BODY_SIZE))
            .text_color(theme::FG)
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(title)
            .child(close)
            .child(about)
            .child(body);
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .child(ui_id(
                div()
                    .id("skills.scrim")
                    .absolute()
                    .inset_0()
                    .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SkillsEvent::Close))),
                "skills.scrim",
            ))
            .child(
                div()
                    .absolute()
                    .top(px(TOP))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .child(ui_id(modal, "skills.page")),
            )
    }
}
