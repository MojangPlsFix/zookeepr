//! Shortcuts on the settings page (AC-CONFIG-12): which group an action is in (AC-CONFIG-20), how its chords read, which
//! chord a pressed one is written as, why it is refused, and the clash with another action, told before anything is saved.

use std::collections::BTreeMap;

use crate::vm::keymap::{ALLOWED_CHORDS, Chord, KeyLayout, Keymap, KeymapWarning, NONE};
use crate::vm::tabs::{self, AGENTS, around};

/// An unbound action's shortcut.
pub const NONE_LABEL: &str = "None";
/// `copy.settings_remove_shortcut`: the control that unbinds.
pub const REMOVE_LABEL: &str = "Remove shortcut";
/// `copy.settings_programs`: the group of the user's own programs, which come from the file.
pub const PROGRAMS: &str = "Your programs";
/// `copy.settings_recording`: the shortcut's field while it waits for the keys.
pub const RECORDING: &str = "Press the keys";

const TABS_BEFORE: [&str; 2] = ["tab.new", "tab.new_shell"];
const TABS_AFTER: [&str; 14] = [
    "tab.close",
    "tab.close_others",
    "tab.reopen",
    "tab.closed",
    "tab.next",
    "tab.prev",
    "nav.back",
    "nav.forward",
    "tab.rename",
    "tab.copy_path",
    "tab.to_worktree",
    "tab.pin",
    "tab.move_left",
    "tab.move_right",
];
const TABS: [&str; TABS_BEFORE.len() + AGENTS + TABS_AFTER.len()] = around(&TABS_BEFORE, &tabs::ACTIONS, &TABS_AFTER);

/// `copy.settings_groups`, each with its actions in the page's order. An action without a place here fails `fast_settings`.
pub const GROUPS: [(&str, &[&str]); 9] = [
    ("Tabs", &TABS),
    (
        "Worktrees",
        &[
            "worktree.create",
            "worktree.next",
            "worktree.prev",
            "worktree.rename",
            "worktree.move",
            "worktree.move_up",
            "worktree.move_down",
            "worktree.reveal",
            "worktree.copy_path",
            "worktree.copy_branch",
            "worktree.remove",
        ],
    ),
    (
        "Projects and groups",
        &[
            "project.add",
            "project.rename",
            "project.move_up",
            "project.move_down",
            "project.remove",
            "project.undo_remove",
            "group.create",
            "group.rename",
            "group.remove",
        ],
    ),
    (
        "Agents and attention",
        &[
            "agent.next_blocked",
            "agent.mark_unread",
            "agent.restart",
            "agents.mark_read",
            "skills.open",
            "agents.install_all",
            "usage.refresh",
        ],
    ),
    (
        "Panel",
        &[
            "sidebar.toggle",
            "sidebar.focus",
            "agents.focus",
            "panel.search",
            "panel.reset_width",
            "panel.reset_sections",
        ],
    ),
    (
        "Files and changes",
        &[
            "files.toggle",
            "files.find",
            "changes.show",
            "change.next",
            "change.prev",
            "changes.base",
            "changes.split",
            "changes.as_list",
            "changes.as_tree",
            "changes.spacing",
            "file.show",
            "file.code",
            "change.fold",
            "changes.stage",
            "changes.unstage",
            "changes.stage_part",
            "changes.unstage_part",
            "comment.add",
            "comment.next",
            "comment.prev",
            "comment.edit",
            "comment.done",
            "comment.remove",
            "comments.send",
            "changes.explain",
            "file.give",
            "file.copy_path",
            "file.copy_relative_path",
            "file.open_editor",
            "file.reveal",
        ],
    ),
    (
        "Terminal",
        &[
            "edit.copy",
            "edit.paste",
            "edit.find",
            "terminal.clear",
            "scroll.page_up",
            "scroll.page_down",
            "scroll.top",
            "scroll.bottom",
            "scroll.prompt_prev",
            "scroll.prompt_next",
            "zoom.in",
            "zoom.out",
            "zoom.reset",
        ],
    ),
    (
        "Environments and servers",
        &[
            "env.edit",
            "env.hide",
            "env.move_up",
            "env.move_down",
            "server.add",
            "server.connect",
            "server.disconnect",
            "server.remove",
            "distro.add",
            "distro.remove",
        ],
    ),
    (
        "App",
        &[
            "palette.open",
            "session.goto",
            "window.full_screen",
            "settings.open",
            "variables.open",
            "config.open",
            "config.reload",
            "update.check",
            "errors.open",
            "logs.open",
            "core.stop",
        ],
    ),
];

/// `actions` in the page's order, each behind its group.
pub fn grouped(actions: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str, &'static str)> {
    let listed = GROUPS.iter().flat_map(|(group, ids)| {
        let of = ids
            .iter()
            .filter_map(|id| actions.iter().find(|(action, _)| action == id));
        of.map(move |(id, title)| (*group, *id, *title))
    });
    let own = actions
        .iter()
        .filter(|(id, _)| !GROUPS.iter().any(|(_, ids)| ids.contains(id)));
    listed.chain(own.map(|(id, title)| (PROGRAMS, *id, *title))).collect()
}

/// An action's title in a sentence: without the ellipsis of one that asks further.
pub fn plain_title(title: &str) -> &str {
    title.trim_end_matches('…')
}

/// Every chord of `action`, the first one of its default or `[keys]` entry first.
pub fn shown(keymap: &Keymap, action: &str) -> Option<String> {
    let first = keymap.chord_for(action)?;
    let others = keymap.bindings().filter(|(chord, id)| *id == action && *chord != first);
    let mut text = first.to_string();
    for (chord, _) in others {
        text.push_str(&format!(", {chord}"));
    }
    Some(text)
}

/// The shortcuts as they are.
pub struct Shortcuts<'a> {
    /// `[keys]` in force.
    pub keys: &'a BTreeMap<String, String>,
    pub layout: &'a KeyLayout,
    pub actions: &'a [(&'static str, &'static str)],
}

impl Shortcuts<'_> {
    /// The text `[keys]` gets when the key that arrived as `chord` is to run `action`; `None` when it does already.
    /// The error says why it cannot.
    pub fn pressed(&self, action: &str, chord: Chord) -> Result<Option<String>, String> {
        let written = self.layout.written(chord);
        if !written.is_global() {
            return Err(format!("{written} cannot be a shortcut: {ALLOWED_CHORDS}"));
        }
        let (now, _) = self.keymap(self.keys);
        let mut own = now.bindings().filter(|(_, id)| *id == action).map(|(chord, _)| chord);
        if own.next() == Some(written) && own.next().is_none() {
            return Ok(None);
        }
        let text = written.to_string();
        match self.clash(action, Some(&text)) {
            Some(other) => Err(format!(
                "{text} is the shortcut of {other}. Press another one, or remove that one first"
            )),
            None => Ok(Some(text)),
        }
    }

    /// The chords of `action` now, or `none`.
    pub fn now(&self, action: &str) -> String {
        shown(&self.keymap(self.keys).0, action).unwrap_or_else(|| NONE.to_owned())
    }

    /// The text `[keys]` gets for `action` when `text` is typed for it, a chord or `none`. The error says why it cannot.
    pub fn written(&self, action: &str, text: &str) -> Result<String, String> {
        if text.trim().eq_ignore_ascii_case(NONE) {
            return Ok(NONE.to_owned());
        }
        let Some(chord) = Chord::parse(text) else {
            return Err(format!("{text} is no shortcut: write it like Ctrl+Shift+Y, or {NONE}"));
        };
        if !chord.is_global() {
            return Err(format!("{chord} cannot be a shortcut: {ALLOWED_CHORDS}"));
        }
        let text = chord.to_string();
        match self.clash(action, Some(&text)) {
            Some(other) => Err(format!(
                "{text} is the shortcut of {other}: set that one to {NONE} first"
            )),
            None => Ok(text),
        }
    }

    /// Why `action` cannot go back to its default now.
    pub fn reset_clash(&self, action: &str) -> Option<String> {
        let other = self.clash(action, None)?;
        Some(format!(
            "Its default is now the shortcut of {other}. Change that one first"
        ))
    }

    /// The title of the action that has, or would lose, the chord `action` gets with `value` (`None`: its default).
    fn clash(&self, action: &str, value: Option<&str>) -> Option<&str> {
        let mut keys = self.keys.clone();
        match value {
            Some(value) => keys.insert(action.to_owned(), value.to_owned()),
            None => keys.remove(action),
        };
        let (_, before) = self.keymap(self.keys);
        let (_, after) = self.keymap(&keys);
        after.iter().filter(|w| !before.contains(w)).find_map(|warning| {
            let KeymapWarning::Conflict { kept, dropped, .. } = warning else {
                return None;
            };
            let other = if *kept == action { *dropped } else { *kept };
            let title = self.actions.iter().find(|(id, _)| *id == other);
            Some(title.map_or(other, |(_, title)| plain_title(title)))
        })
    }

    fn keymap(&self, keys: &BTreeMap<String, String>) -> (Keymap, Vec<KeymapWarning>) {
        let (keymap, mut warnings) = Keymap::from_config(keys, self.actions.iter().map(|(id, _)| *id));
        let (keymap, more) = keymap.with_layout(self.layout.clone());
        warnings.extend(more);
        (keymap, warnings)
    }
}
