//! The panel's search row (D26, D30b as amended 2026-12-22; R5; AC-PANEL-45): on top of every section, it opens the
//! search over all environments (`vm/search.rs`) in the palette.
//!
//! `panel.search`: `metrics.panel.search_height` tall with `search_margin_top`/`_x`/`_bottom`, the `icons.search` glyph
//! and `copy.search_placeholder` in `muted`, and one hairline under it: `line`, or `fg` while it has keyboard focus. It
//! reads as a field but is a button: the text is typed in the palette. No box and no fill at rest (DD4); under the pointer
//! it has every button's fill.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::icons::Icon;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    icons::icon,
    tabs::tooltip,
    test_ids::{ui_focus_id, ui_id},
    theme,
};
use crate::vm::a11y::{self, activates};
use crate::vm::keymap::Chord;
use crate::vm::metrics::ZoomStep;
use crate::vm::palette::SEARCH_PLACEHOLDER;

/// `metrics.panel.search_height`, `search_margin_top`, `search_margin_x`, `search_margin_bottom`, `search_gap`.
const HEIGHT: f32 = 28.0;
const MARGIN_TOP: f32 = 4.0;
const MARGIN_X: f32 = 12.0;
pub const MARGIN_BOTTOM: f32 = 8.0;
pub const GAP: f32 = 8.0;
/// `metrics.icon_box`.
pub const ICON_BOX: f32 = 14.0;
/// `type.roles.row` size.
const TEXT_SIZE: f32 = 13.0;

/// The row's height with its margins at UI zoom `zoom` (its height follows the zoom, its margins do not).
pub fn block(zoom: ZoomStep) -> f32 {
    MARGIN_TOP + zoom.scaled(HEIGHT) + MARGIN_BOTTOM
}

/// The row, tracked by `focus`; a click, Enter or Space runs `open`. `chord` is the search's, for the tooltip.
pub fn row<F>(
    focus: &FocusHandle,
    chord: Option<Chord>,
    zoom: ZoomStep,
    window: &Window,
    open: F,
) -> impl IntoElement + use<F>
where
    F: Fn(&mut Window, &mut App) + 'static,
{
    let focused = focus.is_focused(window);
    let ring = focused && window.last_input_was_keyboard();
    let tip = a11y::tooltip(SEARCH_PLACEHOLDER, chord);
    let open = Rc::new(open);
    let click = Rc::clone(&open);
    let row = div()
        .id("panel.search")
        .role(Role::Button)
        .aria_label(SEARCH_PLACEHOLDER)
        .when_some(chord, |d, chord| d.aria_keyshortcuts(chord.to_string()))
        .track_focus(focus)
        .relative()
        .h(px(zoom.scaled(HEIGHT)))
        .mt(px(MARGIN_TOP))
        .mx(px(MARGIN_X))
        .mb(px(MARGIN_BOTTOM))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(GAP))
        .font(ui_font(400))
        .text_size(px(zoom.scaled(TEXT_SIZE)))
        .text_color(theme::MUTED)
        .hover(|s| s.bg(theme::FILL_HOVER))
        .child(ui_id(icon(Icon::Search, ICON_BOX, theme::MUTED), "panel.search.icon"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SEARCH_PLACEHOLDER),
        )
        .hairlines(theme::Sides::BOTTOM, if ring { theme::FG } else { theme::LINE }, window)
        .tooltip(move |_, cx| tooltip(&tip, cx))
        // Enter and Space act on key down; GPUI's key-up click for them is ignored.
        .on_click(move |event: &ClickEvent, window, cx| {
            if !event.is_keyboard() {
                click(window, cx);
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                cx.stop_propagation();
                open(window, cx);
            }
        });
    ui_focus_id(row, "panel.search", focused)
}
