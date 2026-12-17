//! Status glyphs (M3.U10, D27, R10): one agent state painted in a `status.glyph_box` box, shared by the tab strip,
//! the tree rows and the panel lists. What a terminal shows, the roll-ups and the spinner step are decided in
//! `vm/status.rs`; this file paints them.
//!
//! Every glyph but blocked's "!" is an icon asset (D28 as amended 2026-12-17) drawn with `svg()` in the box, so it
//! rasterizes at the device scale. The working glyph is the codicon `loading` outline (U+EB19), a half ring; the
//! font sits its ink box in the em square, which leaves the ring's own centre 474 units (3.2 px at 14 px) below the
//! box centre, so turning the codepoint about its box (the mockups' `rotate()`, c3:35) would swing the arc around
//! and past its box at every step. Its asset (`icons/loading.svg`) is the em square with the ring's centre moved
//! onto the box centre, as the codicon itself draws it (`codicon-loading` turning in place): every pose is the same
//! arc on the same circle, inside the 14 px box. GPUI rotates sprites, not text runs. The rotation is the
//! [`Spinner`] global, which the root view steps while a working glyph is visible (AC-STAT-05, AC-PERF-03).

use gpui::{
    App, ElementId, Global, InteractiveElement as _, ParentElement as _, Role, Stateful,
    StatefulInteractiveElement as _, Styled as _, Transformation, div, px, radians,
};

use crate::{
    ui::{
        fonts::ui_font,
        icons::{icon, turned},
        theme::{self, StateStyle, StatusGlyph},
    },
    vm::{status::name, tabs::TabStatus},
};

/// The working glyph's rotation in degrees, set by the root view (`vm::status::spinner_deg`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spinner {
    pub deg: f32,
}

impl Global for Spinner {}

impl Spinner {
    pub fn get(cx: &App) -> f32 {
        cx.try_global::<Spinner>().map_or(0.0, |s| s.deg)
    }
}

/// Colour and glyph of `status`.
pub fn style(status: TabStatus) -> StateStyle {
    match status {
        TabStatus::Working => theme::WORKING,
        TabStatus::Blocked => theme::BLOCKED,
        TabStatus::Done => theme::DONE,
        TabStatus::Idle => theme::IDLE,
        TabStatus::Error => theme::ERROR,
        TabStatus::Resuming => theme::RESUMING,
    }
}

/// `status` centred in a `status.glyph_box` box; the working arc at the [`Spinner`] rotation. The box is an image
/// named by the state (`Blocked`, `Working`, …): the colour is never the only carrier of the state (AC-A11Y-07).
pub fn glyph(status: TabStatus, id: impl Into<ElementId>, cx: &App) -> Stateful<gpui::Div> {
    let style = style(status);
    let size = theme::STATUS_GLYPH_BOX;
    let base = div()
        .id(id)
        .role(Role::Image)
        .aria_label(name(status))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .text_color(style.color);
    match style.glyph {
        StatusGlyph::Icon(asset) if style.animated => {
            let turn = Transformation::rotate(radians(Spinner::get(cx).to_radians()));
            base.child(turned(asset, size, style.color, turn))
        }
        StatusGlyph::Icon(asset) => base.child(icon(asset, size, style.color)),
        StatusGlyph::Text(text) => base
            .font(ui_font(theme::BLOCKED_TEXT_WEIGHT))
            .text_size(px(theme::BLOCKED_TEXT_SIZE))
            .line_height(px(size))
            .child(text),
    }
}
