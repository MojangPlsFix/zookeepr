//! The strip's tooltips: the hover surface (R12 edge, R15 chord), as the rail's: `#000`, a 1 px `line_strong`
//! edge, 12 px text with the chord and the optional note line in `muted`. A tab's wraps at
//! [`TOOLTIP_MAX_WIDTH`].

use gpui::{
    AnyView, App, AppContext as _, Context, HighlightStyle, IntoElement, ParentElement as _, Render, Styled as _,
    StyledText, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::theme::Hairlines as _;
use crate::ui::{fonts::ui_font, root::UiZoom, test_ids::ui_id, theme};
use crate::vm::links::OPEN_HINT;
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
    cx.new(|_| StripTooltip(tip, None)).into()
}

/// A tab's tooltip: its whole title, wrapped, over where it is.
pub(super) fn tab_tooltip(tip: Tooltip, cx: &mut App) -> AnyView {
    cx.new(|_| StripTooltip(tip, Some(TOOLTIP_MAX_WIDTH))).into()
}

/// The tooltip of a link in the terminal: how to open it, under its `address` when that must be told, wrapped like a tab's.
pub(crate) fn link_tooltip(address: Option<String>, cx: &mut App) -> AnyView {
    let hint = OPEN_HINT.to_owned();
    let (title, note) = match address {
        Some(address) => (address, Some(hint)),
        None => (hint, None),
    };
    tab_tooltip(Tooltip { title, note }, cx)
}

/// The hover surface; the second field is the width its text wraps at.
pub(super) struct StripTooltip(pub(super) Tooltip, pub(super) Option<f32>);

impl Render for StripTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
    }
}
