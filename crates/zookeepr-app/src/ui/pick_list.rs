//! How a small list to choose from is drawn (`vm/pick_list.rs`): the menu at the pointer and the list of a select box. A clear
//! layer over the whole window keeps everything under it from the pointer.

use gpui::{
    AnyElement, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Role,
    ScrollHandle, SharedString, Size, Stateful, StatefulInteractiveElement as _, Styled as _, Window, anchored,
    deferred, div, point, prelude::FluentBuilder as _, px,
};

use crate::ui::fonts::ui_font;
use crate::ui::scrollbar::scrollbar;
use crate::ui::test_ids::ui_id;
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::pick_list::Place;

/// `metrics.menu`.
pub const ROW_HEIGHT: f32 = 28.0;
pub const PADDING_X: f32 = 12.0;
pub const PADDING_Y: f32 = 4.0;
pub const GAP: f32 = 8.0;
/// Icons, before a name and behind it.
pub const ICON: f32 = 14.0;
pub const TEXT: f32 = 13.0;
pub const SMALL_TEXT: f32 = 12.0;

/// How high the frame is around rows of `rows` px together.
pub fn height(rows: f32) -> f32 {
    rows + 2.0 * (PADDING_Y + theme::HAIRLINE)
}

/// A row of the list, the one `marked` that Enter takes.
pub fn row(id: &str, role: Role, marked: bool) -> Stateful<Div> {
    div()
        .id(SharedString::from(id.to_owned()))
        .role(role)
        .when(marked, |d| d.aria_active_descendant())
        .flex_none()
        .h(px(ROW_HEIGHT))
        .px(px(PADDING_X))
        .gap(px(GAP))
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_color(if marked { theme::FG_STRONG } else { theme::FG })
        .map(|d| {
            if marked {
                d.bg(theme::FILL_SELECTED)
            } else {
                d.hover(|s| s.bg(theme::FILL_HOVER))
            }
        })
}

/// The frame with its `rows` at `place`, named `name` for who does not see it.
pub fn list(
    id: &'static str,
    (role, name): (Role, SharedString),
    rows: Vec<AnyElement>,
    place: Place,
    scroll: &ScrollHandle,
    window: &Window,
) -> impl IntoElement + use<> {
    let rows = div()
        .id(id)
        .role(role)
        .aria_label(name)
        .size_full()
        .py(px(PADDING_Y))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .flex()
        .flex_col()
        .children(rows);
    let frame = div()
        .absolute()
        .left(px(place.x))
        .top(px(place.y))
        .w(px(place.w))
        .h(px(place.h))
        .occlude()
        .bg(theme::BG)
        .font(ui_font(400))
        .text_size(px(TEXT))
        // What has the focus keeps it.
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(rows)
        .child(scrollbar("menu.scrollbar", scroll))
        .hairline_frame(theme::LINE_STRONG, window);
    ui_id(frame, id)
}

/// The clear layer `size` big, over everything; what the list is in goes into it, and what a press beside that does.
pub fn layer(id: impl Into<ElementId>, size: Size<f32>) -> Stateful<Div> {
    div().id(id).w(px(size.width)).h(px(size.height)).occlude()
}

/// `layer` drawn over all else in the window.
pub fn over(layer: impl IntoElement) -> AnyElement {
    let at = anchored().position(point(px(0.0), px(0.0))).child(layer);
    deferred(at).with_priority(1).into_any_element()
}
