//! `term.held`: a quiet line in the lower right corner of the terminal area while a message waits for the line the
//! user is typing in the shown tab (`vm::held_note`).

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};

use super::{RootView, UiZoom};
use crate::ui::theme::Hairlines as _;
use crate::ui::{fonts::ui_font, test_ids::ui_id, theme};
use crate::vm::held_note;
use crate::vm::tabs::TITLE_SIZE;
use crate::vm::zoom_indicator::{PILL_PADDING_X, PILL_PADDING_Y, PILL_TOP};

impl RootView {
    /// The line for the senders `held` of the shown tab, as a child of the terminal area.
    pub(super) fn held_note(&self, held: &[String], window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let text = held_note::text(held)?;
        Some(
            div()
                .absolute()
                .bottom(px(PILL_TOP))
                .right(px(PILL_TOP))
                .child(ui_id(
                    div()
                        .relative()
                        .px(px(PILL_PADDING_X))
                        .py(px(PILL_PADDING_Y))
                        .bg(theme::BG)
                        .rounded(px(theme::RADIUS_MAX))
                        .whitespace_nowrap()
                        .font(ui_font(400))
                        .text_size(UiZoom::px(cx, TITLE_SIZE))
                        .text_color(theme::MUTED)
                        .child(text)
                        .hairline_frame(theme::LINE_STRONG, window),
                    "term.held",
                ))
                .into_any_element(),
        )
    }
}
