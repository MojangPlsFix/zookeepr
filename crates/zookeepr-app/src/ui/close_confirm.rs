//! The destructive confirmation dialog (M1.U14; mockup f3-confirm; ui-spec `[metrics.dialog]`, R13).
//!
//! Paints a [`Dialog`]: scrim, a 420 px box 248 px from the top with the title question, one sentence and
//! right-aligned `Cancel` and the verb + object action in `status.error.color`. `Cancel` has focus on open.
//! The view emits [`ConfirmEvent::Resolved`] once (a click, Enter, Escape or a click on the scrim); the root
//! view closes it, restores focus to the invoker and runs the dialog's action on `Confirmed`. Which button a key
//! moves to and what it resolves is decided in `vm/close.rs` ([`DialogState`]).

use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::ui::{fonts::ui_font, test_ids::ui_id, theme};
use crate::vm::close::{Button, Dialog, DialogKey, DialogState, Resolution};

// `metrics.dialog.*`.
const WIDTH: f32 = 420.0;
const PADDING: f32 = 16.0;
const TOP: f32 = 248.0;
const BODY_MARGIN_TOP: f32 = 8.0;
const BUTTONS_MARGIN_TOP: f32 = 24.0;
const BUTTONS_GAP: f32 = 8.0;
const BUTTON_HEIGHT: f32 = 28.0;
const BUTTON_PADDING_X: f32 = 12.0;
/// `type.roles.dialog_title` / `dialog_body` / `button`.
const TITLE_SIZE: f32 = 15.0;
const BODY_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 20.0;
const BUTTON_SIZE: f32 = 13.0;
/// `type.weight_emphasis`: dialog titles.
const TITLE_WEIGHT: u16 = 600;
const REGULAR: u16 = 400;

/// What the dialog tells its host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmEvent {
    Resolved(Resolution),
}

pub struct ConfirmView {
    dialog: Dialog,
    state: DialogState,
    focus: FocusHandle,
    resolved: bool,
}

impl ConfirmView {
    /// Builds the overlay with `Cancel` focused; the host focuses [`Focusable::focus_handle`] after opening.
    pub fn new(dialog: Dialog, cx: &mut Context<Self>) -> Self {
        Self {
            state: DialogState::of(&dialog),
            dialog,
            focus: cx.focus_handle(),
            resolved: false,
        }
    }

    pub fn dialog(&self) -> &Dialog {
        &self.dialog
    }

    pub fn state(&self) -> DialogState {
        self.state
    }

    /// A key from the root dispatcher (see [`DialogKey::from_chord`]); emits once the dialog resolves.
    pub fn handle_key(&mut self, key: DialogKey, cx: &mut Context<Self>) {
        if let Some(resolution) = self.state.handle(key) {
            self.resolve(resolution, cx);
        }
        cx.notify();
    }

    fn activate(&mut self, button: Button, cx: &mut Context<Self>) {
        let resolution = self.state.activate(button);
        self.resolve(resolution, cx);
        cx.notify();
    }

    fn resolve(&mut self, resolution: Resolution, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.resolved, true) {
            cx.emit(ConfirmEvent::Resolved(resolution));
        }
    }

    fn button(&self, button: Button, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, label, ink) = match button {
            Button::Cancel => (
                "dialog.btn:cancel",
                SharedString::from(crate::vm::close::CANCEL),
                theme::FG,
            ),
            Button::Alternate => (
                "dialog.btn:alternate",
                SharedString::from(
                    self.dialog
                        .alternate
                        .as_ref()
                        .map(|a| a.label.clone())
                        .unwrap_or_default(),
                ),
                theme::ERROR.color,
            ),
            Button::Confirm => (
                "dialog.btn:action",
                SharedString::from(self.dialog.confirm.clone()),
                theme::ERROR.color,
            ),
        };
        let focused = self.state.focus() == button;
        let ink = if focused && button == Button::Cancel {
            theme::FG_STRONG
        } else {
            ink
        };
        ui_id(
            div()
                .id(id)
                .h(px(BUTTON_HEIGHT))
                .px(px(BUTTON_PADDING_X))
                .flex()
                .items_center()
                .border(px(theme::HAIRLINE))
                .border_color(if focused { theme::FG_STRONG } else { theme::LINE_STRONG })
                .rounded(px(theme::RADIUS_MAX))
                .text_size(px(BUTTON_SIZE))
                .text_color(ink)
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(button, cx))),
            id,
        )
    }
}

impl EventEmitter<ConfirmEvent> for ConfirmView {}

impl Focusable for ConfirmView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ConfirmView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = ui_id(
            div()
                .font(ui_font(TITLE_WEIGHT))
                .text_size(px(TITLE_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG_STRONG)
                .child(SharedString::from(self.dialog.title.clone())),
            "dialog.title",
        );
        let body = ui_id(
            div()
                .mt(px(BODY_MARGIN_TOP))
                .text_size(px(BODY_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG)
                .child(SharedString::from(self.dialog.body.clone())),
            "dialog.body",
        );
        let buttons = div()
            .mt(px(BUTTONS_MARGIN_TOP))
            .flex()
            .justify_end()
            .gap(px(BUTTONS_GAP))
            .child(self.button(Button::Cancel, cx))
            .children(
                self.dialog
                    .alternate
                    .is_some()
                    .then(|| self.button(Button::Alternate, cx)),
            )
            .child(self.button(Button::Confirm, cx));
        let dialog = div()
            .id("dialog")
            .w(px(WIDTH))
            .p(px(PADDING))
            .bg(theme::BG)
            .border(px(theme::HAIRLINE))
            .border_color(theme::LINE_STRONG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(REGULAR))
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(title)
            .child(body)
            .child(buttons);
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .child(ui_id(
                div()
                    .id("dialog.scrim")
                    .absolute()
                    .inset_0()
                    .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.activate(Button::Cancel, cx))),
                "dialog.scrim",
            ))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(TOP))
                    .child(ui_id(dialog, "dialog")),
            )
    }
}
