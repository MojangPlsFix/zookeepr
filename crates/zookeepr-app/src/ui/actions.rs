//! The action registry (M1.U19, D29; PLAN §Palette and action registry).
//!
//! Ids equal the CLI/wire method names where both exist (`worktree.create`, `project.add`, `core.stop`,
//! `usage.refresh`); the rest are app-only ids from PLAN §Keybindings. Cut features (DECISIONS §Scope review:
//! jump to most urgent, clear status, send next chord, worktree prune, MRU tab switching) have no entry.
//! Chords come from the [`Keymap`], never from this table, so `[keys]` rebinding moves palette hints too.
//!
//! Every entry names the milestone that delivers it (ROADMAP, ACCEPTANCE `Milestone`). The palettes list only the
//! actions of [`BUILT`] and earlier, so a later milestone's action (worktrees are M2) is never offered before it
//! works; the keymap keeps every id, so `[keys]` stays valid across milestones.

use std::borrow::Cow;

use gpui::Keystroke;

use crate::vm::{
    env_chooser::Chooser,
    keymap::{Chord, Key, Keymap},
    metrics::ZoomPick,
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

/// A ROADMAP milestone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Milestone {
    M1,
    M2,
    M3,
    M4,
}

/// The last milestone this build delivers: the palettes list its actions and earlier ones.
pub const BUILT: Milestone = Milestone::M1;

/// One registry entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionDef {
    pub id: &'static str,
    /// Palette row title (sentence case, R17).
    pub title: &'static str,
    pub ctx: Ctx,
    /// The milestone that delivers the action.
    pub since: Milestone,
}

impl ActionDef {
    /// Whether this build delivers the action, so a palette may list it.
    pub fn available(&self) -> bool {
        self.since <= BUILT
    }
}

const fn def(id: &'static str, title: &'static str, ctx: Ctx, since: Milestone) -> ActionDef {
    ActionDef { id, title, ctx, since }
}

use Milestone::{M1, M2, M3, M4};

/// Opens the palette; the only action the palette does not list.
pub const PALETTE_OPEN: &str = "palette.open";

/// Every action, in palette order (ties of the scorer keep this order).
///
/// Milestones: tabs, panel, zoom, config and quit (M1.U13, U14, U19, U20, U25), Add project (M1.U22); worktrees,
/// groups, project editing, reordering, filter and Go to project (M2.U1–U5); Go to session, the Agents list and
/// the skills page (M3); usage (M4).
pub const ACTIONS: &[ActionDef] = &[
    def(PALETTE_OPEN, "Command palette", Ctx::Global, M1),
    def("tab.new", "New tab…", Ctx::Palette, M1),
    def("tab.close", "Close tab", Ctx::Terminal, M1),
    def("tab.next", "Next tab", Ctx::Global, M1),
    def("tab.prev", "Previous tab", Ctx::Global, M1),
    def("tab.rename", "Rename tab…", Ctx::Palette, M1),
    def("tab.move_left", "Move tab left", Ctx::Terminal, M1),
    def("tab.move_right", "Move tab right", Ctx::Terminal, M1),
    def("worktree.create", "New worktree…", Ctx::Palette, M2),
    def("worktree.next", "Next worktree", Ctx::Global, M2),
    def("worktree.prev", "Previous worktree", Ctx::Global, M2),
    def("worktree.rename", "Rename worktree…", Ctx::List, M2),
    def("worktree.move", "Move worktree to group…", Ctx::Palette, M2),
    def("worktree.remove", "Remove worktree…", Ctx::List, M2),
    def("project.add", "Add project…", Ctx::Palette, M1),
    def("project.goto", "Go to project…", Ctx::Palette, M2),
    def("project.rename", "Edit project…", Ctx::List, M2),
    def("project.remove", "Remove project…", Ctx::List, M2),
    def("group.create", "New group…", Ctx::List, M2),
    def("session.goto", "Go to session…", Ctx::Palette, M3),
    def("panel.search", "Filter projects", Ctx::Global, M2),
    def("sidebar.focus", "Focus projects", Ctx::Global, M2),
    def("agents.focus", "Focus agents", Ctx::Global, M3),
    def("sidebar.toggle", "Toggle panel", Ctx::Global, M1),
    def("panel.reset_width", "Reset panel width", Ctx::Global, M1),
    def("project.move_up", "Move project up", Ctx::List, M2),
    def("project.move_down", "Move project down", Ctx::List, M2),
    def("worktree.move_up", "Move worktree up", Ctx::List, M2),
    def("worktree.move_down", "Move worktree down", Ctx::List, M2),
    def("edit.copy", "Copy", Ctx::Terminal, M1),
    def("edit.paste", "Paste", Ctx::Terminal, M1),
    def("zoom.in", "Zoom in", Ctx::Global, M1),
    def("zoom.out", "Zoom out", Ctx::Global, M1),
    def("zoom.reset", "Reset zoom", Ctx::Global, M1),
    def("usage.refresh", "Refresh usage", Ctx::Global, M4),
    def("config.open", "Open config", Ctx::Global, M1),
    def("config.reload", "Reload config", Ctx::Global, M1),
    def("skills.open", "Manage agent skills", Ctx::Global, M3),
    def("logs.open", "Open logs folder", Ctx::Global, M1),
    def("core.stop", "Quit and stop all terminals", Ctx::Global, M1),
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

/// The `Ctrl+Shift+P` rows: every [available](ActionDef::available) action except `palette.open`, with chords
/// from `keymap`, then the zoom lists (`Zoom: N %` for the terminal, `UI zoom: N %` for the chrome; the user's
/// 2026-12-14 decision).
pub fn command_items(keymap: &Keymap) -> Vec<PaletteItem> {
    ACTIONS
        .iter()
        .filter(|a| a.id != PALETTE_OPEN && a.available())
        .map(|a| item(a, keymap))
        .chain(ZoomPick::all().map(|pick| PaletteItem {
            id: pick.id(),
            title: Cow::Owned(pick.title()),
            chord: None,
        }))
        .collect()
}

/// The `Ctrl+Shift+P` rows with one `Environment: <name>` row per environment after the actions (M1.U17).
/// `chooser` resolves the chosen row's id.
pub fn command_items_with_envs(keymap: &Keymap, chooser: &Chooser) -> Vec<PaletteItem> {
    let mut items = command_items(keymap);
    items.extend(chooser.items());
    items
}

/// The settings palette rows that this build delivers (AC-RAIL-15: `Manage agent skills` joins in M3).
pub fn settings_items(keymap: &Keymap) -> Vec<PaletteItem> {
    SETTINGS
        .iter()
        .filter_map(|id| find(id))
        .filter(|a| a.available())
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
        use crate::vm::rail::{Distro, EnvState, NativeOs, RailInput, RailModel};
        let envs = RailModel::build(&RailInput {
            native: Some(EnvState::Connected),
            host: NativeOs::Windows,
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
    fn palettes_list_only_the_built_milestones_actions() {
        let keymap = Keymap::defaults();
        let ids: Vec<&str> = command_items(&keymap).iter().map(|i| i.id).collect();
        for a in ACTIONS.iter().filter(|a| a.id != PALETTE_OPEN) {
            assert_eq!(ids.contains(&a.id), a.since <= BUILT, "{} ({:?})", a.id, a.since);
        }
        // Worktrees are M2: M1 offers no worktree action, reorder included.
        assert_eq!(BUILT, Milestone::M1);
        assert!(ids.iter().all(|id| !id.starts_with("worktree.")), "{ids:?}");
        for id in [
            "project.add",
            "tab.new",
            "sidebar.toggle",
            "panel.reset_width",
            "config.open",
            "core.stop",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
        for id in [
            "project.move_up",
            "session.goto",
            "skills.open",
            "usage.refresh",
            "group.create",
        ] {
            assert!(!ids.contains(&id), "{id}");
        }
        assert!(Milestone::M1 < Milestone::M2 && Milestone::M3 < Milestone::M4);
        // The settings palette keeps its order and drops the M3 skills page.
        let settings: Vec<&str> = settings_items(&keymap).iter().map(|i| i.id).collect();
        assert_eq!(settings, ["config.open", "logs.open"]);
    }

    #[test]
    fn zoom_rows_follow_the_actions() {
        let keymap = Keymap::defaults();
        let items = command_items(&keymap);
        let actions = ACTIONS.iter().filter(|a| a.id != PALETTE_OPEN && a.available()).count();
        let zoom = &items[actions..];
        assert_eq!(zoom.len(), 26);
        let row = zoom.iter().find(|i| i.title == "Zoom: 90 %").expect("Zoom: 90 %");
        assert_eq!((row.id, row.chord), ("zoom.terminal.90", None));
        let row = zoom
            .iter()
            .find(|i| i.title == "UI zoom: 125 %")
            .expect("UI zoom: 125 %");
        assert_eq!(row.id, "zoom.ui.125");
        // The chorded actions keep their rows and show the first chord.
        let zoom_in = items.iter().find(|i| i.id == "zoom.in").expect("zoom.in");
        assert_eq!(zoom_in.chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+="));
    }

    #[test]
    fn no_cut_actions() {
        for cut in ["Jump", "urgent", "Clear status", "Send next", "Prune", "Recent"] {
            assert!(ACTIONS.iter().all(|a| !a.title.contains(cut)), "{cut}");
        }
        assert_eq!(find("skills.open").map(|a| a.title), Some("Manage agent skills"));
    }
}
