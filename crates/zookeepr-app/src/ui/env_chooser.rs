//! The notice row of a stopped or starting environment (M1.U17; AC-STATE-06, AC-STATE-07, R16).
//!
//! [`notice_row`] paints a [`Notice`] as the panel body of an environment that is not usable: one muted line
//! (`Arch is stopped`, `Starting Arch`) and, for a stopped distro, the one text action (`Start Arch`) in the
//! geometry of the empty-projects state. The action is a focus stop that Enter and a click activate; the root view
//! answers with the palette confirmation from `vm::env_chooser::start_confirmation`. Nothing here starts a distro.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::{test_ids::ui_id, theme};
use crate::vm::env_chooser::Notice;

/// `metrics.row_height` and `metrics.panel_side_padding`.
const ROW_HEIGHT: f32 = 24.0;
const SIDE_PADDING: f32 = 12.0;

/// Paints `notice` as `panel.notice:<kind>`; its action is `panel.notice.action:<kind>`, tracked by `focus` and
/// run by `activate` on a click or Enter.
pub fn notice_row<F>(notice: &Notice, focus: &FocusHandle, window: &Window, activate: F) -> impl IntoElement + use<F>
where
    F: Fn(&mut Window, &mut App) + 'static,
{
    let kind = notice.kind;
    let line = ui_id(
        div()
            .h(px(ROW_HEIGHT))
            .px(px(SIDE_PADDING))
            .flex_none()
            .flex()
            .items_center()
            .text_color(theme::MUTED)
            .child(div().min_w_0().truncate().child(notice.text.clone())),
        format!("panel.notice.line:{kind}"),
    );
    let activate = Rc::new(activate);
    let click = Rc::clone(&activate);
    let cursor = focus.is_focused(window) && window.last_input_was_keyboard();
    let action = notice.action.clone().map(|label| {
        ui_id(
            div()
                .id(format!("panel.notice.action:{kind}"))
                .track_focus(focus)
                .h(px(ROW_HEIGHT))
                .px(px(SIDE_PADDING))
                .flex_none()
                .relative()
                .flex()
                .items_center()
                .text_color(theme::FG)
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(label)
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
                .on_click(move |_: &ClickEvent, window, cx| click(window, cx))
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.key == "enter" && !stroke.modifiers.modified() {
                        cx.stop_propagation();
                        activate(window, cx);
                    }
                }),
            format!("panel.notice.action:{kind}"),
        )
    });
    ui_id(
        div().flex().flex_col().child(line).children(action),
        format!("panel.notice:{kind}"),
    )
}
