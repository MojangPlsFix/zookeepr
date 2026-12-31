//! What comes to the front on a command's word or by itself and not by the user's hand: a tab, a page of the files, a
//! question. While something of his is open there it only leaves a sign. Else it waits until he stops typing ([`crate::vm::stray`]). A terminal that came amid his typing all the same drops the
//! rest of it, and he is told.

use std::time::Instant;

use gpui::{AppContext, AsyncWindowContext, Context, FocusHandle, KeyDownEvent, Keystroke, Task, WeakEntity, Window};

use super::RootView;
use super::focus::Focus;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::setup::Offer;
use crate::vm::stray::{Hands, Places, Since, Turn};
use crate::vm::trust::Asked;

const DROPPED: &str = "This came to the front while you were typing. The keys you pressed since then were not used.";

const ASKS_LATER: &str = "A question waits for you. It opens once you leave the field you write in.";

/// Brings something to the front, or with `false` only leaves a sign where the user finds it.
pub(super) type Come = Box<dyn FnOnce(&mut RootView, bool, &mut Window, &mut Context<RootView>)>;

#[derive(Default)]
pub(super) struct Front {
    waits: Option<(Come, Instant)>,
    /// Looks again when he may have stopped.
    timer: Option<Task<()>>,
    pub(super) hands: Hands,
    /// The key that went down last, until one comes up, and where the keyboard was then ([`RootView::strays`]).
    pub(super) pressed: Option<(Keystroke, Option<FocusHandle>)>,
    /// What he did since he asked a core for something that comes to the front.
    since: Since<FocusHandle>,
    /// Likewise since he asked for anything: a question about it may open where he is still at that.
    since_any: Since<FocusHandle>,
    /// What runs now is his doing ([`RootView::by_hand`]). Else it is an answer, an event, a command or a timer.
    by_hand: bool,
    /// A question that came by itself waits until he leaves the field he writes in, and he was told.
    asks_later: bool,
    /// What the last tab that was to come to the front did, for the command that asked.
    pub(super) came_as: Option<Asked>,
    /// He was told that his keys go nowhere.
    pub(super) told: bool,
}

/// What he asks a core for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wants {
    /// Something that comes to the front: a worktree, a project, a tab, a list.
    Front,
    /// Something that is done where it is, after a question at most.
    Deed,
}

/// How a task or a deferred turn reaches the root: what it does there, he does not do.
pub(super) trait ByItself {
    fn by_itself<R>(
        &self,
        cx: &mut impl AppContext,
        does: impl FnOnce(&mut RootView, &mut Context<RootView>) -> R,
    ) -> gpui::Result<R>;

    /// In a window.
    fn by_itself_in<R>(
        &self,
        cx: &mut AsyncWindowContext,
        does: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>) -> R,
    ) -> gpui::Result<R>;
}

impl ByItself for WeakEntity<RootView> {
    fn by_itself<R>(
        &self,
        cx: &mut impl AppContext,
        does: impl FnOnce(&mut RootView, &mut Context<RootView>) -> R,
    ) -> gpui::Result<R> {
        self.update(cx, |root, cx| {
            root.by_itself();
            does(root, cx)
        })
    }

    fn by_itself_in<R>(
        &self,
        cx: &mut AsyncWindowContext,
        does: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>) -> R,
    ) -> gpui::Result<R> {
        self.update_in(cx, |root, window, cx| {
            root.by_itself();
            does(root, window, cx)
        })
    }
}

impl Front {
    pub(super) fn is_waiting(&self) -> bool {
        self.waits.is_some()
    }
}

impl RootView {
    /// What runs from here on is an answer, an event, a command or a timer: it takes nothing that is his
    /// ([`Self::has_his`]). So is whatever says nothing; this only ends at once what he did in the same moment.
    pub(super) fn by_itself(&mut self) {
        self.front.by_hand = false;
    }

    /// He does something: what runs from here on, with all the events it leads to, is his doing. Only what hears him says so:
    /// the keys, the pointer, an input method, a screen reader (which presses), a click on a notification or in the tray, a
    /// second start of the app, the way to its window.
    pub(super) fn by_hand(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.front.by_hand, true) {
            return;
        }
        // Not before all of that is done, for a task never runs in the middle of it.
        cx.spawn(async move |this, cx| {
            // The root may be gone.
            // his-hand: this ends it.
            let _ = this.update(cx, |root, _| root.by_itself());
        })
        .detach();
    }

    /// What the harness calls next is his doing, though no key or press led there.
    #[cfg(feature = "ui-test")]
    pub fn hand(&mut self, cx: &mut Context<Self>) -> &mut Self {
        self.by_hand(cx);
        self
    }

    /// `does` is what he did a moment ago, which waited for an answer: an Enter in a step, `Quit`.
    pub(super) fn as_his<R>(&mut self, does: impl FnOnce(&mut Self) -> R) -> R {
        let before = std::mem::replace(&mut self.front.by_hand, true);
        let done = does(self);
        self.front.by_hand = before;
        done
    }

    /// Whether what runs now is his doing.
    pub(in crate::ui) fn is_by_hand(&self) -> bool {
        self.front.by_hand
    }

    /// The door to the front: whether what runs now may put something else there, or the keyboard elsewhere. What he does
    /// himself may, and anything else while nothing is his.
    pub(super) fn may_come(&self, window: &Window, cx: &gpui::App) -> bool {
        self.is_by_hand() || !self.has_his(window, cx)
    }

    /// Whether what runs now may ask him something, or open a step again.
    pub(super) fn may_ask(&self, window: &Window, cx: &gpui::App) -> bool {
        self.is_by_hand() || !self.is_since(&self.front.since_any, window, cx)
    }

    /// Whether a question that opens on its own may do so now, whatever led here: a step he closed is no yes to a question.
    /// Not while he types, and then it is looked at again; nor while the keyboard is in a field he has written in since he
    /// asked for something, and then a notice says so until he leaves the field.
    pub(super) fn may_question(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.is_writing(window, cx) {
            if !std::mem::replace(&mut self.front.asks_later, true) {
                self.notice = Some(Notice::new(NoticeKind::Info, ASKS_LATER.to_owned()));
                cx.notify();
            }
            return false;
        }
        !self.is_typing(window, cx)
    }

    fn is_writing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.front.since_any.is_written(window.focused(cx).as_ref())
    }

    /// Whether something waits to be asked, whatever is open.
    fn is_question_due(&self, cx: &gpui::App) -> bool {
        self.asks_now().is_some()
            || self.waits_for_set_up().is_some()
            || self.command_wants_set_up(cx).is_some()
            || self.has_unanswered()
            || matches!(self.setup_offer(cx), Some(Offer::Question { .. }))
    }

    /// After every change of the root: a question that waited for him to leave his field opens, or nobody asks it any more.
    pub(super) fn follow_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.front.asks_later || self.is_writing(window, cx) && self.is_question_due(cx) {
            return;
        }
        self.front.asks_later = false;
        self.notice.take_if(|notice| notice.text == ASKS_LATER);
        cx.notify();
        self.open_waiting(window, cx);
    }

    /// He connects a server: what its `ssh` asks is what he waits for, wherever he wrote before.
    pub(super) fn note_connects(&mut self) {
        self.front.since_any.waits();
    }

    /// He uses what has the keyboard. The settings he asked from are his again by that.
    pub(super) fn note_used(&mut self, cx: &mut Context<Self>) {
        if self.settings.is_some() && self.overlay_focus(cx).is_none() {
            self.front.since.uses_settings();
            self.front.since_any.uses_settings();
        }
        self.look_later(cx);
    }

    /// The keyboard may leave the field a question waits for.
    pub(super) fn look_later(&self, cx: &mut Context<Self>) {
        if self.front.asks_later {
            cx.notify();
        }
    }

    /// Whether the keyboard stays where it is: in something that is his, against what comes by itself.
    pub(super) fn keeps_keys(&self, window: &Window, cx: &gpui::App) -> bool {
        let over = self.overlay_focus(cx).map(|handle| handle.contains_focused(window, cx));
        let settings = || self.settings().map(|page| page.read(cx).has_keys(window, cx));
        let there = over.or_else(settings).unwrap_or_else(|| self.in_field(window, cx));
        there && !self.may_come(window, cx)
    }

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
        self.covered() || self.overlay_focus(cx).is_some() || self.in_text(window, cx)
    }

    /// Whether the keyboard is in the find line of the terminal in front, or of the page of the files.
    fn in_find_line(&self, window: &Window, cx: &gpui::App) -> bool {
        self.finding(window, cx) || self.files.page.read(cx).finds(window, cx)
    }

    fn in_text(&self, window: &Window, cx: &gpui::App) -> bool {
        self.in_find_line(window, cx)
            || self.files.page.read(cx).writes(window, cx)
            || self.files.list.read(cx).is_finding(window, cx)
            || self.projects.read(cx).filter_focused(window, cx)
    }

    fn places(&self, window: &Window, cx: &gpui::App) -> Places {
        Places {
            settings: self.settings.is_some(),
            find: self.in_find_line(window, cx),
        }
    }

    /// He asks a core for something: what he does from now on is his, where he asks from is not.
    pub(super) fn note_asked(&mut self, wants: Wants, window: &Window, cx: &gpui::App) {
        let places = self.places(window, cx);
        self.front.since_any.asked(places);
        // A deed that is asked for meanwhile does not give up what he wrote while something is still to come.
        if wants == Wants::Front {
            self.typed_since = false;
            self.front.since.asked(places);
        }
    }

    /// He writes in the field that has the keyboard.
    pub(super) fn note_wrote(&mut self, window: &Window, cx: &gpui::App) {
        if self.overlay_focus(cx).is_none() && self.in_field(window, cx) {
            let field = window.focused(cx);
            self.front.since.wrote(field.clone());
            self.front.since_any.wrote(field);
        }
    }

    /// He changed the text of the field or the terminal with the keyboard, and the root heard no key for it.
    pub(super) fn note_composed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.by_hand(cx);
        self.note_used(cx);
        self.note_wrote(window, cx);
        let active = self.active_tab().map(str::to_owned).zip(self.session.as_ref());
        let terminal = active.filter(|(id, s)| s.mirrors.is_focused(id, window, cx));
        let terminal = terminal.map(|(id, _)| id);
        let now = cx.background_executor().now();
        self.front.hands.wrote(now, terminal.as_deref());
    }

    /// Whether what he asked for before would take something away from him that he has opened or written since. The one
    /// answer to that, for whatever an answer of a core brings to the front.
    pub(super) fn has_his(&self, window: &Window, cx: &gpui::App) -> bool {
        self.is_since(&self.front.since, window, cx)
    }

    fn is_since(&self, since: &Since<FocusHandle>, window: &Window, cx: &gpui::App) -> bool {
        let focused = window.focused(cx);
        let places = self.places(window, cx);
        self.overlay_focus(cx).is_some() || since.is_elsewhere(places, focused.as_ref())
    }

    /// After every change of the root.
    pub(super) fn follow_since(&mut self, window: &Window, cx: &gpui::App) {
        let places = self.places(window, cx);
        self.front.since.follow(places);
        self.front.since_any.follow(places);
    }

    /// Whether the keyboard is in a field beside the terminal, or on the settings page.
    pub(super) fn in_field(&self, window: &Window, cx: &gpui::App) -> bool {
        self.settings.is_some() || self.in_text(window, cx)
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
            let _ = this.by_itself_in(cx, |this, window, cx| {
                this.bring_waiting(window, cx);
                this.open_waiting(window, cx);
                cx.notify();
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
        self.by_hand(cx);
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
