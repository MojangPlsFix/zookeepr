//! The action registry (M1.U19, D29; PLAN §Palette and action registry).
//!
//! Ids equal the CLI/wire method names where both exist (`worktree.create`, `project.add`, `core.stop`,
//! `usage.refresh`); the rest are app-only ids from PLAN §Keybindings. Cut features (DECISIONS §Scope review:
//! jump to most urgent, clear status, send next chord, worktree prune, MRU tab switching) have no entry.
//! Chords come from the [`Keymap`], never from this table, so `[keys]` rebinding moves palette hints too.
//!
//! A palette lists an action exactly when its host can run it (`RootView::handles`): the list functions take that
//! predicate, so an action appears once its handler lands and a dead row never ships. The keymap keeps every id,
//! so `[keys]` stays valid before an action is handled.

use gpui::{App, Keystroke, Modifiers};

use crate::vm::{
    env_chooser::Chooser,
    keymap::{Chord, Key, KeyLayout, Keymap, POSITIONAL},
    metrics::ZoomPick,
    palette::PaletteItem,
    tabs::{self, AGENTS, around},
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

/// Quick launch of a shell tab (`Ctrl+Shift+1`).
pub const TAB_NEW_SHELL: &str = "tab.new_shell";

/// Every action, in palette order (ties of the scorer keep this order).
///
/// The palettes list an entry once its host handles it: tabs, panel, zoom, config and quit (M1), worktrees, groups,
/// project editing, reordering and the filter (M2.U1–U5), the search, the Agents list, agent tabs and
/// the skills page (M3), usage (M4). The agents' quick launches are those of their table (`vm::tabs`).
pub const ACTIONS: &[ActionDef] = &ALL;

const ALL: [ActionDef; BEFORE.len() + AGENTS + AFTER.len()] = around(BEFORE, &AGENT_TABS, AFTER);

const AGENT_TABS: [ActionDef; AGENTS] = {
    let mut all = [def("", "", Ctx::Global); AGENTS];
    let mut at = 0;
    while at < AGENTS {
        all[at] = def(tabs::ACTIONS[at], tabs::TITLES[at], Ctx::Global);
        at += 1;
    }
    all
};

const BEFORE: &[ActionDef] = &[
    def(PALETTE_OPEN, "Command palette", Ctx::Global),
    def("tab.new", "New tab…", Ctx::Palette),
    // Quick launch (user decision 2026-12-14): the shell needs nothing more; the agents start with M3.
    def(TAB_NEW_SHELL, "New shell tab", Ctx::Global),
];

const AFTER: &[ActionDef] = &[
    def("tab.close", "Close tab", Ctx::Terminal),
    def("tab.close_others", "Close other tabs", Ctx::Terminal),
    def("tab.reopen", "Reopen last closed tab", Ctx::Global),
    def("tab.closed", "Reopen closed tab…", Ctx::Palette),
    def("tab.next", "Next tab", Ctx::Global),
    def("tab.prev", "Previous tab", Ctx::Global),
    def("nav.back", "Go back", Ctx::Global),
    def("nav.forward", "Go forward", Ctx::Global),
    def("tab.rename", "Edit tab…", Ctx::Terminal),
    def("tab.copy_path", "Copy path of tab", Ctx::Terminal),
    def("tab.pin", "Pin tab", Ctx::Terminal),
    def("tab.move_left", "Move tab left", Ctx::Terminal),
    def("tab.move_right", "Move tab right", Ctx::Terminal),
    def("worktree.create", "New worktree…", Ctx::Palette),
    def("worktree.next", "Next worktree", Ctx::Global),
    def("worktree.prev", "Previous worktree", Ctx::Global),
    def("worktree.rename", "Edit worktree…", Ctx::List),
    def("worktree.move", "Move worktree to group…", Ctx::Palette),
    def("worktree.remove", "Remove worktree…", Ctx::List),
    def(
        "worktree.reveal",
        if cfg!(windows) {
            crate::vm::remove::REVEAL_WINDOWS
        } else {
            crate::vm::remove::REVEAL_LINUX
        },
        Ctx::List,
    ),
    def("worktree.copy_path", "Copy path of worktree", Ctx::List),
    def("worktree.copy_branch", "Copy branch of worktree", Ctx::List),
    def("project.add", "Add project…", Ctx::Palette),
    def("project.rename", "Edit project…", Ctx::List),
    def("project.remove", "Remove project…", Ctx::List),
    def("project.undo_remove", "Undo last removal", Ctx::Global),
    def("group.create", "New group…", Ctx::List),
    def("group.rename", "Edit group…", Ctx::List),
    def("group.remove", "Remove group", Ctx::List),
    def("session.goto", "Search everything…", Ctx::Palette),
    def("agent.next_blocked", "Next agent that needs you", Ctx::Global),
    def("agent.mark_unread", "Mark as unread", Ctx::List),
    def("agent.restart", "Restart agent", Ctx::Terminal),
    def("agents.mark_read", crate::ui::agents::MARK_READ, Ctx::Global),
    def("panel.search", "Filter projects", Ctx::Global),
    def("sidebar.focus", "Focus projects", Ctx::Global),
    def("agents.focus", "Focus agents", Ctx::Global),
    def("sidebar.toggle", "Toggle panel", Ctx::Global),
    def("panel.reset_width", "Reset panel width", Ctx::Global),
    def("panel.reset_sections", "Reset panel sections", Ctx::Global),
    def("project.move_up", "Move project up", Ctx::List),
    def("project.move_down", "Move project down", Ctx::List),
    def("worktree.move_up", "Move worktree up", Ctx::List),
    def("worktree.move_down", "Move worktree down", Ctx::List),
    // Behind those of the worktrees, which are what is searched for by that word.
    def("tab.to_worktree", "Move tab to worktree…", Ctx::Palette),
    def("files.toggle", "Toggle files and changes", Ctx::Global),
    def("files.find", "Find a file", Ctx::Global),
    def("changes.show", "Show changes", Ctx::Global),
    def("change.next", "Next change", Ctx::Global),
    def("change.prev", "Previous change", Ctx::Global),
    def("changes.base", "Compare changes with…", Ctx::Palette),
    def("changes.split", "Show changes side by side", Ctx::Global),
    def("changes.as_list", "Show changes as list", Ctx::Palette),
    def("changes.as_tree", "Show changes as tree", Ctx::Palette),
    def("changes.spacing", "Hide spacing changes", Ctx::Global),
    def("file.show", "Open file", Ctx::List),
    def("file.code", "Show code or rendered", Ctx::Global),
    def("change.fold", "Fold file", Ctx::List),
    def("changes.stage", "Stage file", Ctx::List),
    def("changes.unstage", "Unstage file", Ctx::List),
    def("changes.stage_part", "Stage change or selected lines", Ctx::Global),
    def("changes.unstage_part", "Unstage change or selected lines", Ctx::Global),
    def("comment.add", "Comment on lines", Ctx::Global),
    def("comment.next", "Next comment", Ctx::Global),
    def("comment.prev", "Previous comment", Ctx::Global),
    def("comment.edit", "Edit comment", Ctx::List),
    def("comment.done", "Mark comment done or not done", Ctx::List),
    def("comment.remove", "Remove comment", Ctx::List),
    def("comments.send", "Send comments to agent…", Ctx::Global),
    def("changes.explain", "Ask an agent to explain…", Ctx::Global),
    def("file.give", "Give file to agent…", Ctx::List),
    def("file.copy_path", "Copy path of file", Ctx::List),
    def("file.copy_relative_path", "Copy relative path of file", Ctx::List),
    def("file.open_editor", "Open file in editor", Ctx::List),
    def(
        "file.reveal",
        if cfg!(windows) {
            "Show file in Explorer"
        } else {
            "Show file in file manager"
        },
        Ctx::List,
    ),
    def("edit.copy", "Copy", Ctx::Terminal),
    def("edit.paste", "Paste", Ctx::Terminal),
    def("edit.find", "Find in terminal", Ctx::Terminal),
    def("terminal.clear", "Clear terminal and history", Ctx::Terminal),
    def("scroll.page_up", "Scroll page up", Ctx::Terminal),
    def("scroll.page_down", "Scroll page down", Ctx::Terminal),
    def("scroll.top", "Scroll to top", Ctx::Terminal),
    def("scroll.bottom", "Scroll to bottom", Ctx::Terminal),
    def("scroll.prompt_prev", "Previous prompt", Ctx::Terminal),
    def("scroll.prompt_next", "Next prompt", Ctx::Terminal),
    def("zoom.in", "Zoom in", Ctx::Global),
    def("zoom.out", "Zoom out", Ctx::Global),
    def("zoom.reset", "Reset zoom", Ctx::Global),
    def("window.full_screen", "Enter full screen", Ctx::Global),
    def("server.add", "Add server…", Ctx::Global),
    def("distro.add", "Add WSL distro…", Ctx::Global),
    def("env.edit", "Edit environment…", Ctx::Global),
    def("server.connect", "Connect server", Ctx::Global),
    def("server.disconnect", "Disconnect server", Ctx::Global),
    def("env.hide", "Hide environment", Ctx::Global),
    def("env.move_up", "Move environment up", Ctx::Global),
    def("env.move_down", "Move environment down", Ctx::Global),
    def("server.remove", "Remove server…", Ctx::Global),
    def("distro.remove", "Remove WSL distro…", Ctx::Global),
    def("usage.refresh", "Reload usage", Ctx::Global),
    def("settings.open", "Open settings", Ctx::Global),
    def("variables.open", "Edit environment variables…", Ctx::Palette),
    def("config.open", "Open config file", Ctx::Global),
    def("config.reload", "Reload config", Ctx::Global),
    def(crate::vm::update::CHECK, "Check for updates", Ctx::Global),
    def("skills.open", "Open agents page", Ctx::Global),
    def("agents.install_all", "Set up all agents", Ctx::Global),
    def("errors.open", "Show errors", Ctx::Global),
    def("logs.open", "Open logs folder", Ctx::Global),
    def("core.stop", crate::vm::tray::menu::QUIT, Ctx::Global),
];

/// The registry entry for `id`.
pub fn find(id: &str) -> Option<&'static ActionDef> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// Every action id, for [`Keymap::from_config`].
pub fn ids() -> impl Iterator<Item = &'static str> {
    ACTIONS.iter().map(|a| a.id)
}

fn item(action: &'static ActionDef, keymap: &Keymap) -> PaletteItem {
    let item = PaletteItem::new(action.id, action.title).chord(keymap.chord_for(action.id));
    // What edits a name is looked for by that word too.
    match action.id.strip_suffix(".rename") {
        Some(thing) => item.keywords(format!("Rename {thing}")),
        None => item,
    }
}

/// What a switch does now and what it does once it is chosen, by its action: a menu and the palette name the first.
const SWITCHES: [(&str, &str, &str); 9] = [
    ("sidebar.toggle", "Show panel", "Hide panel"),
    ("files.toggle", "Show files and changes", "Hide files and changes"),
    (
        "changes.split",
        "Show changes side by side",
        "Show changes in one column",
    ),
    ("changes.spacing", "Hide spacing changes", "Show spacing changes"),
    ("file.code", "Show code", "Show rendered"),
    ("change.fold", "Fold file", "Unfold file"),
    ("tab.pin", "Pin tab", "Unpin tab"),
    ("comment.done", "Mark comment done", "Mark comment not done"),
    ("window.full_screen", "Enter full screen", "Leave full screen"),
];

/// Names each switch among `items` by what choosing it does; `on` says how it stands. The other name finds it too.
pub fn name_switches(items: &mut [PaletteItem], on: &dyn Fn(&str) -> bool) {
    for item in items {
        let Some((id, off, turned)) = SWITCHES.iter().find(|(id, ..)| *id == item.id) else {
            continue;
        };
        let (now, other) = if on(id) { (turned, off) } else { (off, turned) };
        (item.title, item.keywords) = ((*now).into(), Some((*other).into()));
    }
}

/// The `Ctrl+Shift+P` rows: every action `handles` accepts except `palette.open`, with chords from `keymap`, then
/// the zoom lists it accepts (`Zoom: N %` for the terminal, `UI zoom: N %` for the chrome; the user's 2026-12-14
/// decision).
pub fn command_items(keymap: &Keymap, handles: &dyn Fn(&str) -> bool) -> Vec<PaletteItem> {
    ACTIONS
        .iter()
        .filter(|a| a.id != PALETTE_OPEN && handles(a.id))
        .map(|a| item(a, keymap))
        .chain(
            ZoomPick::all()
                .filter(|pick| handles(pick.id()))
                .map(|pick| PaletteItem::new(pick.id(), pick.title())),
        )
        .collect()
}

/// The `Ctrl+Shift+P` rows with one `Environment: <name>` row per environment after the actions (M1.U17).
/// `chooser` resolves the chosen row's id.
pub fn command_items_with_envs(keymap: &Keymap, chooser: &Chooser, handles: &dyn Fn(&str) -> bool) -> Vec<PaletteItem> {
    let mut items = command_items(keymap, handles);
    items.extend(chooser.items());
    items
}

/// The menu of `ids`, those that `handles` accepts, with chords from `keymap`. It keeps their order: what opens or makes
/// something, then what changes it, then its place, and what takes it away last, so that Enter on a fresh menu never does.
pub fn listed_items(ids: &[&str], keymap: &Keymap, handles: &dyn Fn(&str) -> bool) -> Vec<PaletteItem> {
    ids.iter()
        .filter(|id| handles(id))
        .filter_map(|id| find(id))
        .map(|a| item(a, keymap))
        .collect()
}

/// What a title says of the thing it is about, by its action, and what stands for that in the thing's own menu, where one
/// sees it.
const SHORT: [(&str, &str, &str); 31] = [
    ("variables.open", "Edit environment variables", "Environment variables"),
    ("tab.copy_path", " of tab", ""),
    ("tab.to_worktree", " tab", ""),
    ("tab.pin", " tab", ""),
    ("tab.close_others", " other tabs", " others"),
    ("tab.close", " tab", ""),
    ("worktree.move", " worktree", ""),
    ("worktree.copy_path", " of worktree", ""),
    ("worktree.copy_branch", " of worktree", ""),
    ("worktree.remove", " worktree", ""),
    ("project.remove", " project", ""),
    ("group.remove", " group", ""),
    ("env.edit", " environment", ""),
    ("env.hide", " environment", ""),
    ("server.connect", " server", ""),
    ("server.disconnect", " server", ""),
    ("server.remove", " server", ""),
    ("distro.remove", " WSL distro", ""),
    ("file.show", " file", ""),
    ("change.fold", " file", ""),
    ("changes.stage", " file", ""),
    ("changes.unstage", " file", ""),
    ("file.give", " file", ""),
    ("file.open_editor", " file", ""),
    ("file.copy_path", " of file", ""),
    ("file.copy_relative_path", " of file", ""),
    ("file.reveal", " file", ""),
    ("worktree.reveal", " folder", ""),
    ("changes.base", " changes", ""),
    ("changes.as_list", " changes", ""),
    ("changes.as_tree", " changes", ""),
];

/// The rows of a menu in fewer words than the palette has, where nothing says what is meant.
pub fn shorten(items: &mut [PaletteItem]) {
    for item in items {
        let short = SHORT.iter().find(|(id, ..)| *id == item.id);
        if let Some((_, long, short)) = short {
            item.title = item.title.replacen(long, short, 1).into();
        } else if item.id.ends_with(".rename") {
            item.title = "Edit…".into();
        }
    }
}

/// Whether `keystroke` opens the menu of what has the focus: the menu key, or `Shift+F10`.
pub fn is_menu_key(keystroke: &Keystroke) -> bool {
    let m = keystroke.modifiers;
    match keystroke.key.as_str() {
        "menu" => !m.modified(),
        "f10" => m == Modifiers::shift(),
        _ => false,
    }
}

/// A GPUI keystroke as a keymap chord, as it arrived; `None` when it carries the platform or function modifier.
pub fn chord_from_keystroke(keystroke: &Keystroke) -> Option<Chord> {
    let m = keystroke.modifiers;
    if m.platform || m.function {
        return None;
    }
    Some(Chord {
        ctrl: m.control,
        shift: m.shift,
        alt: m.alt,
        key: Key::from_platform(&keystroke.key, keystroke.key_char.as_deref())?,
    })
}

/// How `Ctrl+Shift+` each US digit and punctuation key arrives, `arrival` giving the keystroke a US one arrives as
/// (PLAN §Keybindings, layout rule).
pub fn key_layout(arrival: impl Fn(Keystroke) -> Keystroke) -> KeyLayout {
    KeyLayout::new(POSITIONAL.iter().filter_map(|&key| {
        let written = Keystroke {
            modifiers: Modifiers::control_shift(),
            key: key.to_string(),
            key_char: None,
        };
        Some((key, chord_from_keystroke(&arrival(written))?))
    }))
}

/// The active keyboard layout's [`key_layout`], from the platform's keyboard mapper (the vendored mappers map a US
/// keystroke to the key at its place, `use_key_equivalents`).
pub fn platform_key_layout(cx: &App) -> KeyLayout {
    let mapper = cx.keyboard_mapper();
    key_layout(|written| mapper.map_key_equivalent(written, true).inner().clone())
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
            ("Edit worktree…", "worktree.rename"),
            ("Move worktree to group…", "worktree.move"),
            ("Remove worktree…", "worktree.remove"),
            ("Add project…", "project.add"),
            ("Edit project…", "project.rename"),
            ("Remove project…", "project.remove"),
            ("New group…", "group.create"),
            ("Edit group…", "group.rename"),
            ("Remove group", "group.remove"),
            ("Reload usage", "usage.refresh"),
            ("Mark as unread", "agent.mark_unread"),
            ("Restart agent", "agent.restart"),
            ("Quit zookeepr (stops terminals)", "core.stop"),
        ] {
            assert_eq!(ACTIONS.iter().find(|a| a.title == title).map(|a| a.id), Some(method));
        }
        // Every default binding names a registry action.
        for (id, _) in crate::vm::keymap::DEFAULT_KEYS {
            assert!(find(id).is_some(), "{id}");
        }
    }

    /// The quick launches of the agents' table stand behind the shell's, each with its title.
    #[test]
    fn each_agent_has_its_action() {
        let shell = ids().position(|id| id == TAB_NEW_SHELL).expect("the shell's");
        for (at, harness) in tabs::Harness::ALL.iter().enumerate().skip(1) {
            let action = &ACTIONS[shell + at];
            assert_eq!(action.id, harness.action());
            assert_eq!(action.title, format!("New {} tab", harness.name()));
        }
    }

    /// AC-MENU-06: every short word is one of the spec's, and says something else than the palette.
    #[test]
    fn a_menu_leaves_out_what_one_sees() {
        let spec: toml::Table = include_str!("../../../../docs/ui/ui-spec.toml")
            .parse()
            .expect("the spec");
        let words = spec["copy"]["menu_rows"].as_array().expect("a list");
        let ids = SHORT.iter().map(|(id, ..)| *id);
        let ids = ids.chain(["tab.rename", "worktree.rename", "project.rename", "group.rename"]);
        for id in ids {
            let long = listed_items(&[id], &Keymap::defaults(), &|_| true);
            let mut short = long.clone();
            shorten(&mut short);
            let (long, short) = (&long[0].title, short[0].title.as_ref());
            assert_ne!(long, short, "{id}");
            // The programs' names follow the system.
            let known = words.iter().any(|word| word.as_str() == Some(short));
            assert!(
                known || short.starts_with("Show in ") || short == "Open in editor",
                "{id}: {short}"
            );
        }
        let mut other = listed_items(&["worktree.create"], &Keymap::defaults(), &|_| true);
        shorten(&mut other);
        assert_eq!(other[0].title, "New worktree…");
    }

    #[test]
    fn close_and_quit_are_registered_actions() {
        let close = find("tab.close").expect("tab.close");
        assert_eq!((close.title, close.ctx), ("Close tab", Ctx::Terminal));
        let quit = find("core.stop").expect("core.stop");
        assert_eq!((quit.title, quit.ctx), ("Quit zookeepr (stops terminals)", Ctx::Global));
        let keymap = Keymap::defaults();
        assert_eq!(
            keymap.chord_for("tab.close").map(|c| c.to_string()).as_deref(),
            Some("Ctrl+Shift+W")
        );
        assert!(keymap.chord_for("core.stop").is_none(), "quitting has no default chord");
        assert!(command_items(&keymap, &|_| true).iter().any(|i| i.id == "core.stop"));
    }

    #[test]
    fn environment_rows_follow_the_actions() {
        use crate::vm::rail::{Distro, EnvState, NativeOs, RailInput, RailModel};
        let envs = RailModel::build(&RailInput {
            looks: Default::default(),
            native: Some(EnvState::Connected),
            host: NativeOs::Windows,
            distros: vec![Distro {
                name: "Arch".into(),
                state: EnvState::Stopped,
                guid: None,
            }],
            servers: Vec::new(),
            add: None,
            hidden: Vec::new(),
            order: Vec::new(),
            selected: None,
            blocked: Default::default(),
            done: Default::default(),
            notes: Default::default(),
            usage: Vec::new(),
            search: None,
            update: None,
            errors: 0,
        })
        .envs;
        let keymap = Keymap::defaults();
        let items = command_items_with_envs(&keymap, &Chooser::new(&envs), &|_| true);
        let plain = command_items(&keymap, &|_| true).len();
        let titles: Vec<_> = items[plain..].iter().map(|i| i.title.to_string()).collect();
        assert_eq!(titles, ["Environment: Windows", "Environment: Arch"]);
        assert_eq!(items[..plain], command_items(&keymap, &|_| true)[..]);
    }

    #[test]
    fn palettes_list_exactly_the_handled_actions() {
        let keymap = Keymap::defaults();
        let handled = [
            "project.add",
            "worktree.create",
            "core.stop",
            "palette.open",
            "logs.open",
            "zoom.ui.125",
        ];
        let handles = |id: &str| handled.contains(&id);
        let ids: Vec<String> = command_items(&keymap, &handles)
            .iter()
            .map(|i| i.id.to_string())
            .collect();
        // Registry order, `palette.open` never listed, zoom rows after the actions.
        assert_eq!(
            ids,
            [
                "worktree.create",
                "project.add",
                "logs.open",
                "core.stop",
                "zoom.ui.125"
            ]
        );
        let all = command_items(&keymap, &|_| true);
        assert_eq!(all.len(), ACTIONS.len() - 1 + 26);
        assert!(command_items(&keymap, &|_| false).is_empty());
    }

    #[test]
    fn zoom_rows_follow_the_actions() {
        let keymap = Keymap::defaults();
        let items = command_items(&keymap, &|_| true);
        let actions = ACTIONS.len() - 1;
        let zoom = &items[actions..];
        assert_eq!(zoom.len(), 26);
        let row = zoom.iter().find(|i| i.title == "Zoom: 90%").expect("Zoom: 90%");
        assert_eq!((row.id.as_ref(), row.chord), ("zoom.terminal.90", None));
        let row = zoom.iter().find(|i| i.title == "UI zoom: 125%").expect("UI zoom: 125%");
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
        assert_eq!(find("skills.open").map(|a| a.title), Some("Open agents page"));
    }
}
