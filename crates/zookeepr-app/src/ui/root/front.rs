//! What comes to the front on a command's word or by itself and not by the user's hand: a tab, a page of the files, a
//! question. While something of his is open there it only leaves a sign. Else it waits until he stops typing ([`crate::vm::stray`]). A terminal that came amid his typing all the same drops the
//! rest of it, and he is told.

use std::time::Instant;

use gpui::{Context, KeyDownEvent, Task, Window};

use super::RootView;
use super::focus::Focus;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::stray::{Hands, Turn};
use crate::vm::trust::Asked;

const DROPPED: &str = "This came to the front while you were typing. The keys you pressed since then were not used.";

/// Brings something to the front, or with `false` only leaves a sign where the user finds it.
pub(super) type Come = Box<dyn FnOnce(&mut RootView, bool, &mut Window, &mut Context<RootView>)>;

#[derive(Default)]
pub(super) struct Front {
    waits: Option<(Come, Instant)>,
    /// Looks again when he may have stopped.
    timer: Option<Task<()>>,
    pub(super) hands: Hands,
    /// What the last tab that was to come to the front did, for the command that asked.
    pub(super) came_as: Option<Asked>,
    /// He was told that his keys go nowhere.
    pub(super) told: bool,
}

impl Front {
    pub(super) fn is_waiting(&self) -> bool {
        self.waits.is_some()
    }
}

impl RootView {
    /// `come` runs once the user does not type: now, in a moment, or as a sign alone when he goes on.
    pub(super) fn bring(&mut self, come: Come, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some((before, _)) = self.front.waits.replace((come, now)) {
            before(self, false, window, cx);
        }
        self.bring_waiting(window, cx);
    }

    fn bring_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some((come, since)) = self.front.waits.take() else {
            return;
        };
        if self.is_his(window, cx) {
            come(self, false, window, cx);
            return;
        }
        match self.front.hands.turn(since, now) {
            Turn::Wait => {
                self.front.waits = Some((come, since));
                self.look_again(window, cx);
            }
            Turn::Never => come(self, false, window, cx),
            Turn::Now => come(self, true, window, cx),
        }
    }

    /// The user started the app again: its window comes whatever is open in it, and that stays open. A tab the start names
    /// comes when nothing is; else it gets its mark.
    pub(super) fn started_again(&mut self, focus: Focus, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.came(cx);
        match window {
            Some(window) if self.is_his(window, cx) => {
                self.raise(window);
                self.sign(&focus, cx);
                self.refresh_tabs(window, cx);
            }
            window => {
                self.focus_asked(focus, window, cx);
            }
        }
    }

    /// Whether something of his is open over the terminal, or he writes beside it: a command does not take that away, however
    /// long he thinks.
    pub(super) fn is_his(&self, window: &Window, cx: &gpui::App) -> bool {
        self.covered()
            || self.overlay_focus(cx).is_some()
            || self.finding(window, cx)
            || self.files.page.read(cx).writes(window, cx)
            || self.files.list.read(cx).is_finding(window, cx)
            || self.projects.read(cx).filter_focused(window, cx)
    }

    /// Whether he has a step, a window or a menu open.
    pub(super) fn has_open(&self) -> bool {
        self.palette.is_some()
            || self.menu.is_some()
            || self.dialog.is_some()
            || self.edit_modal().is_some()
            || self.server_dialog().is_some()
            || self.ask_view().is_some()
    }

    /// Whether he has something open or writes beside the terminal, which what he asked for before would take away.
    pub(super) fn has_his(&self, window: &Window, cx: &gpui::App) -> bool {
        self.has_open()
            || self.files.page.read(cx).writes(window, cx)
            || self.files.list.read(cx).is_finding(window, cx)
            || self.projects.read(cx).filter_focused(window, cx)
    }

    /// Whether something that opens by itself has to wait because the user types; it is then looked at again.
    pub(super) fn is_typing(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let typing = self.front.hands.busy(cx.background_executor().now()).is_some();
        if typing {
            self.look_again(window, cx);
        }
        typing
    }

    fn look_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(wait) = self.front.hands.rest(cx.background_executor().now()) else {
            return;
        };
        self.front.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // The window may be gone: what waits comes with the next one.
            let _ = this.update_in(cx, |this, window, cx| {
                this.bring_waiting(window, cx);
                this.open_waiting(window, cx);
            });
        }));
    }

    /// He did something: whatever comes to the front now is his, and hears him.
    pub(super) fn acted(&mut self, cx: &mut Context<Self>) {
        self.front.hands.acted();
        self.hear(cx);
    }

    /// Likewise from outside the window: a click on a notification or in the tray, a second start of the app, the window
    /// he went to.
    pub(super) fn came(&mut self, cx: &mut Context<Self>) {
        self.front.hands.came();
        self.hear(cx);
    }

    fn hear(&self, cx: &mut Context<Self>) {
        if let Some((id, s)) = self.active_tab().zip(self.session.as_ref()) {
            s.mirrors.hear(id, cx);
        }
    }

    /// Tells him once that the keys he types into the terminal in front go nowhere.
    pub(super) fn tell_dropped(&mut self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        let m = event.keystroke.modifiers;
        let active = self.active_tab().zip(self.session.as_ref());
        let deaf = active.is_some_and(|(id, s)| s.mirrors.is_focused(id, window, cx) && s.mirrors.is_deaf(id, cx));
        if deaf && !(m.control || m.alt || m.platform) && !std::mem::replace(&mut self.front.told, true) {
            self.notice = Some(Notice::new(NoticeKind::Info, DROPPED.to_owned()));
            cx.notify();
        }
    }
}
