//! The strip's tooltips: the hover surface (R12 edge, R15 chord), as the rail's: `#000`, a 1 px `line_strong`
//! edge, 12 px text with the chord and the optional note line in `muted`. A tab's wraps at
//! [`TOOLTIP_MAX_WIDTH`].

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, Global, HighlightStyle, IntoElement, ParentElement as _, Pixels,
    Point, Render, SharedString, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::{mono_font, ui_font},
    root::UiZoom,
    test_ids::ui_id,
    theme,
};
use crate::vm::rail::Tooltip;
use crate::vm::tabs::{HEIGHT, Peek, TOOLTIP_MAX_WIDTH};

/// Tooltip text (`type.roles.secondary` size) and padding (spacing scale 4/8), as the rail's.
const TOOLTIP_SIZE: f32 = 12.0;

pub(crate) fn tooltip(text: &str, cx: &mut App) -> AnyView {
    let tip = Tooltip {
        title: text.to_string(),
        note: None,
    };
    note_tooltip(tip, cx)
}

/// A tooltip that says what `says` does whenever it is drawn.
pub(crate) fn said_tooltip(says: impl Fn() -> Option<SharedString> + 'static, cx: &mut App) -> AnyView {
    cx.new(|_| SaidTooltip(Box::new(says))).into()
}

struct SaidTooltip(Box<dyn Fn() -> Option<SharedString>>);

impl Render for SaidTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0().map(|says| tooltip(&says, cx)))
    }
}

/// A tooltip with an optional `muted` second line (a status glyph's message, AC-STAT-16).
pub(crate) fn note_tooltip(tip: Tooltip, cx: &mut App) -> AnyView {
    cx.new(|_| StripTooltip::new(tip, None)).into()
}

/// `view`, a tooltip of the strip, below the strip: at the pointer it would lie over the tabs beside the one it is about.
pub(super) fn below(view: AnyView, window: &Window, cx: &mut App) -> AnyView {
    // GPUI puts it 1 px under where the pointer is now.
    let push = UiZoom::get(cx).scaled(HEIGHT) - f32::from(window.mouse_position().y) - 1.0;
    cx.new(|_| Below {
        view,
        push: push.max(0.0).ceil(),
    })
    .into()
}

/// What a tooltip leaves free of the window at each side, at least.
const EDGE: f32 = 8.0;
const PADDING_X: f32 = 8.0;

struct Below {
    view: AnyView,
    push: f32,
}

impl Render for Below {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .child(div().h(px(self.push)))
            .child(self.view.clone())
    }
}

/// A tab's tooltip: its whole title, wrapped, over where it is.
pub(super) fn tab_tooltip(tip: Tooltip, cx: &mut App) -> AnyView {
    cx.new(|_| StripTooltip::new(tip, Some(TOOLTIP_MAX_WIDTH))).into()
}

/// [`tab_tooltip`] of terminal `id`, with its last lines once `peek` has them.
pub(super) fn peek_tooltip(tip: Tooltip, id: &str, peek: &Entity<Peek>, cx: &mut App) -> AnyView {
    let (id, peek) = (id.to_owned(), peek.clone());
    cx.new(|cx| {
        cx.observe(&peek, |_, _, cx| cx.notify()).detach();
        StripTooltip {
            peek: Some((id, peek)),
            ..StripTooltip::new(tip, Some(TOOLTIP_MAX_WIDTH))
        }
    })
    .into()
}

/// The tooltip of a link in the terminal: `hint` says how to open it or why it does not, under its `address` when that must be told, wrapped like a tab's.
pub(crate) fn link_tooltip(address: Option<String>, hint: String, cx: &mut App) -> AnyView {
    let (title, note) = match address {
        Some(address) => (address, Some(hint)),
        None => (hint, None),
    };
    tab_tooltip(Tooltip { title, note }, cx)
}

/// Where the pointer was when something opened over the window, until it closes.
struct Covered(Option<Point<Pixels>>);

impl Global for Covered {}

/// Something opened over the window (`true`) or closed. A tooltip that comes while the pointer still rests where it was then
/// is one of the button that opened it, and would stand over it.
pub(crate) fn cover(open: bool, window: &Window, cx: &mut App) {
    cx.set_global(Covered(open.then(|| window.mouse_position())));
}

/// Whether a tooltip that is to be drawn now is one of what is covered ([`cover`]).
pub(crate) fn is_covered(window: &Window, cx: &App) -> bool {
    let covered = cx.try_global::<Covered>().and_then(|covered| covered.0);
    covered == Some(window.mouse_position())
}

/// The hover surface.
struct StripTooltip {
    tip: Tooltip,
    /// The width its text wraps at; without one only a text wider than the window does, such as a long path.
    wrap: Option<f32>,
    /// The terminal whose last lines stand below.
    peek: Option<(String, Entity<Peek>)>,
}

impl StripTooltip {
    fn new(tip: Tooltip, wrap: Option<f32>) -> StripTooltip {
        StripTooltip { tip, wrap, peek: None }
    }

    /// The last lines of the terminal, one below the other.
    fn lines(&self, cx: &App) -> Option<impl IntoElement> {
        let (id, peek) = self.peek.as_ref()?;
        let peek = peek.read(cx);
        (peek.tab == *id && !peek.lines.is_empty()).then(|| {
            let lines = peek.lines.iter().map(|line| {
                // An empty line keeps its height.
                let text = if line.is_empty() { " " } else { line };
                div().whitespace_nowrap().child(SharedString::from(text.to_owned()))
            });
            ui_id(
                div()
                    .pt(px(4.0))
                    .overflow_hidden()
                    .font(mono_font(false))
                    .text_color(theme::MUTED)
                    .children(lines),
                "tooltip.peek",
            )
        })
    }
}

impl Render for StripTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if is_covered(window, cx) {
            return div().into_any_element();
        }
        let room = f32::from(window.viewport_size().width) - 2.0 * EDGE;
        let most = self.wrap.map_or(room, |width| width.min(room));
        let size = UiZoom::get(cx).scaled(TOOLTIP_SIZE);
        let texts = std::iter::once(&*self.tip.title).chain(self.tip.note.as_deref());
        let mut lines = texts.flat_map(str::lines);
        // GPUI breaks a text without blanks only where the width is given.
        let full = lines.any(|line| super::text_width(window, line, size) + 2.0 * PADDING_X > most);
        let title = StyledText::new(self.tip.title.clone()).with_highlights(self.tip.chord().map(|range| {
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
                .max_w(px(most))
                .when(full, |d| d.w(px(most)))
                .px(px(PADDING_X))
                .py(px(4.0))
                .relative()
                .bg(theme::BG)
                .rounded(px(theme::RADIUS_MAX))
                .font(ui_font(400))
                .text_size(UiZoom::px(cx, TOOLTIP_SIZE))
                .text_color(theme::FG)
                .child(title)
                .children(
                    self.tip
                        .note
                        .clone()
                        .map(|note| div().text_color(theme::MUTED).child(note)),
                )
                .children(self.lines(cx))
                .hairline_frame(theme::LINE_STRONG, window),
            "tooltip",
        )
        .into_any_element()
    }
}
