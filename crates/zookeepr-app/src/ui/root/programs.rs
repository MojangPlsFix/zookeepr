//! The user's own programs (`[[programs]]` of `config.toml`): their rows in the new-tab menu and their tabs.

use gpui::{Context, Window};

use super::RootView;
use crate::ui::window::AppConfig;
use crate::vm::config::Program;
use crate::vm::palette::PaletteItem;
use crate::vm::{jump, programs, tabs as tabs_vm};

/// The programs of the file.
pub(super) fn own(cx: &gpui::App) -> &[Program] {
    cx.try_global::<AppConfig>()
        .map_or(&[], |config| &config.config().programs)
}

impl RootView {
    /// The new-tab menu's rows: `entries`, then the user's own programs.
    pub(super) fn chooser_items(&self, entries: &[tabs_vm::ChooserEntry], cx: &gpui::App) -> Vec<PaletteItem> {
        let mut items = jump::harness_items(entries, &self.keymap);
        items.extend(programs::rows(own(cx), &self.keymap));
        items
    }

    /// The new-tab menu for the programs the selected environment has now.
    pub(super) fn choose_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let entries = tabs_vm::chooser_entries(s.env().harnesses());
        if let Some(chooser) = tabs_vm::Chooser::new(entries, self.ui.new_tab_kind()) {
            self.open_chooser(chooser, window, cx);
        }
    }

    /// A new tab of the user's program `name` in the current worktree; false when the file has none of that name. One
    /// that cannot start says so like any other tab ([`crate::vm::remove::spawn_failed`]).
    pub(super) fn start_program(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(command) = own(cx).iter().find(|p| p.name == name).map(|p| p.command.clone()) else {
            return false;
        };
        if let Some(path) = self.new_tab_worktree(window, cx) {
            self.open_tab(Some(&path), &command, window, cx);
        }
        true
    }
}
