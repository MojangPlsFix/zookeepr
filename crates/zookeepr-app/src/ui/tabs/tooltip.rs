//! The strip's tooltips: the hover surface (R12 edge, R15 chord), as the rail's: `#000`, a 1 px `line_strong`
//! edge, 12 px text with the chord and the optional note line in `muted`. A tab's wraps at
//! [`TOOLTIP_MAX_WIDTH`].

use gpui::{
    AnyView, App, AppContext as _, Context, Global, HighlightStyle, IntoElement, ParentElement as _, Render,
    Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::theme::Hairlines as _;
use crate::ui::{fonts::ui_font, root::UiZoom, test_ids::ui_id, theme};
use crate::vm::rail::Tooltip;
use crate::vm::tabs::TOOLTIP_MAX_WIDTH;

/// Tooltip text (`type.roles.secondary` size) and padding (spacing scale 4/8), as the rail's.
const TOOLTIP_SIZE: f32 = 12.0;

pub(crate) fn tooltip(text: &str, cx: &mut App) -> AnyView {
    let tip = Tooltip {
        title: text.to_string(),
        note: None,
    };
    note_tooltip(tip, cx)
}

/// A tooltip with an optional `muted` second line (a status glyph's message, AC-STAT-16).
pub(crate) fn note_tooltip(tip: Tooltip, cx: &mut App) -> AnyView {
    cx.new(|cx| StripTooltip::new(tip, None, cx)).into()
}

/// A tab's tooltip: its whole title, wrapped, over where it is.
pub(super) fn tab_tooltip(tip: Tooltip, cx: &mut App) -> AnyView {
    cx.new(|cx| StripTooltip::new(tip, Some(TOOLTIP_MAX_WIDTH), cx)).into()
}

/// The tooltip of a link in the terminal: `hint` says how to open it or why it does not, under its `address` when that must be told, wrapped like a tab's.
pub(crate) fn link_tooltip(address: Option<String>, hint: String, cx: &mut App) -> AnyView {
    let (title, note) = match address {
        Some(address) => (address, Some(hint)),
        None => (hint, None),
    };
    tab_tooltip(Tooltip { title, note }, cx)
}

/// How often something opened over the window.
#[derive(Default)]
struct Covers(u64);

impl Global for Covers {}

/// Something opened over the window: the tooltips there are now, one of the button that opened it, would stand over it.
pub(crate) fn cover(cx: &mut App) {
    cx.default_global::<Covers>().0 += 1;
}

fn covers(cx: &App) -> u64 {
    cx.try_global::<Covers>().map_or(0, |covers| covers.0)
}

/// The hover surface: the width its text wraps at, and [`covers`] when it came.
pub(super) struct StripTooltip(Tooltip, Option<f32>, u64);

impl StripTooltip {
    fn new(tip: Tooltip, width: Option<f32>, cx: &App) -> StripTooltip {
        StripTooltip(tip, width, covers(cx))
    }
}

impl Render for StripTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.2 != covers(cx) {
            return div().into_any_element();
        }
        let title = StyledText::new(self.0.title.clone()).with_highlights(self.0.chord().map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(theme::MUTED.into()),
                    ..HighlightStyle::default()
                },
            )
        }));
        ui_id(
            div()
                .flex()
                .flex_col()
                .when_some(self.1, |d, width| d.max_w(px(width)))
                .px(px(8.0))
                .py(px(4.0))
                .relative()
                .bg(theme::BG)
                .rounded(px(theme::RADIUS_MAX))
                .font(ui_font(400))
                .text_size(UiZoom::px(cx, TOOLTIP_SIZE))
                .text_color(theme::FG)
                .child(title)
                .children(
                    self.0
                        .note
                        .clone()
                        .map(|note| div().text_color(theme::MUTED).child(note)),
                )
                .hairline_frame(theme::LINE_STRONG, window),
            "tooltip",
        )
        .into_any_element()
    }
}
