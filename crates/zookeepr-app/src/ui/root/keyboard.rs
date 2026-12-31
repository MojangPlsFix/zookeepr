//! Where the keyboard focus goes. Without a focused view that is drawn no key reaches the window's root, and so no shortcut
//! works (AC-KEY-17): whoever cannot say where the focus goes leaves it to [`RootView::focus_shown`], and so does GPUI once
//! the focused view is not drawn any more.
//!
//! What opens over the page remembers its invoker, the [`RootView::chrome_focus`] of that moment. A press with the pointer
//! gives a button of the chrome no focus (`ui::tabs::keep_focus`), so what it opened returns the keys to where they were;
//! only a button reached with the keyboard gets them back.

use gpui::{Context, FocusHandle, Focusable as _, KeyDownEvent, Keystroke, MouseDownEvent, Window};

use super::RootView;
use crate::ui::text_input::KEY_CONTEXT;

/// Whether `held` is the key of `pressed` that goes on. The name of a key is what it types, so that of a chord with Shift
/// (`ctrl-!` on X11) is another one once Shift is let go.
fn repeats(held: &Keystroke, pressed: &Keystroke) -> bool {
    let types = |stroke: &Keystroke| stroke.key.chars().count() == 1;
    let chord = pressed.modifiers.control || pressed.modifiers.alt || pressed.modifiers.platform;
    held.key == pressed.key || chord && types(held) && types(pressed)
}

impl RootView {
    /// The focused chrome stop (a rail button, the tree, a tab, …); `None` while the terminal or nothing has focus.
    pub(super) fn chrome_focus(&self, window: &Window, cx: &gpui::App) -> Option<FocusHandle> {
        let focused = window.focused(cx)?;
        let terminal = self
            .active_tab()
            .and_then(|id| self.terminal_view(id))
            .is_some_and(|view| view.focus_handle(cx) == focused);
        (!terminal && focused != self.focus).then_some(focused)
    }

    /// Where the keys belong while something is open over the page: in the topmost of it, as it is drawn.
    pub(super) fn overlay_focus(&self, cx: &gpui::App) -> Option<FocusHandle> {
        let of = |handle: FocusHandle| Some(handle);
        None.or_else(|| of(self.ask_view()?.focus_handle(cx)))
            .or_else(|| of(self.edit_modal()?.focus_handle(cx)))
            .or_else(|| of(self.dialog.as_ref()?.focus_handle(cx)))
            .or_else(|| of(self.server_dialog()?.focus_handle(cx)))
            .or_else(|| of(self.menu()?.focus_handle(cx)))
            .or_else(|| of(self.palette.as_ref()?.focus_handle(cx)))
            .or_else(|| of(self.errors.view()?.focus_handle(cx)))
            .or_else(|| of(self.skills.as_ref()?.focus_handle(cx)))
            .or_else(|| of(self.usage_popover()?.focus_handle(cx)))
    }

    /// The focus to what the user has in front: the topmost thing open, else the settings page, else the page of the
    /// files, else the visible terminal, else the window itself, where the shortcuts work.
    /// What comes by itself leaves the keyboard in what is his.
    pub(super) fn focus_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keeps_keys(window, cx) {
            return;
        }
        self.look_later(cx);
        if let Some(handle) = self.overlay_focus(cx) {
            window.focus(&handle, cx);
            return;
        }
        if let Some(page) = self.settings().cloned() {
            page.update(cx, |page, cx| page.refocus(window, cx));
            return;
        }
        if self.files_page_shown() {
            self.files.page.update(cx, |page, cx| page.refocus(window, cx));
            return;
        }
        let now = cx.background_executor().now();
        let terminal = self.session.as_ref().is_some_and(|s| {
            let Some(id) = s.active.as_deref() else { return false };
            if !s.mirrors.is_focused(id, window, cx) && self.front.hands.missed(id, now) {
                s.mirrors.drop_strays(id, cx);
                self.front.told = false;
            }
            s.mirrors.focus(id, window, cx)
        });
        if !terminal {
            window.focus(&self.focus, cx);
        }
    }

    /// The keyboard to `handle`, of what opens now: whether it may was asked before ([`Self::may_come`], [`Self::may_ask`]).
    pub(super) fn focus_opened(&self, handle: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(handle, cx);
    }

    /// Whether a held key repeats in a field or a terminal into which its own press moved the keyboard: what comes until the next
    /// press is not for that. Keys that go from one thing to the next go on, and so does one whose press was not heard here, as
    /// those are that an input method takes. Over the window a held Enter or Space is one press: it does not answer what it
    /// opened.
    pub(super) fn strays(&mut self, event: &KeyDownEvent, window: &Window, cx: &gpui::App) -> bool {
        let stroke = &event.keystroke;
        let key = &stroke.key;
        if !event.is_held {
            self.front.pressed = Some((stroke.clone(), window.focused(cx)));
            return false;
        }
        let writes = || window.context_stack().iter().any(|at| at.contains(KEY_CONTEXT));
        // `Shift+Enter` in a field writes a line, as every key does that types.
        let types = writes() && (key == "space" || stroke.modifiers.shift);
        if matches!(key.as_str(), "enter" | "space") && !types {
            let over = self.overlay_focus(cx);
            if over.is_some_and(|over| over.contains_focused(window, cx)) {
                return true;
            }
        }
        let walks = matches!(
            key.as_str(),
            "tab" | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown"
        );
        let pressed = self.front.pressed.as_ref();
        let moved = pressed.is_some_and(|(pressed, at)| repeats(stroke, pressed) && *at != window.focused(cx));
        !walks && moved && self.takes_text(window, cx)
    }

    /// Whether what is typed now goes into a field or a terminal, one that only comes included.
    fn takes_text(&self, window: &Window, cx: &gpui::App) -> bool {
        let terminal = self.active_tab().zip(self.session.as_ref());
        let terminal = terminal.is_some_and(|(id, s)| {
            s.mirrors.is_focused(id, window, cx) || s.pending.contains(id) && self.focus.is_focused(window)
        });
        terminal || window.context_stack().iter().any(|at| at.contains(KEY_CONTEXT))
    }

    /// Before anything takes the key: whether he writes or does something ([`crate::vm::stray`]).
    pub(super) fn note_key(&mut self, event: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) {
        self.by_hand(cx);
        self.note_used(cx);
        let stroke = &event.keystroke;
        let m = stroke.modifiers;
        let chord = crate::ui::actions::chord_from_keystroke(stroke);
        if chord.and_then(|chord| self.keymap.action_for(chord)).is_some() {
            self.acted(cx);
            return;
        }
        let active = self.active_tab().map(str::to_owned).zip(self.session.as_ref());
        let terminal = active.filter(|(id, s)| s.mirrors.is_focused(id, window, cx));
        let terminal = terminal.map(|(id, _)| id);
        let boxed = self.files.page.read(cx).writes(window, cx);
        let chorded = m.control || m.alt || m.platform;
        let over = self.overlay_focus(cx).is_some();
        let writes = match stroke.key.as_str() {
            "v" | "x" | "z" => true,
            "enter" | "escape" | "tab" | "up" | "down" | "left" | "right" | "home" | "end" => false,
            _ => !chorded,
        };
        if writes && terminal.is_none() {
            self.note_wrote(window, cx);
        }
        if chorded && terminal.is_none() {
            return;
        }
        let texts = self.palette.is_some();
        let now = cx.background_executor().now();
        let hands = &mut self.front.hands;
        if over {
            // Whatever closes it while he writes in it takes nothing of that into a terminal; his answer opens what he likes.
            match stroke.key.as_str() {
                "enter" | "escape" => hands.came(),
                "space" if !texts => hands.acted(),
                // Going from one of its buttons to the next writes nothing.
                "tab" | "up" | "down" | "left" | "right" | "home" | "end" => hands.acted(),
                _ => hands.wrote(now, None),
            }
            return;
        }
        match stroke.key.as_str() {
            _ if chorded => hands.entered(now),
            "escape" => hands.acted(),
            "enter" if terminal.is_some() => hands.entered(now),
            "enter" | "space" if !boxed && terminal.is_none() => hands.acted(),
            _ => hands.wrote(now, terminal.as_deref()),
        }
    }

    /// Likewise for a press of the pointer: one on the page of the files goes on with what is there.
    pub(super) fn note_press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.by_hand(cx);
        self.note_used(cx);
        // What a press asks a menu for, it says itself.
        crate::ui::menu::take(cx);
        if !(self.files_page_shown() && self.files.page.read(cx).covers(event.position)) {
            self.acted(cx);
        }
    }

    /// Focus back to `invoker` (AC-TERM-08, AC-KEY-07) while it is still drawn and nothing else is open, else to what is
    /// shown.
    pub(super) fn refocus(&mut self, invoker: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        if self.keeps_keys(window, cx) {
            return;
        }
        match invoker.filter(|handle| handle.is_rendered(window) && self.overlay_focus(cx).is_none()) {
            Some(handle) => window.focus(&handle, cx),
            None => self.focus_shown(window, cx),
        }
    }

    /// Focus back to the invoker of the closed palette, dialog or page: the chrome stop it was opened from, else the
    /// terminal, which it no longer covers. One that was open over a page returns to that page.
    pub(super) fn restore_invoker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.push_views(window, cx);
        let invoker = if self.page_open() { None } else { self.invoker.take() };
        self.refocus(invoker, window, cx);
    }
}
