//! The update card (AC-STATE-27), beside the rail's update button in the dress of the usage popover: the title, the
//! release's "In short", a note (what happens, how far it is, why it failed) and one button. After an update it shows
//! the running release's points.
//!
//! Paints only: the content is `vm::update::Card`. The button is the focus stop; Escape and a press outside dismiss.

use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, Point, Render, Role, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use crate::ui::theme::Hairlines as _;
use crate::ui::usage_popover::{LEFT, PADDING, RAIL_GAP, SECTION_GAP, USAGE_WIDTH as WIDTH, WINDOW_GAP};
use crate::ui::{
    fonts::{mono_font, ui_font},
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::a11y::activates;
use crate::vm::update::{Action, Card};

/// `type.roles`: `popover_title` 13/500, `secondary` 12.
const TITLE_SIZE: f32 = 13.0;
const TEXT_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 16.0;
/// `metrics.dialog.button_height`, `button_padding_x`.
const BUTTON_HEIGHT: f32 = 24.0;
const BUTTON_PADDING_X: f32 = 12.0;
/// The bullet's column.
const POINT_INDENT: f32 = 12.0;
/// Free space kept above the card, whose text scrolls in a low window.
const TOP_MARGIN: f32 = 8.0;

/// What the card asks the root to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CardEvent {
    Run(Action),
    /// Escape.
    Dismiss,
    /// A mouse press outside, at this window position.
    PressedOutside(Point<Pixels>),
}

pub struct UpdateCard {
    card: Card,
    /// Distance of its bottom from the window's, `RailModel::update_bottom_inset`.
    bottom: f32,
    button: FocusHandle,
}

impl EventEmitter<CardEvent> for UpdateCard {}

impl UpdateCard {
    pub fn new(card: Card, bottom: f32, cx: &mut Context<Self>) -> UpdateCard {
        UpdateCard {
            card,
            bottom,
            button: cx.focus_handle().tab_stop(true),
        }
    }

    pub fn card(&self) -> &Card {
        &self.card
    }

    pub fn update(&mut self, card: Card, bottom: f32, cx: &mut Context<Self>) {
        if self.card != card {
            self.card = card;
            cx.notify();
        }
        self.place(bottom, cx);
    }

    pub fn place(&mut self, bottom: f32, cx: &mut Context<Self>) {
        if self.bottom != bottom {
            self.bottom = bottom;
            cx.notify();
        }
    }

    /// Keyboard focus to the button (opened from the rail).
    pub fn focus_button(&self, window: &mut Window, cx: &mut gpui::App) {
        self.button.focus(window, cx);
    }

    /// Whether the card holds keyboard focus.
    pub fn focused(&self, window: &Window) -> bool {
        self.button.is_focused(window)
    }

    fn action(&self, action: Action, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.button.is_focused(window);
        let ring = focused && window.last_input_was_keyboard();
        ui_focus_id(
            div()
                .id("update.action")
                .role(Role::Button)
                .aria_label(action.label())
                .track_focus(&self.button)
                .relative()
                .flex_none()
                .h(px(BUTTON_HEIGHT))
                .px(px(BUTTON_PADDING_X))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_size(px(TITLE_SIZE))
                .text_color(theme::FG_STRONG)
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(action.label())
                .hairline_frame(if ring { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
                .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                    // Enter and Space act on key down; GPUI's key-up click for them is ignored.
                    if !event.is_keyboard() {
                        cx.emit(CardEvent::Run(action));
                    }
                }))
                .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                    if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                        cx.stop_propagation();
                        cx.emit(CardEvent::Run(action));
                    }
                })),
            "update.action",
            focused,
        )
    }

    /// The points and the command, which scroll when the window is low.
    fn text(&self) -> impl IntoElement {
        let points = self.card.points.iter().enumerate().map(|(i, point)| {
            ui_id(
                div()
                    .flex()
                    .child(
                        div()
                            .flex_none()
                            .w(px(POINT_INDENT))
                            .text_color(theme::MUTED)
                            .child("•"),
                    )
                    .child(div().flex_1().min_w_0().text_color(theme::FG).child(point.clone())),
                format!("update.point:{i}"),
            )
        });
        let note = self.card.note.clone().map(|note| {
            let ink = if self.card.failed {
                theme::ERROR.color
            } else {
                theme::MUTED
            };
            ui_id(div().text_color(ink).child(note), "update.note")
        });
        let command = self.card.command.map(|command| {
            ui_id(
                div().font(mono_font(false)).text_color(theme::FG).child(command),
                "update.command",
            )
        });
        div()
            .id("update.text")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(WINDOW_GAP))
            .text_size(px(TEXT_SIZE))
            .line_height(px(LINE_HEIGHT))
            .children(points)
            .children(note)
            .children(command)
    }
}

impl Render for UpdateCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bottom = self.bottom;
        let room = f32::from(window.viewport_size().height) - bottom - TOP_MARGIN;
        let button = self
            .card
            .action
            .map(|action| div().flex().child(self.action(action, window, cx)));
        let card = div()
            .id("update.card")
            .role(Role::Dialog)
            .aria_label(self.card.title.clone())
            .absolute()
            .left(px(LEFT))
            .bottom(px(bottom))
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(LEFT + RAIL_GAP))
            .max_h(px(room))
            .p(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .occlude()
            .on_mouse_down_out(cx.listener(|_, event: &MouseDownEvent, _, cx| {
                cx.emit(CardEvent::PressedOutside(event.position));
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    cx.emit(CardEvent::Dismiss);
                }
            }))
            .child(ui_id(
                div()
                    .flex_none()
                    .font(ui_font(500))
                    .text_size(px(TITLE_SIZE))
                    .text_color(theme::FG_STRONG)
                    .child(self.card.title.clone()),
                "update.title",
            ))
            .child(self.text())
            .children(button)
            .hairline_frame(theme::LINE_STRONG, window);
        ui_id(card, "update.card")
    }
}
