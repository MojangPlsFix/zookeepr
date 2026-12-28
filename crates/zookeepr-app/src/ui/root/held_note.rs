//! `term.held`: a quiet line in the lower right corner of the terminal area while a message waits for the line the
//! user is typing, in the shown tab or another one, with what he can do about it (`vm::held_note`).

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{RootView, Session, UiZoom};
use crate::ui::theme::Hairlines as _;
use crate::ui::{fonts::ui_font, test_ids::ui_id, theme};
use crate::vm::held_note::{self, Note};
use crate::vm::tabs::TITLE_SIZE;
use crate::vm::zoom_indicator::{PILL_PADDING_X, PILL_PADDING_Y, PILL_TOP};

impl RootView {
    fn held(&self, s: &Session) -> Option<Note> {
        let shown = s.active.as_deref().filter(|_| !self.terminal_covered());
        held_note::note(
            s.envs.iter().map(|env| env.terminals.as_slice()),
            shown.map(|id| (s.selected, id)),
        )
    }

    /// The line, as a child of the terminal area.
    pub(super) fn held_note(&self, s: &Session, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let note = self.held(s)?;
        let label = if note.here { held_note::SEND } else { held_note::SHOW };
        let action = ui_id(
            div()
                .id("term.held.action")
                .role(Role::Button)
                .aria_label(label)
                .text_color(theme::FG)
                .hover(|s| s.text_color(theme::FG_STRONG))
                .child(label)
                .on_click(cx.listener(|this, _, window, cx| this.held_action(window, cx))),
            "term.held.action",
        );
        Some(
            div()
                .absolute()
                .bottom(px(PILL_TOP))
                .right(px(PILL_TOP))
                .child(ui_id(
                    div()
                        .relative()
                        .occlude()
                        .flex()
                        .gap(px(PILL_PADDING_X))
                        .px(px(PILL_PADDING_X))
                        .py(px(PILL_PADDING_Y))
                        .bg(theme::BG)
                        .rounded(px(theme::RADIUS_MAX))
                        .whitespace_nowrap()
                        .font(ui_font(400))
                        .text_size(UiZoom::px(cx, TITLE_SIZE))
                        .text_color(theme::MUTED)
                        .child(note.text)
                        .child(action)
                        .hairline_frame(theme::LINE_STRONG, window),
                    "term.held",
                ))
                .into_any_element(),
        )
    }

    /// The click on it: lets the messages into the tab on screen, or shows the other one.
    fn held_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.session.as_ref().and_then(|s| self.held(s)) else {
            return;
        };
        let Some(env) = self.session.as_mut().and_then(|s| s.envs.get_mut(note.env)) else {
            return;
        };
        if note.here {
            env.line_empty(&note.terminal);
            return;
        }
        let env = env.spec.id.clone();
        if let Some(target) = self.place_of(&env, &note.terminal, cx) {
            self.open_session(target, window, cx);
        }
    }
}
