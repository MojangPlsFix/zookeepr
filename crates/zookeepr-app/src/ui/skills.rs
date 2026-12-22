//! The Agents page (M3.U12, D47; `docs/mockups/skills-page.html`): a modal over the dimmed window with one section per
//! environment and, for a connected one, a row for each harness found there; under them `Install all` and what it did.
//!
//! Paints a [`Page`] and decides nothing: which stops exist, what Enter on one asks for and how the answers merge
//! are in `vm/skills.rs`. The view emits [`SkillsEvent::Run`] for a click or Enter that asks for a request or for
//! a distro start, and [`SkillsEvent::Close`] for Escape, the close button and the scrim; the root view sends
//! the requests and restores focus to the invoker.

use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use zookeepr_proto::setup::SetupState;

use crate::icons::Icon;
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::scrollbar::scrollbar;
use crate::ui::tabs;
use crate::ui::theme::Hairlines as _;
use crate::ui::{fonts::ui_font, icons::icon, test_ids::ui_id, theme};
use crate::vm::setup::{INSTALL_ALL, RUNNING};
use crate::vm::skills::{ABOUT, Body, Command, NONE, Page, PageKey, Row, Section, Stop, TITLE, status_label};

// `skills-page.html`: `.modal.skills` and its children.
const WIDTH: f32 = 736.0;
const TOP: f32 = 160.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 15.0;
const TITLE_WEIGHT: u16 = 600;
const BODY_SIZE: f32 = 13.0;
const NOTE_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const NOTE_LINE_HEIGHT: f32 = 16.0;
const SECTION_GAP: f32 = 16.0;
const HEADER_HEIGHT: f32 = 24.0;
const ROW_GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 8.0;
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
const LOADING: &str = "Reading agents";
/// The room the footer takes under the sections while it shows.
const FOOTER_HEIGHT: f32 = 12.0 + ACTION_HEIGHT;
const INSTALL_ALL_WIDTH: f32 = 92.0;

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
    /// The open and close slides.
    slides: OverlaySlide,
    /// The sections' list, which scrolls in a short window.
    scroll: ScrollHandle,
}

impl SkillsView {
    /// Builds the overlay over `page`; the host focuses [`Focusable::focus_handle`] after opening.
    pub fn new(page: Page, cx: &mut Context<Self>) -> Self {
        Self {
            page,
            focus: cx.focus_handle(),
            slides: OverlaySlide::default(),
            scroll: ScrollHandle::new(),
        }
    }

    /// The page opened: it slides in.
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slides.open(cx);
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
                .text_size(px(NOTE_SIZE))
                .text_color(if stopped { theme::FAINT } else { theme::MUTED })
                .child(SharedString::from(section.label.clone())),
            format!("skills.env:{}", section.env),
        )
    }

    fn icons(row: &Row) -> impl IntoElement {
        div().flex_none().flex().gap(px(ICON_GAP)).children(
            row.icons()
                .iter()
                .map(|harness| icon(harness.icon(), ICON_BOX, theme::MUTED)),
        )
    }

    fn status(env: &str, row: &Row) -> impl IntoElement {
        let (glyph, ink) = match row.state {
            SetupState::NotInstalled => (None, theme::MUTED),
            SetupState::Installed => (Some(Icon::Check), theme::DONE.color),
            SetupState::UpdateAvailable => (Some(Icon::Update), theme::BLOCKED.color),
            SetupState::Modified => (Some(Icon::Modified), theme::MUTED),
            SetupState::Failed => (Some(Icon::Disconnected), theme::ERROR.color),
            SetupState::Unknown => (None, theme::MUTED),
        };
        ui_id(
            div()
                .w(px(STATUS_WIDTH))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(COLUMN_GAP))
                .text_color(if glyph.is_some() { theme::FG } else { theme::MUTED })
                .children(glyph.map(|g| icon(g, ICON_BOX, ink)))
                .child(status_label(row.state)),
            format!("skills.row.status:{env}:{}", row.key),
        )
    }

    fn action(&self, env: &str, row: &Row, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(action) = row.action else {
            return div().w(px(ACTION_WIDTH)).flex_none().into_any_element();
        };
        let stop = Stop::Action {
            env: env.to_owned(),
            key: row.key.clone(),
        };
        self.button(stop, action.label(), (ACTION_WIDTH, row.busy), window, cx)
    }

    /// The button of `stop`; muted while what it asked for runs (`busy`).
    fn button(
        &self,
        stop: Stop,
        label: &'static str,
        (width, busy): (f32, bool),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let focused = self.focused(&stop);
        let id = stop.id();
        ui_id(
            div()
                .id(SharedString::from(id.clone()))
                .relative()
                .w(px(width))
                .h(px(ACTION_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_color(if focused { theme::FG_STRONG } else { theme::FG })
                .when(busy, |d| d.text_color(theme::MUTED))
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(label)
                .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click(&stop, cx))),
            id,
        )
        .into_any_element()
    }

    fn row(&self, env: &str, home: &str, row: &Row, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let key = &row.key;
        // A row without an action is itself the stop.
        let stop = Stop::Row {
            env: env.to_owned(),
            key: row.key.clone(),
        };
        let cursor = row.action.is_none() && self.focused(&stop);
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .line_height(px(LINE_HEIGHT))
                    .text_color(theme::FG)
                    .child(SharedString::from(row.name.clone())),
            )
            .children(row.error.as_ref().or(row.note.as_ref()).map(|note| {
                let (what, ink) = match (&row.error, row.state) {
                    (Some(_), _) => ("error", theme::BLOCKED.color),
                    (None, SetupState::Failed) => ("note", theme::BLOCKED.color),
                    (None, _) => ("note", theme::MUTED),
                };
                ui_id(
                    div()
                        .text_size(px(NOTE_SIZE))
                        .line_height(px(NOTE_LINE_HEIGHT))
                        .text_color(ink)
                        .child(SharedString::from(note.clone())),
                    format!("skills.row.{what}:{env}:{key}"),
                )
            }));
        // The files it is made of: there to look up, not to read past.
        let files = row.files(home);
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
                .child(Self::icons(row))
                .child(names)
                .child(Self::status(env, row))
                .child(self.action(env, row, window, cx))
                .when(cursor, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .border(theme::hairline(window))
                            .border_color(theme::MUTED),
                    )
                })
                .when(!files.is_empty(), |d| d.tooltip(move |_, cx| tabs::tooltip(&files, cx)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.page.focus_on(&stop);
                    cx.notify();
                })),
            format!("skills.row:{env}:{key}"),
        )
    }

    /// The line of a section that has no rows: loading, failed, starting, or the stopped distro's start line.
    fn line(&self, section: &Section, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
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
                                    .border(theme::hairline(window))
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

    fn section(&self, section: &Section, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<gpui::AnyElement> = match &section.body {
            Body::Rows(rows) if rows.is_empty() => {
                vec![Self::muted_line(
                    format!("skills.none:{}", section.env),
                    NONE.to_owned(),
                )]
            }
            Body::Rows(rows) => rows
                .iter()
                .map(|row| {
                    self.row(&section.env, &section.home, row, window, cx)
                        .into_any_element()
                })
                .collect(),
            _ => vec![self.line(section, window, cx)],
        };
        div()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(self.header(section))
            .children(section.note.map(|note| {
                ui_id(
                    div()
                        .text_size(px(NOTE_SIZE))
                        .line_height(px(NOTE_LINE_HEIGHT))
                        .text_color(theme::MUTED)
                        .child(note),
                    format!("skills.env.note:{}", section.env),
                )
            }))
            .children(rows)
    }

    /// Under the sections: what the last "Install all" did, and its button while there is something to do.
    fn footer(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let running = self.page.running();
        let summary = if running { Some(RUNNING) } else { self.page.summary() };
        if summary.is_none() && !self.page.offers_all() {
            return None;
        }
        let line = summary.map(|line| ui_id(div().child(SharedString::from(line.to_owned())), "skills.summary"));
        let button = self
            .page
            .offers_all()
            .then(|| self.button(Stop::InstallAll, INSTALL_ALL, (INSTALL_ALL_WIDTH, running), window, cx));
        Some(
            div()
                .mt(px(FOOTER_HEIGHT - ACTION_HEIGHT))
                .min_h(px(ACTION_HEIGHT))
                .flex()
                .items_center()
                .gap(px(COLUMN_GAP))
                .text_size(px(BODY_SIZE))
                .line_height(px(LINE_HEIGHT))
                .child(div().flex_1().min_w_0().children(line))
                .children(button),
        )
    }
}

impl EventEmitter<SkillsEvent> for SkillsView {}

impl Slides for SkillsView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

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
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(icon(Icon::Close, 12.0, theme::MUTED))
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
            .map(|s| self.section(s, window, cx).into_any_element())
            .collect();
        let footer = self.footer(window, cx);
        let under = if footer.is_some() { FOOTER_HEIGHT } else { 0.0 };
        let room = f32::from(window.viewport_size().height) - TOP - BOTTOM_MARGIN - CHROME_HEIGHT - under;
        let body = div()
            .id("skills.body")
            .mt(px(PADDING))
            .max_h(px(room.max(HEADER_HEIGHT)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .children(sections);
        let modal = div()
            .id("skills.page")
            .relative()
            .w(px(WIDTH))
            .p(px(PADDING))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .text_size(px(BODY_SIZE))
            .text_color(theme::FG)
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(title)
            .child(close)
            .child(about)
            .child(body)
            .children(footer)
            .child(scrollbar("skills.scrollbar", &self.scroll))
            .hairline_frame(theme::LINE_STRONG, window);
        let modal = self.slides.place(modal, cx);
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .children(
                self.slides.scrim(ui_id(
                    div()
                        .id("skills.scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SkillsEvent::Close))),
                    "skills.scrim",
                )),
            )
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
