//! `term.held`: a quiet line in the lower right corner of the terminal area while a message waits for the line the
//! user is typing, in the shown tab or another one, with what he can do about it (`vm::held_note`).

use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use zookeepr_proto::msg::TerminalInfo;

use super::{EnvConn, RootView, Session, UiZoom};
use crate::ui::theme::Hairlines as _;
use crate::ui::{fonts::ui_font, test_ids::ui_id, theme};
use crate::vm::held_note::{self, Note};
use crate::vm::tabs::TITLE_SIZE;
use crate::vm::zoom_indicator::{PILL_PADDING_X, PILL_PADDING_Y, PILL_TOP};

/// What the button was drawn for: a click does that, whatever the note is about by then.
#[derive(Clone)]
struct Action {
    env: String,
    terminal: String,
    /// The messages go in; else the terminal is shown.
    send: bool,
}

/// The messages that wait in `s`, with `shown` on screen.
pub(super) fn note(s: &Session, shown: Option<&str>) -> Option<Note> {
    let live = |env: &'_ EnvConn| env.state.accepts_input();
    held_note::note(
        s.envs.iter().map(|env| live(env).then_some(env.terminals.as_slice())),
        shown.map(|id| (s.selected, id)),
    )
}

impl RootView {
    /// The line, as a child of the terminal area.
    pub(super) fn held_note(&self, s: &Session, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let note = note(s, s.active.as_deref().filter(|_| !self.terminal_covered()));
        let Some(note) = note else {
            self.held.take();
            return None;
        };
        let env = &s.envs[note.env].spec;
        let text = note.text(|| {
            if note.env != s.selected {
                return Some(format!(" on {}", env.name));
            }
            let label = self.label_of(&env.id, &note.terminal, cx)?;
            Some(format!(" of {label}"))
        });
        let label = if note.here { held_note::SEND } else { held_note::SHOW };
        let verb = if note.here { "send" } else { "show" };
        let id = format!("term.held.{verb}:{}/{}", env.id, note.terminal);
        let now = self.now_ms_at(s, cx);
        let since = match self.held.take() {
            Some((of, since)) if of == id => since,
            _ => now,
        };
        self.held.set(Some((id.clone(), since)));
        let does = Action {
            env: env.id.clone(),
            terminal: note.terminal,
            send: note.here,
        };
        let action = ui_id(
            div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(label)
                .flex_none()
                .text_color(theme::FG)
                .hover(|s| s.text_color(theme::FG_STRONG))
                .child(label)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let settled = this.now_ms(cx) >= since.saturating_add(held_note::SETTLE_MS);
                    // The second click of a double click was meant for the button before.
                    if settled && event.click_count() < 2 {
                        this.held_action(&does, window, cx);
                    }
                })),
            id,
        );
        Some(
            // As wide as the terminal at most: the words give way, not the button.
            div()
                .absolute()
                .bottom(px(PILL_TOP))
                .left(px(PILL_TOP))
                .right(px(PILL_TOP))
                .flex()
                .justify_end()
                .child(ui_id(
                    div()
                        .relative()
                        .occlude()
                        .max_w_full()
                        .overflow_hidden()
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
                        .child(div().min_w_0().truncate().child(text))
                        .child(action)
                        .hairline_frame(theme::LINE_STRONG, window),
                    "term.held",
                ))
                .into_any_element(),
        )
    }

    /// The click on it: lets the messages into the terminal, or shows it.
    fn held_action(&mut self, does: &Action, window: &mut Window, cx: &mut Context<Self>) {
        if !does.send {
            if let Some(target) = self.place_of(&does.env, &does.terminal, cx) {
                self.open_session(target, window, cx);
            }
            return;
        }
        let envs = self.session.as_mut().map(|s| s.envs.iter_mut());
        let Some(env) = envs.and_then(|mut envs| envs.find(|env| env.spec.id == does.env)) else {
            return;
        };
        // Gone meanwhile: his next line there is none of this click's.
        let waits = |t: &TerminalInfo| t.id.as_str() == does.terminal && !t.held.is_empty();
        if env.terminals.iter().any(waits) {
            env.line_empty(&does.terminal);
        }
    }
}
