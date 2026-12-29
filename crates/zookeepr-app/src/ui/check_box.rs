//! The square of a checkbox, in a dialog and before a changed file (`metrics.dialog.option_box`).

use gpui::{Div, ParentElement as _, Styled as _, Window, div, px};

use crate::icons::Icon;
use crate::ui::icons::icon;
use crate::ui::theme::{self, Color, Hairlines as _};

/// `metrics.dialog.option_box`.
const BOX: f32 = 14.0;
/// The checked mark (`icons.check`, `status.done.glyph`).
const CHECK_SIZE: f32 = 12.0;

/// The square in `frame`, with the check while it is `checked`.
pub fn check_box(checked: bool, frame: Color, window: &Window) -> Div {
    div()
        .relative()
        .size(px(BOX))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS_MAX))
        .children(checked.then(|| icon(Icon::Check, CHECK_SIZE, theme::FG_STRONG)))
        .hairline_frame(frame, window)
}
