//! The action registry (M1.U19, D29; PLAN §Palette and action registry).
//!
//! Ids equal the CLI/wire method names where both exist (`worktree.create`, `project.add`, `core.stop`,
//! `usage.refresh`); the rest are app-only ids from PLAN §Keybindings. Cut features (DECISIONS §Scope review:
//! jump to most urgent, clear status, send next chord, worktree prune, MRU tab switching) have no entry.
//! Chords come from the [`Keymap`], never from this table, so `[keys]` rebinding moves palette hints too.

use std::borrow::Cow;

use gpui::Keystroke;

use crate::vm::{
    env_chooser::Chooser,
    keymap::{Chord, Key, Keymap},
    palette::PaletteItem,
};

/// Where an action applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctx {
    /// Runs from anywhere (a global chord or the palette).
    Global,
    /// Acts on the focused terminal.
    Terminal,
    /// Acts on the selected row of a focused list.
    List,
    /// Opens a palette step.
    Palette,
}

/// One registry entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionDef {
    pub id: &'static str,
    /// Palette row title (sentence case, R17).
    pub title: &'static str,
    pub ctx: Ctx,
}

const fn def(id: &'static str, title: &'static str, ctx: Ctx) -> ActionDef {
    ActionDef { id, title, ctx }
}

/// Opens the palette; the only action the palette does not list.
pub const PALETTE_OPEN: &str = "palette.open";

/// Every action, in palette order (ties of the scorer keep this order).
pub const ACTIONS: &[ActionDef] = &[
    def(PALETTE_OPEN, "Command palette", Ctx::Global),
    def("tab.new", "New tab…", Ctx::Palette),
    def("tab.close", "Close tab", Ctx::Terminal),
    def("tab.next", "Next tab", Ctx::Global),
    def("tab.prev", "Previous tab", Ctx::Global),
    def("tab.rename", "Rename tab…", Ctx::Palette),
    def("tab.move_left", "Move tab left", Ctx::Terminal),
    def("tab.move_right", "Move tab right", Ctx::Terminal),
    def("worktree.create", "New worktree…", Ctx::Palette),
    def("worktree.next", "Next worktree", Ctx::Global),
    def("worktree.prev", "Previous worktree", Ctx::Global),
    def("worktree.rename", "Rename worktree…", Ctx::List),
    def("worktree.move", "Move worktree to group…", Ctx::Palette),
    def("worktree.remove", "Remove worktree…", Ctx::List),
    def("project.add", "Add project…", Ctx::Palette),
    def("project.goto", "Go to project…", Ctx::Palette),
    def("project.rename", "Edit project…", Ctx::List),
    def("project.remove", "Remove project…", Ctx::List),
    def("group.create", "New group…", Ctx::List),
    def("session.goto", "Go to session…", Ctx::Palette),
    def("panel.search", "Filter projects", Ctx::Global),
    def("sidebar.focus", "Focus projects", Ctx::Global),
    def("agents.focus", "Focus agents", Ctx::Global),
    def("sidebar.toggle", "Toggle panel", Ctx::Global),
    def("panel.reset_width", "Reset panel width", Ctx::Global),
    def("project.move_up", "Move project up", Ctx::List),
    def("project.move_down", "Move project down", Ctx::List),
    def("worktree.move_up", "Move worktree up", Ctx::List),
    def("worktree.move_down", "Move worktree down", Ctx::List),
    def("edit.copy", "Copy", Ctx::Terminal),
    def("edit.paste", "Paste", Ctx::Terminal),
    def("zoom.in", "Zoom in", Ctx::Global),
    def("zoom.out", "Zoom out", Ctx::Global),
    def("zoom.reset", "Reset zoom", Ctx::Global),
    def("usage.refresh", "Refresh usage", Ctx::Global),
    def("config.open", "Open config", Ctx::Global),
    def("config.reload", "Reload config", Ctx::Global),
    def("skills.open", "Manage agent skills", Ctx::Global),
    def("logs.open", "Open logs folder", Ctx::Global),
    def("core.stop", "Quit and stop all terminals", Ctx::Global),
];

/// The rows of the settings palette the rail settings button opens, in order (AC-RAIL-15, D47).
pub const SETTINGS: [&str; 3] = ["config.open", "skills.open", "logs.open"];

/// The registry entry for `id`.
pub fn find(id: &str) -> Option<&'static ActionDef> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// Every action id, for [`Keymap::from_config`].
pub fn ids() -> impl Iterator<Item = &'static str> {
    ACTIONS.iter().map(|a| a.id)
}

fn item(action: &'static ActionDef, keymap: &Keymap) -> PaletteItem {
    PaletteItem {
        id: action.id,
        title: Cow::Borrowed(action.title),
        chord: keymap.chord_for(action.id),
    }
}

/// The `Ctrl+Shift+P` rows: every action except `palette.open`, with chords from `keymap`.
pub fn command_items(keymap: &Keymap) -> Vec<PaletteItem> {
    ACTIONS
        .iter()
        .filter(|a| a.id != PALETTE_OPEN)
        .map(|a| item(a, keymap))
        .collect()
}

/// The `Ctrl+Shift+P` rows with one `Environment: <name>` row per environment after the actions (M1.U17).
/// `chooser` resolves the chosen row's id.
pub fn command_items_with_envs(keymap: &Keymap, chooser: &Chooser) -> Vec<PaletteItem> {
    let mut items = command_items(keymap);
    items.extend(chooser.items());
    items
}

/// The settings palette rows (AC-RAIL-15).
pub fn settings_items(keymap: &Keymap) -> Vec<PaletteItem> {
    SETTINGS
        .iter()
        .filter_map(|id| find(id))
        .map(|a| item(a, keymap))
        .collect()
}

/// A GPUI keystroke as a keymap chord; `None` when it carries the platform or function modifier.
pub fn chord_from_keystroke(keystroke: &Keystroke) -> Option<Chord> {
    let m = keystroke.modifiers;
    if m.platform || m.function {
        return None;
    }
    Some(Chord {
        ctrl: m.control,
        shift: m.shift,
        alt: m.alt,
        key: Key::parse(&keystroke.key)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_cli_methods_where_a_verb_exists() {
        for (i, a) in ACTIONS.iter().enumerate() {
            assert!(ACTIONS.iter().skip(i + 1).all(|b| b.id != a.id), "duplicate {}", a.id);
        }
        for (title, method) in [
            ("New worktree…", "worktree.create"),
            ("Rename worktree…", "worktree.rename"),
            ("Move worktree to group…", "worktree.move"),
            ("Remove worktree…", "worktree.remove"),
            ("Add project…", "project.add"),
            ("Edit project…", "project.rename"),
            ("Remove project…", "project.remove"),
            ("New group…", "group.create"),
            ("Refresh usage", "usage.refresh"),
            ("Quit and stop all terminals", "core.stop"),
        ] {
            assert_eq!(ACTIONS.iter().find(|a| a.title == title).map(|a| a.id), Some(method));
        }
        // Every default binding names a registry action.
        for (id, _) in crate::vm::keymap::DEFAULT_KEYS {
            assert!(find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn close_and_quit_are_registered_actions() {
        let close = find("tab.close").expect("tab.close");
        assert_eq!((close.title, close.ctx), ("Close tab", Ctx::Terminal));
        let quit = find("core.stop").expect("core.stop");
        assert_eq!((quit.title, quit.ctx), ("Quit and stop all terminals", Ctx::Global));
        let keymap = Keymap::defaults();
        assert_eq!(
            keymap.chord_for("tab.close").map(|c| c.to_string()).as_deref(),
            Some("Ctrl+Shift+W")
        );
        assert!(
            keymap.chord_for("core.stop").is_none(),
            "quit-and-stop has no default chord"
        );
        assert!(command_items(&keymap).iter().any(|i| i.id == "core.stop"));
    }

    #[test]
    fn environment_rows_follow_the_actions() {
        use crate::vm::rail::{Distro, EnvState, RailInput, RailModel};
        let envs = RailModel::build(&RailInput {
            native: Some(EnvState::Connected),
            distros: vec![Distro {
                name: "Arch".into(),
                state: EnvState::Stopped,
            }],
            hidden: Vec::new(),
            order: Vec::new(),
            selected: None,
            blocked: Default::default(),
            notes: Default::default(),
            usage: Vec::new(),
        })
        .envs;
        let keymap = Keymap::defaults();
        let items = command_items_with_envs(&keymap, &Chooser::new(&envs));
        let plain = command_items(&keymap).len();
        let titles: Vec<_> = items[plain..].iter().map(|i| i.title.to_string()).collect();
        assert_eq!(titles, ["Environment: Windows", "Environment: Arch"]);
        assert_eq!(items[..plain], command_items(&keymap)[..]);
    }

    #[test]
    fn no_cut_actions() {
        for cut in ["Jump", "urgent", "Clear status", "Send next", "Prune", "Recent"] {
            assert!(ACTIONS.iter().all(|a| !a.title.contains(cut)), "{cut}");
        }
        assert_eq!(find("skills.open").map(|a| a.title), Some("Manage agent skills"));
    }
}
