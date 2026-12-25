//! The destructive confirmation dialog (M1.U14; mockup f3-confirm; ui-spec `[metrics.dialog]`, R13).
//!
//! Paints a [`Dialog`]: scrim, a 420 px box 248 px from the top (higher in a window too low for that, where at last
//! the text scrolls) with the title question, one sentence and right-aligned `Cancel` and the verb + object action in `status.error.color`. `Cancel` has focus on open.
//! The view emits [`ConfirmEvent::Resolved`] once (a click, Enter, Escape or a click on the scrim); the root
//! view closes it, restores focus to the invoker and runs the dialog's action on `Confirmed`. Which button a key
//! moves to and what it resolves is decided in `vm/close.rs` ([`DialogState`]).

use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Toggled, Window, div,
    px,
};

use crate::icons::Icon;
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    icons::icon,
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::close::{Button, Dialog, DialogKey, DialogState, Resolution};

// `metrics.dialog.*`.
const WIDTH: f32 = 420.0;
const PADDING: f32 = 16.0;
const TOP: f32 = 248.0;
/// `metrics.dialog.edge`: kept free above and below it.
const EDGE: f32 = 16.0;
const BODY_MARGIN_TOP: f32 = 8.0;
const BUTTONS_MARGIN_TOP: f32 = 24.0;
const BUTTONS_GAP: f32 = 8.0;
const BUTTON_HEIGHT: f32 = 28.0;
const BUTTON_PADDING_X: f32 = 12.0;
/// `metrics.dialog.option_*`: the checkbox row.
const OPTION_MARGIN_TOP: f32 = 12.0;
const OPTION_BOX: f32 = 14.0;
const OPTION_GAP: f32 = 8.0;
/// The checked mark (`icons.check`, `status.done.glyph`) size.
const CHECK_SIZE: f32 = 12.0;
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
    /// The open and close slides.
    slides: OverlaySlide,
}

impl ConfirmView {
    /// Builds the overlay with `Cancel` focused; the host focuses [`Focusable::focus_handle`] after opening.
    pub fn new(dialog: Dialog, cx: &mut Context<Self>) -> Self {
        Self {
            state: DialogState::of(&dialog),
            dialog,
            focus: cx.focus_handle(),
            resolved: false,
            slides: OverlaySlide::default(),
        }
    }

    /// The dialog opened: it slides in.
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slides.open(cx);
    }

    pub fn dialog(&self) -> &Dialog {
        &self.dialog
    }

    /// The question is about `dialog` now, with the same buttons: the focus stays.
    pub fn update_dialog(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        self.dialog = dialog;
        cx.notify();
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

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.state.toggle();
        cx.notify();
    }

    /// The checkbox row (`dialog.option`): a `line_strong` square (`fg_strong` while focused) with the check when
    /// checked, then its label.
    fn option(&self, label: String, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.state.focus() == Button::Option;
        let mark = div()
            .relative()
            .size(px(OPTION_BOX))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::RADIUS_MAX))
            .children(
                self.state
                    .checked()
                    .then(|| icon(Icon::Check, CHECK_SIZE, theme::FG_STRONG)),
            )
            .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window);
        ui_focus_id(
            div()
                .id("dialog.option")
                .flex_none()
                .role(Role::CheckBox)
                .aria_label(SharedString::from(label.clone()))
                .aria_toggled(if self.state.checked() {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .mt(px(OPTION_MARGIN_TOP))
                .flex()
                .items_center()
                .gap(px(OPTION_GAP))
                .text_size(px(BODY_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG)
                .child(ui_id(mark, "dialog.option.box"))
                .child(SharedString::from(label))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(cx))),
            "dialog.option",
            focused && self.focus.is_focused(window),
        )
    }

    fn resolve(&mut self, resolution: Resolution, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.resolved, true) {
            cx.emit(ConfirmEvent::Resolved(resolution));
        }
    }

    fn button(&self, button: Button, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let question = self.dialog.decline.is_some();
        let (id, label, ink) = match button {
            Button::Cancel | Button::Option => (
                "dialog.btn:cancel",
                self.dialog
                    .decline
                    .as_ref()
                    .map_or(crate::vm::close::CANCEL.into(), |a| SharedString::from(a.label.clone())),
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
                // Neutral: `Remove from list` deletes nothing; only the red button is destructive.
                theme::FG,
            ),
            Button::Confirm => (
                "dialog.btn:action",
                SharedString::from(self.dialog.confirm.clone()),
                if question { theme::FG } else { theme::ERROR.color },
            ),
        };
        let focused = self.state.focus() == button;
        let ink = if focused && (question || button != Button::Confirm) {
            theme::FG_STRONG
        } else {
            ink
        };
        ui_focus_id(
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .relative()
                .h(px(BUTTON_HEIGHT))
                .px(px(BUTTON_PADDING_X))
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_size(px(BUTTON_SIZE))
                .text_color(ink)
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(label)
                .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate(button, cx))),
            id,
            focused && self.focus.is_focused(window),
        )
    }
}

impl EventEmitter<ConfirmEvent> for ConfirmView {}

impl Slides for ConfirmView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl Focusable for ConfirmView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ConfirmView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = ui_id(
            div()
                .flex_none()
                .font(ui_font(TITLE_WEIGHT))
                .text_size(px(TITLE_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG_STRONG)
                .child(SharedString::from(self.dialog.title.clone())),
            "dialog.title",
        );
        let body = ui_id(
            div()
                .id("dialog.body")
                .mt(px(BODY_MARGIN_TOP))
                .min_h_0()
                .overflow_y_scroll()
                .text_size(px(BODY_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG)
                .child(SharedString::from(self.dialog.body(self.state.checked()).to_owned())),
            "dialog.body",
        );
        let buttons = div()
            .flex_none()
            .mt(px(BUTTONS_MARGIN_TOP))
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(BUTTONS_GAP))
            .child(self.button(Button::Cancel, window, cx))
            .children(
                self.dialog
                    .alternate
                    .is_some()
                    .then(|| self.button(Button::Alternate, window, cx)),
            )
            .child(self.button(Button::Confirm, window, cx));
        let option = self.dialog.option.as_ref().map(|choice| choice.label.clone());
        let option = option.map(|label| self.option(label, window, cx));
        // Title and body are the dialog's accessible name and description (AC-A11Y-08).
        let dialog = div()
            .id("dialog")
            .relative()
            .role(Role::AlertDialog)
            .aria_label(SharedString::from(self.dialog.title.clone()))
            .aria_description(SharedString::from(self.dialog.body(self.state.checked()).to_owned()))
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(2.0 * EDGE))
            .max_h(window.viewport_size().height - px(2.0 * EDGE))
            .flex()
            .flex_col()
            .p(px(PADDING))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(REGULAR))
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(title)
            .child(body)
            .children(option)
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
                        .id("dialog.scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                        // The dialog is modal: nothing under the scrim sees the pointer, so a click there only cancels.
                        .occlude()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.activate(Button::Cancel, cx))),
                    "dialog.scrim",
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
                    .child(ui_id(dialog.flex_none(), "dialog"))
                    .child(div().h(px(EDGE)).flex_none()),
            )
    }
}
