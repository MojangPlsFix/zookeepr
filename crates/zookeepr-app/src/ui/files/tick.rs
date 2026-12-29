//! The box before a changed file: ticked once he has seen it. In the list and at its header on the page.

use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Toggled, Window, div, px,
};
use zookeepr_proto::files::ChangeId;

use super::look;
use crate::ui::check_box::check_box;
use crate::ui::tabs::tooltip;
use crate::ui::test_ids::ui_id;
use crate::ui::theme;
use crate::vm::files::state::Files;

/// The key that ticks the file he is at, in the list and on the page.
pub const KEY: &str = "x";
const MARK: &str = "Mark as seen  X";
const UNMARK: &str = "Mark as not seen  X";
/// What assistive technology hears of a ticked file.
pub const SEEN: &str = "seen";

/// `2 / 3` once some of them are ticked.
pub fn progress(files: &Files) -> Option<String> {
    (files.seen() > 0).then(|| format!("{} / {}", files.seen(), files.list.count()))
}

/// The box of file `id` in the row or header `within`; none where ticks cannot be kept.
pub fn tick_box(
    files: &Files,
    id: &ChangeId,
    within: &str,
    window: &Window,
    press: impl Fn(&ChangeId, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    if !files.can_tick() {
        return None;
    }
    let seen = files.changes.is_seen(id);
    let label = if seen { UNMARK } else { MARK };
    let name = format!("{within}.seen");
    let id = id.clone();
    let button = div()
        .id(SharedString::from(name.clone()))
        .role(Role::CheckBox)
        .aria_label(label.split("  ").next().unwrap_or(label))
        .aria_toggled(if seen { Toggled::True } else { Toggled::False })
        .h_full()
        .w(px(look::LEAD))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(check_box(seen, theme::LINE_STRONG, window))
        .tooltip(move |_, cx| tooltip(label, cx))
        .on_click(move |_: &ClickEvent, window, cx| {
            // The row behind it is not pressed.
            cx.stop_propagation();
            press(&id, window, cx);
        });
    Some(ui_id(button, name).into_any_element())
}
