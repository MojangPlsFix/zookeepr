//! The buttons of the app (`metrics.button`, DECISIONS "One look for one thing"): [`button`], a word in a frame, [`word`],
//! a word in a line of text, and [`glyph`], a sign alone, with [`off`] for
//! one that cannot do anything now. Every dialog, page, card and bar draws its buttons here
//! (`ci/test-policy.py`, rule `one-look`), so they look and answer the pointer alike: the fill comes under the pointer,
//! never goes.

use std::panic::Location;

use gpui::{
    AnyElement, AnyView, App, Bounds, Div, Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::icons::Icon;
use crate::ui::fonts::ui_font;
use crate::ui::icons::icon;
use crate::ui::tabs::{keep_focus, tooltip};
use crate::ui::test_ids::ui_focus_id;
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y::Name;

/// `metrics.button.*`.
pub const HEIGHT: f32 = 28.0;
pub const PADDING_X: f32 = 12.0;
/// Between two buttons, and above a row of them.
pub const GAP: f32 = 8.0;
pub const MARGIN_TOP: f32 = 24.0;
/// The height of [`button`] in a bar and of [`word`].
pub const SMALL_HEIGHT: f32 = 24.0;
const WORD_PADDING_X: f32 = 4.0;
const TEXT_SIZE: f32 = 13.0;

/// What a button is for, which its label's weight and colour say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What the dialog or page is there for.
    Main,
    /// Everything beside it, `Cancel` too.
    Plain,
    /// It ends or deletes something.
    Danger,
}

/// A button with a frame. `focused`: it has the keyboard, which its frame shows. The caller gives it what a click does.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: Kind,
    focused: bool,
    window: &Window,
) -> Stateful<Div> {
    let label = label.into();
    let ink = match kind {
        Kind::Danger => theme::ERROR.color,
        Kind::Main => theme::FG_STRONG,
        Kind::Plain if focused => theme::FG_STRONG,
        Kind::Plain => theme::FG,
    };
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .relative()
        .flex_none()
        .h(px(HEIGHT))
        .px(px(PADDING_X))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(theme::RADIUS_MAX))
        .font(ui_font(if kind == Kind::Main { 500 } else { 400 }))
        .text_size(px(TEXT_SIZE))
        .text_color(ink)
        .hover(|s| s.bg(theme::FILL_HOVER))
        .child(label)
        .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
}

/// `copy.tooltip_more`: the `⋯` of a row or a page.
pub const MORE: &str = "More actions";
/// `copy.tooltip_close`: what closes a page also does the key behind it.
pub const CLOSE: &str = "Close  Escape";
/// `metrics.button.glyph`: what of a sign takes a click, however small it is drawn.
pub const GLYPH_SIZE: f32 = 24.0;
const GLYPH_ICON: f32 = 12.0;

/// A button that is a sign alone. The caller gives it the tooltip that says what it does.
pub fn glyph(id: impl Into<SharedString>, name: &'static str, sign: Icon) -> Stateful<Div> {
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(name)
        .relative()
        .size(px(GLYPH_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(theme::FILL_HOVER))
        .child(icon(sign, GLYPH_ICON, theme::MUTED))
}

/// How a sign's button stands that cannot do anything now.
pub struct Off {
    pub id: SharedString,
    /// Its place in the order of `Tab`, which it leaves; the button that can again takes it back with `tab_stop(true)`.
    /// `None` where only what can be used has one.
    pub focus: Option<FocusHandle>,
    pub sign: Icon,
    /// The button's side and the sign's.
    pub size: (f32, f32),
    /// Its tooltip, or its name: what a button that cannot be used is still asked for.
    pub label: SharedString,
}

/// A sign's button that cannot do anything now: its sign is [`theme::DISABLED`], it has no fill under the pointer, takes no
/// press and is no stop of `Tab`, and a screen reader hears that it is disabled. `tip` shows its tooltip.
pub fn off(button: Off, window: &Window, tip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> AnyElement {
    let Off {
        id,
        focus,
        sign,
        size: (size, sign_size),
        label,
    } = button;
    let focused = focus.as_ref().is_some_and(|focus| focus.is_focused(window));
    let named = Name::of(&label);
    let el = keep_focus(div().id(id.clone()))
        .role(Role::Button)
        .aria_label(named.label.to_owned())
        .when_some(named.chord, |d, chord| d.aria_keyshortcuts(chord.to_owned()))
        // A button that had the keyboard as it went off keeps it, so that the keys still go somewhere.
        .when_some(focus, |d, focus| d.track_focus(&focus.tab_stop(false)))
        .relative()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon(sign, sign_size, theme::DISABLED))
        .tooltip(tip);
    ui_focus_id(Disabled(el), id, focused).into_any_element()
}

/// Says of its element that it is disabled, which GPUI's own elements cannot.
struct Disabled(Stateful<Div>);

impl Element for Disabled {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.0)
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        self.0.source_location()
    }

    fn a11y_role(&self) -> Option<Role> {
        self.0.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.0.write_a11y_info(node);
        node.set_disabled();
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.0.prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}

/// The cross at the top right of a page.
pub fn close(id: &'static str) -> Stateful<Div> {
    glyph(id, "Close", Icon::Close).tooltip(|_, cx| tooltip(CLOSE, cx))
}

/// A button without a frame, in the size of the text around it: the actions of a bar, `Update` beside a version.
pub fn word(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    focused: bool,
    window: &Window,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id.into())
        .role(Role::Button)
        .aria_label(label.clone())
        .relative()
        .flex_none()
        .h(px(SMALL_HEIGHT))
        .px(px(WORD_PADDING_X))
        .flex()
        .items_center()
        .rounded(px(theme::RADIUS_MAX))
        .text_color(theme::FG)
        .hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
        .child(label)
        .when(focused, |d| d.child(theme::focus_ring(window)))
}
