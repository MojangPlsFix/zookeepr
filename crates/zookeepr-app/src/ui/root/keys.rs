//! Key routing: the keymap's global chords, the visible tab's keys, and the capture phase where an open dialog
//! and the palette take their keys first.

use gpui::{Context, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, Window};

use super::RootView;
use crate::ui::{actions, menu};
use crate::vm::a11y::Traverse;
use crate::vm::close::DialogKey;
use crate::vm::keymap::{self, Chord, Focus, Key, PaletteKey, Route};
use crate::vm::palette::{Mode, Outcome};

impl RootView {
    /// Whether a modal page (the Agent skills, the errors) covers the window.
    pub(super) fn page_open(&self) -> bool {
        self.skills.is_some() || self.errors.is_open()
    }

    /// Ctrl shows the link under the pointer in the visible terminal, whatever has the focus.
    pub(super) fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_none()
            && self.palette.is_none()
            && self.menu.is_none()
            && self.ask_view().is_none()
            && !self.terminal_covered()
            && let Some(view) = self.active_tab().and_then(|tab| self.terminal_view(tab))
        {
            view.update(cx, |view, cx| view.modifiers_changed(event, window, cx));
        }
    }

    /// Whether the find line over the visible terminal has the focus.
    pub(super) fn finding(&self, window: &Window, cx: &gpui::App) -> bool {
        self.active_tab()
            .and_then(|tab| self.terminal_view(tab))
            .is_some_and(|view| view.read(cx).find_focused(window, cx))
    }

    pub(super) fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chord) = actions::chord_from_keystroke(&event.keystroke) else {
            return;
        };
        // A global chord is the app's even when its action cannot run now (a quick-launch program off PATH):
        // passed on, the platform would type its character (`!` for US `Ctrl+Shift+1`, `§` for German `3`).
        if let Route::Global(id) = keymap::dispatch(&self.keymap, false, Focus::Terminal, chord) {
            self.run_action(id, window, cx);
            cx.stop_propagation();
            return;
        }
        // Tab and Shift+Tab walk the chrome focus stops (FIXTURES §7.2.1, AC-A11Y-04). The terminal takes them
        // first; the Edit modal, a dialog and the skills page walk their own stops, the palette keeps its query
        // field and the usage popover its one stop.
        let overlay = self.palette.is_some()
            || self.menu.is_some()
            || self.dialog.is_some()
            || self.page_open()
            || self.edit_modal().is_some()
            || self.server_dialog().is_some()
            || self.ask_view().is_some()
            || self.usage.is_some();
        if let Some(step) = Traverse::from_chord(chord)
            && !overlay
        {
            match step {
                Traverse::Next => window.focus_next(cx),
                Traverse::Prev => window.focus_prev(cx),
            }
            cx.stop_propagation();
        }
    }

    /// The visible tab's keys while its view has the focus, taken here before anything else sees them: a tab a
    /// frame has not drawn yet (a new or just selected one) still gets them, and no other tab's input handler
    /// does. A pending tab takes text keys too, since no input handler of its own exists yet.
    fn terminal_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.settings.is_some() || self.files_page_shown() {
            return false;
        }
        let Some(s) = self.session.as_ref() else { return false };
        let Some(id) = s.active.as_deref() else { return false };
        // Another app shows it: the banner says so, and what is typed has nowhere to go but Enter, its button.
        if s.taken().is_some()
            && event.keystroke.key == "enter"
            && !event.keystroke.modifiers.modified()
            && s.mirrors.is_focused(id, window, cx)
        {
            self.take_back(window, cx);
            return true;
        }
        s.mirrors.key(id, event, s.pending.contains(id), window, cx)
    }

    /// A key release goes where its press went: the visible tab's view, while nothing covers it
    /// (win32-input mode needs every release, `TerminalView::release_key`).
    pub(super) fn capture_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        // It presses the button with the focus.
        self.by_hand(cx);
        self.front.pressed = None;
        if self.dialog.is_some()
            || self.palette.is_some()
            || self.menu.is_some()
            || self.ask_view().is_some()
            || self.terminal_covered()
        {
            return;
        }
        let Some(s) = self.session.as_ref() else { return };
        let Some(id) = s.active.as_deref() else { return };
        if s.mirrors.key_up(id, event, window, cx) {
            cx.stop_propagation();
        }
    }

    /// An open dialog takes its keys and swallows every other chord; while the palette is open its keys come
    /// first (palette → global → query field); otherwise the visible tab's view takes its keys.
    pub(super) fn capture_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.strays(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        menu::take(cx);
        self.note_key(event, window, cx);
        self.tell_dropped(event, window, cx);
        if self.ask_key(event, window, cx) || self.menu_key(event, window, cx) {
            return;
        }
        let chord = actions::chord_from_keystroke(&event.keystroke);
        if let Some(dialog) = self.dialog.clone() {
            if let Some(key) = chord.and_then(DialogKey::from_chord) {
                dialog.update(cx, |view, cx| view.handle_key(key, cx));
            }
            cx.stop_propagation();
            return;
        }
        if self.palette.is_none() && (self.skills_key(event, cx) || self.errors_key(event, cx)) {
            return;
        }
        if self.server_key(event, window, cx) || self.edit_key(event, window, cx) {
            return;
        }
        if self.palette.is_none() && self.recording_key(event, cx) {
            return;
        }
        // Enter on a tab whose resume failed starts it fresh (AC-STATE-15); every other key is the terminal's.
        if self.palette.is_none()
            && !self.terminal_covered()
            && chord.is_some_and(|c| c == Chord::bare(Key::Enter))
            && !self.finding(window, cx)
            && self.start_fresh_key(window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.palette.is_none() && self.terminal_key(event, window, cx) {
            self.typed_since = true;
            cx.stop_propagation();
            return;
        }
        let Some(view) = self.palette.clone() else { return };
        let Some(chord) = chord else { return };
        match keymap::dispatch(&self.keymap, true, Focus::Field, chord) {
            Route::Palette(key) => {
                let mode = view.read(cx).palette().mode().clone();
                let outcome = view.update(cx, |view, cx| view.handle_key(key, window, cx));
                self.palette_outcome(&mode, outcome, window, cx);
            }
            Route::Global(id) => {
                self.close_palette(window, cx);
                self.run_action(id, window, cx);
            }
            Route::PaletteQuery if chord == Chord::bare(Key::Backspace) && view.read(cx).palette().is_emptied() => {
                view.update(cx, |view, cx| view.handle_key(PaletteKey::Escape, window, cx));
            }
            Route::PaletteQuery | Route::Field | Route::List(_) | Route::Terminal | Route::Ignore => return,
        }
        cx.stop_propagation();
    }

    /// What a palette key or click ended in, the palette having been in `mode`.
    pub(super) fn palette_outcome(
        &mut self,
        mode: &Mode,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Outcome::Stay | Outcome::Fill(_) => {}
            Outcome::Close => self.close_palette(window, cx),
            Outcome::Run(id) => {
                if !self.run_row(&id, window, cx) {
                    tracing::warn!("palette row {id} has no handler");
                }
            }
            Outcome::Submit(text) => {
                self.close_palette(window, cx);
                self.submit_step(mode, &text, window, cx);
            }
            Outcome::Clone(cloning) => {
                self.close_palette(window, cx);
                self.run_cloning(&cloning, window, cx);
            }
            Outcome::Worktree(command) => {
                self.close_palette(window, cx);
                self.worktree_command(command, window, cx);
            }
        }
    }
}
