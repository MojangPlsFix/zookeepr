//! A bar above the terminal (`metrics.strip.height`), which all that is told there is drawn as: a [`sign`], the text, which
//! wraps, and its actions, which the keyboard reaches.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Div, InteractiveElement as _, IntoElement as _, KeyDownEvent, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{BANNER_HEIGHT, ICON_BOX, TERM_PADDING_X};
use crate::icons::Icon;
use crate::ui::button::word;
use crate::ui::icons::icon;
use crate::ui::tabs::keep_focus;
use crate::ui::test_ids::ui_id;
use crate::ui::theme::{self, Hairlines as _};
use crate::ui::{fonts, status};
use crate::vm::a11y::activates;
use crate::vm::sign::Sign;
use crate::vm::tabs::TabStatus;

/// Above and below the lines of a text that wraps.
const PADDING_Y: f32 = 4.0;

/// The bar. Its children paint no fill, so its bottom hairline can come first.
pub(super) fn bar(window: &Window) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .min_h(px(BANNER_HEIGHT))
        .py(px(PADDING_Y))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(TERM_PADDING_X))
        .hairlines(theme::Sides::BOTTOM, theme::LINE, window)
}

/// What the bar says: a sentence with its stop, or work that goes on with its `…`. While a side pane is on its way it is
/// wrapped `hold` px wider than its place (`vm::panes`): the bar gets its height once, and so does the terminal below.
pub(super) fn bar_text(text: impl Into<SharedString>, hold: f32) -> gpui::Div {
    let text = text.into();
    debug_assert!(
        text.ends_with(['.', '…', '?', '!']),
        "a bar says whole sentences: {text}"
    );
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_color(theme::FG)
        .child(div().mr(px(-hold)).child(text))
}

/// The sign at the start of the bar `of`.
pub(super) fn sign(sign: Sign, of: &'static str, cx: &App) -> AnyElement {
    let status = match sign {
        Sign::Lost => return icon(Icon::Disconnected, ICON_BOX, theme::ERROR.color).into_any_element(),
        Sign::Failed => TabStatus::Error,
        Sign::Works => TabStatus::Working,
        Sign::Waits => TabStatus::Blocked,
    };
    status::glyph(status, of, cx).into_any_element()
}

/// One action of a [`bar`], with element and `ui_id` `id`.
pub(super) fn bar_action(
    id: String,
    label: String,
    window: &Window,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    ui_id(action(id.clone(), label, window, on_click), id).into_any_element()
}

/// A [`word`] that is a Tab stop, which `Enter`, `Space` and a click run.
pub(super) fn action(
    id: String,
    label: String,
    window: &Window,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let press = Rc::new(on_click);
    let click = Rc::clone(&press);
    // The ring's room is there without it, so that the label does not move.
    keep_focus(word(id, label, false, window))
        .font(fonts::ui_font(400))
        .tab_index(0)
        .border(theme::hairline(window))
        .border_color(gpui::transparent_black())
        .focus_visible(|style| style.border_color(theme::MUTED))
        // Enter and Space act on key down; GPUI's key-up click for them is ignored.
        .on_click(move |event, window, cx| {
            if !event.is_keyboard() {
                click(event, window, cx);
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                cx.stop_propagation();
                press(&ClickEvent::default(), window, cx);
            }
        })
}
