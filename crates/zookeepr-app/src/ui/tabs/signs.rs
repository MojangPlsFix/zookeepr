//! The signs behind a tab's title: an agent's state, else how the shell's command goes ([`CommandSign`]), and the dot of a tab
//! that printed something nobody looked at. None of the last two moves or draws anything by itself.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::{Tabs, glyph, note_tooltip};
use crate::icons::Icon;
use crate::ui::{status, test_ids::ui_id, theme};
use crate::vm::command_sign::{CommandSign, SIZE};
use crate::vm::status as status_vm;
use crate::vm::tabs::{FRESH_DOT, STATUS_GLYPH, TAB_GAP, TAB_PADDING_X, Tab};

/// `copy.tab_new_output`: the dot's accessible name.
const NEW_OUTPUT: &str = "New output";

impl Tabs {
    /// The sign of `tab`'s agent or command, with its tooltip.
    pub(super) fn sign(&self, tab: &Tab, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = &tab.id;
        if let Some(state) = tab.status {
            let tip = status_vm::tooltip(state, tab.msg.as_deref());
            let sign = status::glyph(state, SharedString::from(format!("tabs.tab.glyph:{id}")), cx)
                .ml(px(TAB_GAP))
                .tooltip(move |_, cx| note_tooltip(tip.clone(), cx))
                .on_hover(cx.listener(Self::hover_control));
            return Some(ui_id(sign, format!("tabs.tab.glyph:{id}")).into_any_element());
        }
        let command = tab.command?;
        let (icon, color) = match command {
            CommandSign::Runs => (Icon::CommandRuns, theme::WORKING.color),
            CommandSign::Worked => (Icon::Check, theme::DONE.color),
            CommandSign::Failed(_) => (Icon::CommandFailed, theme::ERROR.color),
        };
        let tip = command.tooltip();
        let element = format!("tabs.tab.command:{id}");
        let sign = glyph(icon, SIZE, color)
            .id(SharedString::from(element.clone()))
            .size(px(STATUS_GLYPH))
            .ml(px(TAB_GAP))
            .role(Role::Image)
            .aria_label(tip.title.clone())
            .tooltip(move |_, cx| note_tooltip(tip.clone(), cx))
            .on_hover(cx.listener(Self::hover_control));
        Some(ui_id(sign, element).into_any_element())
    }
}

/// The dot in the right padding of tab `id`, which no other sign uses: the tab keeps its width.
pub(super) fn fresh(id: &str) -> AnyElement {
    let element = format!("tabs.tab.fresh:{id}");
    let dot = div()
        .id(SharedString::from(element.clone()))
        .role(Role::Image)
        .aria_label(NEW_OUTPUT)
        .size(px(FRESH_DOT))
        .rounded_full()
        .bg(theme::FG_STRONG);
    div()
        .absolute()
        .right_0()
        .h_full()
        .w(px(TAB_PADDING_X))
        .flex()
        .items_center()
        .justify_center()
        .child(ui_id(dot, element))
        .into_any_element()
}
