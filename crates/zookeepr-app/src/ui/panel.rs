//! The resizable side panel (M1.U4 slot, M1.U25; D26, `layout-c3.html`): the head over the body, a 1 px right
//! hairline, and the drag handle straddling that hairline.
//!
//! Paints only. The width, the drag and its persistence are `vm::panel` and the root view's; the root passes the
//! shown width and the press listener. The handle is a pointer affordance, not a focus stop (AC-PANEL-33): the
//! keyboard reaches the width through the palette action `panel.reset_width`. The head's height and the
//! environment name in it follow the UI zoom, so the head stays level with the tab strip.

use gpui::{
    App, CursorStyle, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};

use crate::ui::theme::Hairlines as _;
use crate::{
    ui::{
        fonts,
        root::{HEAD_HEIGHT, HEAD_PADDING_LEFT, HEAD_PADDING_RIGHT},
        tabs::keep_focus,
        test_ids::ui_id,
        theme,
    },
    vm::{
        metrics::ZoomStep,
        panel::{HANDLE_WIDTH, handle_left},
    },
};

/// `type.roles.panel_head`: 13 px Geist Medium in `colors.fg_strong`.
const HEAD_TEXT_SIZE: f32 = 13.0;
const HEAD_TEXT_WEIGHT: u16 = 500;

/// `type.roles.secondary`: the dev build's label after the name, in `colors.muted`.
const DEV_TEXT_SIZE: f32 = 12.0;
const DEV_TEXT_WEIGHT: u16 = 400;
/// `metrics.panel.dev_label_gap`.
const DEV_LABEL_GAP: f32 = 8.0;

/// Hovered as one: its `⋯` shows then.
pub const HEAD_GROUP: &str = "panel.head";

/// What the `panel.head` shows: the selected environment's name at its left, a dev build's label after it, a tool at its
/// right end (AC-PANEL-02).
pub struct Head<M, T> {
    pub name: Option<SharedString>,
    pub dev: Option<&'static str>,
    /// The environment's `⋯`.
    pub menu: Option<M>,
    pub tool: T,
}

/// The `panel` slot, `width` px wide including its right hairline: the `panel.head` over the `search` row and `body`,
/// the head as tall as the tab strip at UI zoom `zoom`.
pub fn slot(
    width: u32,
    zoom: ZoomStep,
    head: Head<impl IntoElement, impl IntoElement>,
    search: Option<gpui::AnyElement>,
    body: impl IntoElement,
    window: &Window,
) -> impl IntoElement {
    let name = head.name.map(|name| {
        ui_id(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font(fonts::ui_font(HEAD_TEXT_WEIGHT))
                .text_size(px(zoom.scaled(HEAD_TEXT_SIZE)))
                .text_color(theme::FG_STRONG)
                .child(name),
            "panel.head.name",
        )
    });
    let dev = head.dev.map(|label| {
        ui_id(
            div()
                .flex_none()
                .ml(px(DEV_LABEL_GAP))
                .font(fonts::ui_font(DEV_TEXT_WEIGHT))
                .text_size(px(zoom.scaled(DEV_TEXT_SIZE)))
                .text_color(theme::MUTED)
                .child(label),
            "panel.head.dev",
        )
    });
    ui_id(
        // Nothing in it takes the keys by a press but its text field and a row that folds.
        keep_focus(div())
            .w(px(width as f32))
            .h_full()
            .flex_none()
            .relative()
            .flex()
            .flex_col()
            .child(ui_id(
                div()
                    .group(HEAD_GROUP)
                    .relative()
                    .h(px(zoom.scaled(HEAD_HEIGHT)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(HEAD_PADDING_LEFT))
                    .pr(px(HEAD_PADDING_RIGHT))
                    .children(name)
                    .children(dev)
                    .child(div().flex_1())
                    .children(head.menu)
                    .child(head.tool)
                    .hairlines(theme::Sides::BOTTOM, theme::LINE, window),
                "panel.head",
            ))
            .children(search)
            .child(body)
            .hairlines(theme::Sides::RIGHT, theme::LINE, window),
        "panel",
    )
}

/// `panel.resize`: the full-height drag handle over the panel's right hairline, `HANDLE_WIDTH` wide, positioned
/// in window coordinates (the root row is its containing block) so it sits above the work column. `on_press`
/// receives the left press.
pub fn resize_handle(
    width: u32,
    on_press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    ui_id(
        div()
            .id("panel.resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(handle_left(width)))
            .w(px(HANDLE_WIDTH))
            .cursor_col_resize()
            .on_mouse_down(MouseButton::Left, on_press),
        "panel.resize",
    )
}

/// While a panel drag runs (the width or a section splitter), a layer over the whole window, above everything the
/// root draws: the pointer keeps the drag's `cursor` wherever it goes, even past a clamp or in the first frame
/// after a fast move, and what lies under it gets no hover, no cursor of its own and no mouse report (a terminal's
/// mouse tracking). `on_move` and `on_up` receive the pointer's moves and the left release, as the drag needs.
pub fn drag_layer(
    cursor: CursorStyle,
    on_move: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
    on_up: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .cursor(cursor)
        .on_mouse_move(on_move)
        .on_mouse_up(MouseButton::Left, on_up)
}
