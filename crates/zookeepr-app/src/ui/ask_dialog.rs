//! The dialog for what `ssh` asks (`metrics.dialog`, `metrics.ask`): a title, a sentence, whoever's words it passes on set
//! apart in a box, the facts of a host key, the field for the answer, a command to copy, and the buttons. What it says
//! and what a key does is `vm/ask.rs`'s ([`Sheet`]).
//!
//! The answer is only in the field until [`AskEvent::Confirm`] takes it out; the field shows a bullet for each character
//! (`ui/text_input.rs`).

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use zookeepr_proto::ssh_ask::Secret;

use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::{mono_font, ui_font},
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputStyle},
    theme,
};
use crate::vm::ask::{AGAIN, AskKey, COPY, Outcome, Sheet, Stop};
use crate::vm::keymap::{Chord, Key};

// `metrics.dialog.*`.
const WIDTH: f32 = 420.0;
const PADDING: f32 = 16.0;
const TOP: f32 = 248.0;
const EDGE: f32 = 16.0;
const BODY_MARGIN_TOP: f32 = 8.0;
const BUTTONS_MARGIN_TOP: f32 = 24.0;
const BUTTONS_GAP: f32 = 8.0;
const BUTTON_HEIGHT: f32 = 28.0;
const BUTTON_PADDING_X: f32 = 12.0;
// `metrics.ask.*`.
const PART_MARGIN_TOP: f32 = 12.0;
const QUOTE_PADDING: f32 = 8.0;
const FACT_LABEL_WIDTH: f32 = 112.0;
const FIELD_HEIGHT: f32 = 28.0;
// `type.roles.dialog_title`, `dialog_body`, `button`, and the small 12 px roles.
const TITLE_SIZE: f32 = 15.0;
const BODY_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
/// `type.weight_emphasis`: dialog titles.
const TITLE_WEIGHT: u16 = 600;
const REGULAR: u16 = 400;

pub enum AskEvent {
    /// The sheet's button, with what was in the field.
    Confirm(Secret),
    Cancel,
    Copy(String),
}

/// The dialog key a chord is.
pub fn ask_key(chord: Chord) -> Option<AskKey> {
    let plain = chord == Chord::bare(chord.key);
    match chord.key {
        Key::Tab if plain => Some(AskKey::Next),
        Key::Tab if chord.shift && !chord.ctrl && !chord.alt => Some(AskKey::Prev),
        Key::Enter if plain => Some(AskKey::Enter),
        Key::Space if plain => Some(AskKey::Space),
        Key::Escape if plain => Some(AskKey::Escape),
        _ => None,
    }
}

pub struct AskView {
    sheet: Sheet,
    stop: Stop,
    field: Option<Entity<TextInput>>,
    /// The focus of the buttons.
    focus: FocusHandle,
    slides: OverlaySlide,
}

impl EventEmitter<AskEvent> for AskView {}

impl Slides for AskView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl AskView {
    pub fn new(sheet: Sheet, cx: &mut Context<Self>) -> Self {
        let field = sheet.field.map(|field| {
            cx.new(|cx| {
                TextInput::new("", TextInputStyle::field(), cx)
                    .named(field.name)
                    .masked()
            })
        });
        Self {
            stop: sheet.first(),
            sheet,
            field,
            focus: cx.focus_handle(),
            slides: OverlaySlide::default(),
        }
    }

    /// The dialog opened: it slides in.
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slides.open(cx);
    }

    pub fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    /// Where the focus is.
    pub fn stop(&self) -> Stop {
        self.stop
    }

    /// Whether the dialog takes `key`; the field gets the others.
    pub fn takes(&self, key: AskKey) -> bool {
        Sheet::takes(self.stop, key)
    }

    pub fn handle_key(&mut self, key: AskKey, window: &mut Window, cx: &mut Context<Self>) {
        let done = self.sheet.key(self.stop, key, self.empty(cx));
        self.done(done, window, cx);
    }

    fn press(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        let done = self.sheet.press(stop, self.empty(cx));
        self.done(done, window, cx);
    }

    fn empty(&self, cx: &Context<Self>) -> bool {
        self.field.as_ref().is_none_or(|field| field.read(cx).text().is_empty())
    }

    fn done(&mut self, (stop, outcome): (Stop, Outcome), window: &mut Window, cx: &mut Context<Self>) {
        self.stop = stop;
        window.focus(&self.focus_handle(cx), cx);
        match outcome {
            Outcome::Stay => {}
            Outcome::Copy => cx.emit(AskEvent::Copy(self.sheet.command.clone().unwrap_or_default())),
            Outcome::Cancel => cx.emit(AskEvent::Cancel),
            Outcome::Confirm => {
                let text = match &self.field {
                    Some(field) => field.update(cx, |field, cx| field.take(cx)),
                    None => Secret::new(String::new()),
                };
                cx.emit(AskEvent::Confirm(text));
            }
        }
        cx.notify();
    }

    fn button(
        &self,
        id: &'static str,
        stop: Stop,
        label: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.stop == stop && self.focus.is_focused(window);
        ui_focus_id(
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .relative()
                .flex_none()
                .h(px(BUTTON_HEIGHT))
                .px(px(BUTTON_PADDING_X))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_size(px(BODY_SIZE))
                .text_color(if focused { theme::FG_STRONG } else { theme::FG })
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(label)
                .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.press(stop, window, cx))),
            id,
            focused,
        )
    }

    /// The field, a hairline under it as under every other.
    fn field(&self, field: &Entity<TextInput>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = field.focus_handle(cx).is_focused(window);
        ui_focus_id(
            div()
                .id("ask.field")
                .relative()
                .h(px(FIELD_HEIGHT))
                .flex()
                .items_center()
                .text_size(px(BODY_SIZE))
                .child(div().flex_1().min_w_0().child(field.clone()))
                .hairlines(
                    theme::Sides::BOTTOM,
                    if focused { theme::FG } else { theme::LINE_STRONG },
                    window,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.stop = Stop::Field;
                        cx.notify();
                    }),
                ),
            "ask.field",
            focused,
        )
    }

    /// Text that is not ours, in a box of its own.
    fn quote(text: &str, window: &Window) -> impl IntoElement {
        let lines = text
            .lines()
            .map(|line| div().min_h(px(LINE_HEIGHT)).child(SharedString::from(line.to_owned())));
        ui_id(
            div()
                .relative()
                .p(px(QUOTE_PADDING))
                .rounded(px(theme::RADIUS_MAX))
                .font(mono_font(false))
                .text_size(px(SMALL_SIZE))
                .text_color(theme::FG)
                .children(lines)
                .hairline_frame(theme::LINE, window),
            "ask.quote",
        )
    }

    fn facts(&self) -> impl IntoElement {
        let rows = self.sheet.facts.iter().map(|(name, value)| {
            div()
                .flex()
                .child(
                    div()
                        .w(px(FACT_LABEL_WIDTH))
                        .flex_none()
                        .text_color(theme::MUTED)
                        .child(*name),
                )
                .child(ui_id(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font(mono_font(false))
                        .text_size(px(SMALL_SIZE))
                        .text_color(theme::FG_STRONG)
                        .child(SharedString::from(value.clone())),
                    format!("ask.fact:{name}"),
                ))
        });
        div().flex().flex_col().children(rows)
    }

    fn command(&self, command: &str, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(BUTTONS_GAP))
            .child(ui_id(
                div()
                    .flex_1()
                    .min_w_0()
                    .font(mono_font(false))
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::FG_STRONG)
                    .child(SharedString::from(command.to_owned())),
                "ask.command",
            ))
            .child(self.button("ask.btn:copy", Stop::Copy, COPY, window, cx))
    }
}

impl Focusable for AskView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match &self.field {
            Some(field) if self.stop == Stop::Field => field.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Render for AskView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sheet = self.sheet.clone();
        let part = || div().mt(px(PART_MARGIN_TOP));
        let title = ui_id(
            div()
                .flex_none()
                .font(ui_font(TITLE_WEIGHT))
                .text_size(px(TITLE_SIZE))
                .text_color(theme::FG_STRONG)
                .child(SharedString::from(sheet.title.clone())),
            "ask.title",
        );
        // What does not fit into a low window scrolls between the title and the field.
        let text = div()
            .id("ask.text")
            .min_h_0()
            .overflow_y_scroll()
            .text_size(px(BODY_SIZE))
            .when(sheet.again, |d| {
                d.child(ui_id(
                    div()
                        .mt(px(BODY_MARGIN_TOP))
                        .text_color(theme::ERROR.color)
                        .child(AGAIN),
                    "ask.again",
                ))
            })
            .when(!sheet.body.is_empty(), |d| {
                d.child(ui_id(
                    div()
                        .mt(px(BODY_MARGIN_TOP))
                        .child(SharedString::from(sheet.body.clone())),
                    "ask.body",
                ))
            })
            .children(
                sheet
                    .quote
                    .as_ref()
                    .map(|quote| part().child(Self::quote(quote, window))),
            )
            .when(!sheet.facts.is_empty(), |d| d.child(part().child(self.facts())));
        let field = self.field.clone();
        let buttons = div()
            .flex_none()
            .mt(px(BUTTONS_MARGIN_TOP))
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(BUTTONS_GAP))
            .child(self.button("ask.btn:cancel", Stop::Cancel, sheet.cancel, window, cx))
            .children(
                sheet
                    .confirm
                    .map(|label| self.button("ask.btn:confirm", Stop::Confirm, label, window, cx)),
            );
        let described = [Some(&sheet.body), sheet.quote.as_ref()].into_iter().flatten();
        let described: Vec<&str> = described.map(String::as_str).filter(|text| !text.is_empty()).collect();
        let dialog = div()
            .id("ask")
            .relative()
            .role(Role::AlertDialog)
            .aria_label(SharedString::from(sheet.title.clone()))
            .aria_description(SharedString::from(described.join("\n")))
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(2.0 * EDGE))
            .max_h(window.viewport_size().height - px(2.0 * EDGE))
            .flex()
            .flex_col()
            .p(px(PADDING))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(REGULAR))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::FG)
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(title)
            .child(text)
            .children(field.map(|field| part().flex_none().child(self.field(&field, window, cx))))
            .children(
                sheet
                    .command
                    .as_ref()
                    .map(|command| part().flex_none().child(self.command(command, window, cx))),
            )
            .child(buttons)
            .hairline_frame(theme::LINE_STRONG, window);
        let dialog = self.slides.place(dialog, cx);
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .children(
                self.slides.scrim(ui_id(
                    div()
                        .id("ask.scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                        .occlude()
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.press(Stop::Cancel, window, cx))),
                    "ask.scrim",
                )),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    // Gives way down to the edge.
                    .child(div().h(px(TOP)).min_h(px(EDGE)))
                    .child(ui_id(dialog.flex_none(), "ask"))
                    .child(div().h(px(EDGE)).flex_none()),
            )
    }
}
