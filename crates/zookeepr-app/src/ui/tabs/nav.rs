//! Back and forward at the start of the strip (AC-TABS-45). They always stand there, disabled where there is nowhere to go.

use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{Tabs, below, glyph, strip_ring, tooltip};
use crate::icons::Icon;
use crate::ui::button;
use crate::ui::test_ids::ui_id;
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y::{self, Name};
use crate::vm::keymap::Chord;
use crate::vm::tabs::{ADD_BUTTON, ICON_SMALL, TabsEvent};
use crate::vm::trail::Way;

/// `copy.tooltip_nowhere`: of an arrow that leads nowhere now.
const NOWHERE_BACK: &str = "Nowhere to go back to";
const NOWHERE_FORWARD: &str = "Nowhere to go forward to";

/// One arrow: the name of the place it leads to, `None` without one, and its key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrow {
    pub to: Option<String>,
    pub chord: Option<Chord>,
}

/// Back, then forward.
pub type Nav = [Arrow; 2];

impl Tabs {
    pub fn set_nav(&mut self, nav: Nav, cx: &mut Context<Self>) {
        if self.nav != nav {
            self.nav = nav;
            cx.notify();
        }
    }

    /// Both arrows in a strip `height` tall, as the first thing in it.
    pub(super) fn nav(&self, height: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let [back, forward] = &self.nav;
        let [back_focus, forward_focus] = &self.nav_focus;
        let back = Self::arrow(Way::Back, back, back_focus, window, cx);
        let forward = Self::arrow(Way::Forward, forward, forward_focus, window, cx);
        ui_id(
            div()
                .relative()
                .w_full()
                .h(px(height))
                .flex()
                .items_center()
                .child(back)
                .child(forward)
                .hairlines(theme::Sides::RIGHT, theme::LINE, window),
            "tabs.nav",
        )
        .into_any_element()
    }

    fn arrow(way: Way, arrow: &Arrow, focus: &FocusHandle, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (id, sign, word, nowhere) = match way {
            Way::Back => ("tabs.back", Icon::ArrowLeft, "Back", NOWHERE_BACK),
            Way::Forward => ("tabs.forward", Icon::ArrowRight, "Forward", NOWHERE_FORWARD),
        };
        let Some(to) = &arrow.to else {
            let off = button::Off {
                id: id.into(),
                focus: Some(focus.clone()),
                sign,
                size: (ADD_BUTTON, ICON_SMALL),
                label: nowhere.into(),
            };
            return button::off(off, window, move |window, cx| below(tooltip(nowhere, cx), window, cx));
        };
        let tip = SharedString::from(a11y::tooltip(&format!("{word} to {to}"), arrow.chord));
        let shown = tip.clone();
        let el = glyph(sign, ICON_SMALL, theme::MUTED)
            .id(id)
            .size(px(ADD_BUTTON))
            .hover(|s| s.bg(theme::FILL_HOVER))
            .tooltip(move |window, cx| below(tooltip(&shown, cx), window, cx));
        Self::button(
            el,
            id,
            Name::of(&tip),
            &focus.clone().tab_stop(true),
            strip_ring,
            window,
            move |_, _, cx| cx.emit(TabsEvent::Go(way)),
            cx,
        )
    }
}
