//! The settings page in the root (AC-CONFIG-07..14): opening it from the rail's gear or `settings.open`, what closes
//! it, the changes it asks for and the keys while it records a shortcut.
//!
//! The page takes the terminal's place in the work column and is not modal: the global chords and the palette work
//! over it. Showing a tab, a worktree or an environment closes it.

use gpui::{AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, Window};
use toml::Value;

use super::RootView;
use crate::ui::actions;
use crate::ui::settings::{SettingsEvent, SettingsView};
use crate::ui::window::AppConfig;
use crate::vm::config::keys_path;
use crate::vm::keymap::{Chord, Key};
use crate::vm::rail::wsl_env_id;
use crate::vm::settings::shortcuts::Shortcuts;
use crate::vm::settings::{Input, Page};

/// The open page.
pub(super) struct OpenSettings {
    pub(super) view: Entity<SettingsView>,
    /// Where the focus returns.
    invoker: Option<FocusHandle>,
}

/// Every action a shortcut can be set for, with its title.
fn action_titles() -> Vec<(&'static str, &'static str)> {
    actions::ACTIONS.iter().map(|a| (a.id, a.title)).collect()
}

impl RootView {
    /// The open settings page.
    pub fn settings(&self) -> Option<&Entity<SettingsView>> {
        self.settings.as_ref().map(|open| &open.view)
    }

    /// The rail's gear: opens the page, or closes the open one.
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.close_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

    /// `settings.open`: opens the page, or puts the focus back on the open one.
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.refocus(window, cx));
            return;
        }
        let Some(page) = self.build_settings(cx) else { return };
        let invoker = self.chrome_focus(window, cx);
        let view = cx.new(|cx| SettingsView::new(page, cx));
        cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Close => this.close_settings(window, cx),
                SettingsEvent::Run(action) => {
                    this.run_action(action, window, cx);
                }
                SettingsEvent::Set { path, value } => this.change_setting(path, value.as_ref(), cx),
            },
        )
        .detach();
        view.update(cx, |view, cx| view.focus_first(window, cx));
        self.settings = Some(OpenSettings { view, invoker });
        self.settings_shown(window, cx);
    }

    /// Escape, the close button or the gear again: the focus returns to where the page was opened from.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.settings.take() else { return };
        self.settings_shown(window, cx);
        self.refocus(open.invoker, window, cx);
    }

    /// A terminal is shown in the page's place; the focus is the caller's.
    pub(super) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.take().is_some() {
            self.settings_shown(window, cx);
        }
    }

    /// The gear's fill and what the cores hear is visible follow the page.
    fn settings_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_rail(cx);
        self.push_views(window, cx);
        if self.settings.is_none() {
            // What waited for the page to close asks next.
            cx.defer_in(window, |this, window, cx| this.open_waiting(window, cx));
        }
        cx.notify();
    }

    fn build_settings(&self, cx: &gpui::App) -> Option<Page> {
        let config = cx.try_global::<AppConfig>()?;
        let distros: Vec<String> = config.distros().iter().map(|d| wsl_env_id(&d.name)).collect();
        Some(Page::build(&Input {
            config: config.config(),
            is_set: &|path| config.loader().is_set(path),
            problems: config.problems(),
            broken: config.loader().broken(),
            distros: &distros,
            actions: &action_titles(),
            keymap: &self.keymap,
        }))
    }

    /// The file was read again, or the environments changed: the open page shows them.
    pub(super) fn sync_settings(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.settings().cloned() else { return };
        if let Some(page) = self.build_settings(cx) {
            view.update(cx, |view, cx| view.set_page(page, cx));
        }
    }

    /// Writes the key at `path` and puts it in force like an edit by hand; the row says why when it cannot.
    fn change_setting(&mut self, path: &str, value: Option<&Value>, cx: &mut Context<Self>) {
        let clash = path.strip_prefix(&keys_path("")).filter(|_| value.is_none());
        let clash = clash.and_then(|action| self.shortcuts(cx, |s| s.reset_clash(action)));
        let result = match clash {
            Some(clash) => Err(clash),
            None => AppConfig::change(cx, path, value).map_err(|why| format!("Not saved: {why}")),
        };
        match result {
            Ok(()) => self.push_settings(AppConfig::get(cx)),
            Err(why) => {
                if let Some(view) = self.settings().cloned() {
                    view.update(cx, |view, cx| view.refuse(path, format!("{why}."), cx));
                }
            }
        }
    }

    fn shortcuts<R>(&self, cx: &gpui::App, ask: impl FnOnce(&Shortcuts<'_>) -> R) -> R {
        ask(&Shortcuts {
            keys: &AppConfig::get(cx).config().keys,
            layout: self.keymap.layout(),
            actions: &action_titles(),
        })
    }

    /// While the page records a shortcut every key is its: Escape cancels, a chord is checked and saved, and no action
    /// runs. True when the key was taken.
    pub(super) fn recording_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.settings().cloned() else {
            return false;
        };
        let Some(action) = view.read(cx).recording() else {
            return false;
        };
        cx.stop_propagation();
        // The key that started it may still be down; a modifier alone is no chord yet.
        let Some(chord) = actions::chord_from_keystroke(&event.keystroke).filter(|_| !event.is_held) else {
            return true;
        };
        if chord == Chord::bare(Key::Escape) {
            view.update(cx, |view, cx| view.stop_recording(cx));
            return true;
        }
        match self.shortcuts(cx, |s| s.pressed(action, chord)) {
            Ok(text) => {
                view.update(cx, |view, cx| view.stop_recording(cx));
                if let Some(text) = text {
                    self.change_setting(&keys_path(action), Some(&Value::String(text)), cx);
                }
            }
            Err(why) => view.update(cx, |view, cx| view.refuse(&keys_path(action), format!("{why}."), cx)),
        }
        true
    }
}
