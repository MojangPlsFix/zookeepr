//! The numbers of the tabs out of sight, at the strip's ends over the tabs (AC-TABS-35; `vm::tabs::edges`): `+4`, with the
//! sign of a hidden tab that asks for the user. A press scrolls to them and leaves the terminal in front as it is; from the
//! keyboard it also moves the focus to the tab it leads to, among which the arrows go on.

use gpui::{
    AnyElement, Context, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::{Tabs, strip_ring, text_width, tooltip, ui_id};
use crate::ui::theme::Hairlines as _;
use crate::{
    ui::{fonts::ui_font, status, theme},
    vm::{
        a11y::Name,
        tabs::{Edge, MORE_GAP, MORE_PADDING_X, More, more_label, more_text, more_width},
    },
};

impl Tabs {
    /// The room a number takes, for all but one of the tabs at most.
    pub(super) fn more_width(&self, title_size: f32, window: &Window) -> f32 {
        let most = self.model.tabs().len().saturating_sub(1);
        more_width(text_width(window, &more_text(most), title_size))
    }

    /// The number `more` in a strip `height` tall, `title_size` px text.
    pub(super) fn more(
        &self,
        more: &More,
        height: f32,
        title_size: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // A frame old, it may name a tab that is gone.
        let tab = self.model.tabs().get(more.tab)?;
        let label = more_label(more, &tab.title);
        let tip = SharedString::from(label.clone());
        let edge = more.edge;
        let sign = more.asks.map(|state| {
            let id = SharedString::from(format!("{}.glyph", edge.id()));
            ui_id(status::glyph(state, id.clone(), cx), id)
        });
        let number = div()
            .flex_none()
            .w(px(more.room))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(MORE_PADDING_X))
            .gap(px(MORE_GAP))
            .whitespace_nowrap()
            .children(sign)
            .child(more_text(more.count));
        let sides = theme::Sides {
            // The tab that ends where it begins has its line there.
            left: edge == Edge::Right && more.span.w <= more.room,
            ..theme::Sides::RIGHT
        };
        let el = div()
            .id(edge.id())
            .size_full()
            .h(px(height))
            // The tabs under it take no press; the wheel still scrolls them.
            .block_mouse_except_scroll()
            .flex()
            .when(edge == Edge::Right, |d| d.justify_end())
            .bg(theme::BG)
            .font(ui_font(400))
            .text_size(px(title_size))
            .text_color(theme::MUTED)
            .hover(|s| s.text_color(theme::FG_STRONG))
            .child(number)
            .hairlines(theme::Sides { bottom: true, ..sides }, theme::LINE, window)
            .tooltip(move |_, cx| tooltip(&tip, cx));
        let (offset, id) = (more.offset, tab.id.clone());
        let at = Edge::BOTH.iter().position(|of| *of == edge)?;
        Some(Self::button(
            el,
            edge.id(),
            Name {
                label: &label,
                chord: None,
            },
            &self.more_focus[at],
            strip_ring,
            window,
            move |this, window, cx| {
                this.frame.borrow_mut().scroll.scroll_to(offset);
                if this.more_focus[at].is_focused(window)
                    && let Some(tab) = this.focus.get(&id)
                {
                    tab.focus(window, cx);
                }
                cx.notify();
            },
            cx,
        ))
    }
}
