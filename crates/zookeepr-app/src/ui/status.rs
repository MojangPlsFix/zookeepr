//! Status glyphs (M3.U10, D27, R10): one agent state painted in a `status.glyph_box` box, shared by the tab strip,
//! the tree rows and the panel lists. What a terminal shows, the roll-ups and the spinner step are decided in
//! `vm/status.rs`; this file paints them.
//!
//! The working glyph is the codicon `loading` outline taken from the embedded Symbols Nerd Font Mono (U+EB19),
//! drawn as an SVG so it can turn: GPUI rotates sprites, not text runs. The outline is a half ring; the font sits
//! its ink box in the em square, which leaves the ring's own centre 474 units (3.2 px at 14 px) below the box
//! centre, so turning the codepoint about its box (the mockups' `rotate()`, c3:35) swings the arc around and past
//! its box at every step. The view box is the em square with the ring's centre moved onto the box centre, as the
//! codicon itself draws it (`codicon-loading` turning in place): every pose is the same arc on the same circle,
//! inside the 14 px box. The rotation is the [`Spinner`] global, which the root view steps while a working glyph is
//! visible (AC-STAT-05, AC-PERF-03).

use gpui::{
    App, ElementId, Global, InteractiveElement as _, ParentElement as _, Role, Stateful,
    StatefulInteractiveElement as _, Styled as _, Transformation, div, px, radians, svg,
};

use crate::{
    ui::{
        fonts::ui_font,
        theme::{self, StateStyle, StatusGlyph},
    },
    vm::{status::name, tabs::TabStatus},
};

/// The `cod-loading` outline of `SymbolsNerdFontMono-Regular.ttf` (2048 units per em; codicons, CC-BY-4.0, see
/// THIRD-PARTY-NOTICES), flipped into SVG coordinates with its ring's centre (1024, 140 in font units) on the view
/// box centre: `y' = 1164 − y`.
const LOADING_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2048 2048"><path transform="matrix(1 0 0 -1 0 1164)" d="M1958 60Q1922 60 1899 83Q1876 106 1876 140Q1876 370 1758 564Q1639 760 1444 878Q1249 996 1020.5 996Q792 996 598 878Q402 760 284 564Q164 369 164 140Q164 106 141 83Q118 60 84 60Q48 60 24 82Q0 104 0 140Q0 422 138 656Q274 888 506 1028Q736 1168 1020 1168Q1304 1168 1534 1028Q1767 888 1908 656Q2048 425 2048 140Q2039 106 2016 82Q1992 60 1958 60Z"/></svg>"#;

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
    if style.animated {
        let turn = Transformation::rotate(radians(Spinner::get(cx).to_radians()));
        return base.child(
            svg()
                .data(LOADING_SVG)
                .size(px(size))
                .text_color(style.color)
                .with_transformation(turn),
        );
    }
    match style.glyph {
        StatusGlyph::Icon(c) => base
            .font(ui_font(400))
            .text_size(px(size))
            .line_height(px(size))
            .child(c.to_string()),
        StatusGlyph::Text(text) => base
            .font(ui_font(theme::BLOCKED_TEXT_WEIGHT))
            .text_size(px(theme::BLOCKED_TEXT_SIZE))
            .line_height(px(size))
            .child(text),
    }
}
