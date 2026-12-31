//! The one sign behind a tab's title: how its agent stands, or its shell's command.

use gpui::{AnyElement, Context, IntoElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, px};

use super::{Tabs, below, note_tooltip};
use crate::ui::{status, test_ids::ui_id};
use crate::vm::status as status_vm;
use crate::vm::tabs::{TAB_GAP, Tab};

impl Tabs {
    /// The sign of `tab`, with its tooltip.
    pub(super) fn sign(&self, tab: &Tab, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, state) = (&tab.id, tab.status?);
        let tip = status_vm::tooltip(state, tab.msg.as_deref());
        let sign = status::glyph(state, SharedString::from(format!("tabs.tab.glyph:{id}")), cx)
            .ml(px(TAB_GAP))
            .tooltip(move |window, cx| below(note_tooltip(tip.clone(), cx), window, cx))
            .on_hover(cx.listener(Self::hover_control));
        Some(ui_id(sign, format!("tabs.tab.glyph:{id}")).into_any_element())
    }
}
