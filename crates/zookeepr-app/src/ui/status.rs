//! Status glyphs (M3.U10, D27, R10): one agent state painted in a `status.glyph_box` box, shared by the tab strip,
//! the tree rows and the panel lists. What a terminal shows, the roll-ups and whether the spinner turns are decided
//! in `vm/status.rs`; this file paints them.
//!
//! Every glyph but blocked's "!" is an icon asset (D28 as amended 2026-12-17) drawn with `svg()` in the box, so it
//! rasterizes at the device scale. The working glyph is the codicon `loading` outline (U+EB19), a half ring; the
//! font sits its ink box in the em square, which leaves the ring's own centre 474 units (3.2 px at 14 px) below the
//! box centre, so turning the codepoint about its box (the mockups' `rotate()`, c3:35) would swing the arc around
//! and past its box at every step. Its asset (`icons/loading.svg`) is the em square with the ring's centre moved
//! onto the box centre, as the codicon itself draws it (`codicon-loading` turning in place): every pose is the same
//! arc on the same circle, inside the 14 px box. GPUI rotates sprites, not text runs.
//!
//! While the [`Spinner`] global says so the arc turns smoothly ([`spin`], DECISIONS 2026-12-17): GPUI paints it once
//! as an animated sprite and the window moves it before each present, at most `motion.spinner_fps` times a second,
//! without redrawing a view or arming an app timer (AC-STAT-05/06, AC-PERF-03). A window with no working glyph on
//! screen has no animated sprite and presents nothing for it. Otherwise the arc holds `motion.spinner_static_deg`.

use std::time::Duration;

use gpui::{
    App, ElementId, Global, InteractiveElement as _, ParentElement as _, Role, Stateful,
    StatefulInteractiveElement as _, Styled as _, TimedTransformation, Transformation, div, px, radians,
};

use crate::{
    ui::{
        fonts::ui_font,
        icons::{icon, turned},
        theme::{self, StateStyle, StatusGlyph},
    },
    vm::{
        status::{SPINNER_FPS, SPINNER_PERIOD_MS, SPINNER_STATIC_DEG, name},
        tabs::TabStatus,
    },
};

/// Whether working glyphs turn, set by the root view (`vm::status::spinner_turns`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spinner {
    pub turning: bool,
}

impl Global for Spinner {}

impl Spinner {
    pub fn turning(cx: &App) -> bool {
        cx.try_global::<Spinner>().is_some_and(|s| s.turning)
    }
}

/// The arc's pose while it does not turn.
fn still() -> Transformation {
    Transformation::rotate(radians(SPINNER_STATIC_DEG.to_radians()))
}

/// The turning arc: clockwise from the static pose, one turn per `motion.spinner_period_ms` at a constant rate,
/// presented at most `motion.spinner_fps` times a second.
pub fn spin() -> TimedTransformation {
    TimedTransformation::rotation(Duration::from_millis(SPINNER_PERIOD_MS), still()).with_max_fps(SPINNER_FPS as f32)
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

/// `status` centred in a `status.glyph_box` box; the working arc turning while the [`Spinner`] says so. The box is
/// an image named by the state (`Blocked`, `Working`, …): the colour is never the only carrier of the state
/// (AC-A11Y-07).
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
            let turn = if Spinner::turning(cx) { spin() } else { still().into() };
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
