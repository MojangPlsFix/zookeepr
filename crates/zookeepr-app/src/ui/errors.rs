//! The list of kept errors (AC-ERR-06): a modal over the dimmed window, like the Agent skills page, with a row per
//! error and its `Report on GitHub`. Paints a [`Page`] and decides nothing; the root carries out its commands.

use gpui::{
    AnyElement, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use crate::icons::Icon;
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::scrollbar::scrollbar;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    icons::icon,
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::errors::{ABOUT, CLEAR, Command, LOGS, NONE, Page, REPORT, Row, Stop, TITLE};
use crate::vm::skills::PageKey;

// The measures of the Agent skills page (`skills-page.html`).
const WIDTH: f32 = 736.0;
const TOP: f32 = 160.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 15.0;
const BODY_SIZE: f32 = 13.0;
const DETAIL_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const DETAIL_LINE_HEIGHT: f32 = 16.0;
const ROW_GAP: f32 = 12.0;
const COLUMN_GAP: f32 = 8.0;
const ACTION_HEIGHT: f32 = 28.0;
const ICON_BOX: f32 = 14.0;
/// Space kept below the modal.
const BOTTOM_MARGIN: f32 = 24.0;
/// The room the title, the intro, the buttons and the paddings take around the rows.
const CHROME_HEIGHT: f32 = 2.0 * PADDING + 3.0 * LINE_HEIGHT + 2.0 * PADDING + ACTION_HEIGHT;

pub struct ErrorsView {
    page: Page,
    focus: FocusHandle,
    slides: OverlaySlide,
    scroll: ScrollHandle,
}

impl ErrorsView {
    /// Builds the overlay over `page`, sliding in; the host focuses [`Focusable::focus_handle`].
    pub fn new(page: Page, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            page,
            focus: cx.focus_handle(),
            slides: OverlaySlide::default(),
            scroll: ScrollHandle::new(),
        };
        view.slides.open(cx);
        view
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    /// The errors changed.
    pub fn set_rows(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.page.set_rows(rows);
        cx.notify();
    }

    /// A key from the root dispatcher.
    pub fn handle_key(&mut self, key: PageKey, cx: &mut Context<Self>) {
        let command = self.page.key(key);
        if let Stop::Report(row) = self.page.focused() {
            self.scroll.scroll_to_item(row);
        }
        self.run(command, cx);
    }

    fn run(&mut self, command: Option<Command>, cx: &mut Context<Self>) {
        if let Some(command) = command {
            cx.emit(command);
        }
        cx.notify();
    }

    fn button(&self, stop: Stop, label: &'static str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.page.focused() == stop;
        ui_focus_id(
            div()
                .id(SharedString::from(stop.id()))
                .relative()
                .h(px(ACTION_HEIGHT))
                .px(px(COLUMN_GAP))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_color(if focused { theme::FG_STRONG } else { theme::FG })
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(label)
                .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let command = this.page.activate(stop);
                    this.run(command, cx);
                })),
            stop.id(),
            focused,
        )
        .into_any_element()
    }

    fn row(&self, at: usize, row: &Row, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .line_height(px(LINE_HEIGHT))
                    .text_color(theme::FG)
                    .child(SharedString::from(row.message.clone())),
            )
            .child(
                div()
                    .text_size(px(DETAIL_SIZE))
                    .line_height(px(DETAIL_LINE_HEIGHT))
                    .text_color(theme::MUTED)
                    .child(SharedString::from(row.detail.clone())),
            );
        let ink = if row.crash { theme::ERROR.color } else { theme::MUTED };
        ui_id(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(COLUMN_GAP))
                .child(
                    div()
                        .h(px(LINE_HEIGHT))
                        .flex()
                        .items_center()
                        .child(icon(Icon::Error, ICON_BOX, ink)),
                )
                .child(text)
                .child(self.button(Stop::Report(at), REPORT, window, cx)),
            format!("errors.row:{at}"),
        )
        .into_any_element()
    }
}

impl EventEmitter<Command> for ErrorsView {}

impl Slides for ErrorsView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl Focusable for ErrorsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ErrorsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = div()
            .font(ui_font(600))
            .text_size(px(TITLE_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::FG_STRONG)
            .child(TITLE);
        let close = ui_id(
            div()
                .id("errors.close")
                .absolute()
                .top(px(14.0))
                .right(px(12.0))
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(icon(Icon::Close, 12.0, theme::MUTED))
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Command::Close))),
            "errors.close",
        );
        let muted = |text: &'static str| div().line_height(px(LINE_HEIGHT)).text_color(theme::MUTED).child(text);
        let rows: Vec<AnyElement> = self
            .page
            .rows()
            .iter()
            .enumerate()
            .map(|(at, row)| self.row(at, row, window, cx))
            .collect();
        let none = rows.is_empty().then(|| ui_id(muted(NONE), "errors.none"));
        let room = f32::from(window.viewport_size().height) - TOP - BOTTOM_MARGIN - CHROME_HEIGHT;
        let body = div()
            .id("errors.body")
            .mt(px(PADDING))
            .max_h(px(room.max(ACTION_HEIGHT)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .children(none)
            .children(rows);
        let labels = [(Stop::Clear, CLEAR), (Stop::Logs, LOGS)];
        let stops = self.page.stops();
        let buttons: Vec<AnyElement> = labels
            .into_iter()
            .filter(|(stop, _)| stops.contains(stop))
            .map(|(stop, label)| self.button(stop, label, window, cx))
            .collect();
        let modal = div()
            .id("errors.page")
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
            .child(muted(ABOUT))
            .child(body)
            .child(div().mt(px(PADDING)).flex().gap(px(COLUMN_GAP)).children(buttons))
            .child(scrollbar("errors.scrollbar", &self.scroll))
            .hairline_frame(theme::LINE_STRONG, window);
        let modal = self.slides.place(modal, cx);
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .children(
                self.slides.scrim(ui_id(
                    div()
                        .id("errors.scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Command::Close))),
                    "errors.scrim",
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
                    .child(ui_id(modal, "errors.page")),
            )
    }
}
