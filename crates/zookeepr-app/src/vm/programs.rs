//! The user's own programs in the new-tab menu and the palette (DECISIONS "Own programs in the new-tab menu"): the
//! rows and the actions of the `[[programs]]` of `config.toml`, always behind the built-in ones.
//!
//! An action is `program.<name>`, which `[keys]` takes like any other id.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use zookeepr_proto::variables::Secret;

use zookeepr_proto::model::Style;

use crate::icons::Icon;
use crate::vm::config::Program;
use crate::vm::jump;
use crate::vm::keymap::Keymap;
use crate::vm::palette::{Group, Lead, PaletteItem};
use crate::vm::settings::sheet::{Data, Kind, Line};

const ACTION: &str = "program.";
const ROW: &str = "program:";

/// `text` for the process's life, as the keymap has its ids. Only what the user writes into the file gets here, and
/// each text once.
fn kept(text: String) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(text) = kept.get(text.as_str()) {
        return text;
    }
    let text: &'static str = Box::leak(text.into_boxed_str());
    kept.insert(text);
    text
}

/// The id of the action that starts the program called `name`.
pub fn id(name: &str) -> String {
    format!("{ACTION}{name}")
}

/// The action that starts `program`.
pub fn action(program: &Program) -> &'static str {
    kept(id(&program.name))
}

/// Its title, as the built-in programs have theirs (`copy.quick_launch_actions`).
pub fn title(program: &Program) -> &'static str {
    kept(format!("New {} tab", program.name))
}

/// The name of the program that action `id` starts.
pub fn of_action(id: &str) -> Option<&str> {
    id.strip_prefix(ACTION)
}

/// The name of the program that a row of the new-tab menu stands for.
pub fn of_row(key: &str) -> Option<&str> {
    key.strip_prefix(ROW)
}

/// The list of them on the settings page, in the file's order.
pub fn data(programs: &[Program], locked: bool) -> Data {
    let line = |program: &Program| Line {
        name: program.name.clone(),
        value: Secret::new(program.line()),
        hidden: false,
        whose: None,
        style: Some(program.style()),
    };
    Data {
        kind: Kind::Programs,
        lines: programs.iter().map(line).collect(),
        locked,
        ..Data::default()
    }
}

/// The rows of the new-tab menu, each with its shortcut from `keymap`.
pub fn rows<'a>(programs: &'a [Program], keymap: &'a Keymap) -> impl Iterator<Item = PaletteItem> + 'a {
    programs.iter().map(|program| {
        PaletteItem::new(format!("{ROW}{}", program.name), program.name.clone())
            .group(Group::Choices)
            .lead(Lead::Own(Icon::Shell, program.style()))
            .chord(keymap.chord_for(action(program)))
    })
}

/// Puts the actions of `programs` into the palette's `items`, behind the last built-in quick launch.
pub fn add_actions(items: &mut Vec<PaletteItem>, programs: &[Program], keymap: &Keymap) {
    let built_in = items.iter().rposition(|item| jump::launch_harness(&item.id).is_some());
    let at = built_in.map_or(0, |last| last + 1);
    let actions = programs.iter().map(|program| {
        let id = action(program);
        let item = PaletteItem::new(id, title(program)).chord(keymap.chord_for(id));
        match program.style() {
            none if none == Style::default() => item,
            style => item.lead(Lead::Own(Icon::Shell, style)),
        }
    });
    items.splice(at..at, actions);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use zookeepr_proto::model::Icon as ChosenIcon;

    use super::*;

    /// AC-TABS-29: both lists hold the programs in the file's order with their shortcuts, behind the built-in ones.
    #[test]
    fn programs_follow_the_built_in_ones_in_both_lists() {
        let programs = ["lazygit", "Dev server"].map(|name| Program {
            name: name.to_owned(),
            command: vec!["x".to_owned()],
            icon: (name == "lazygit").then(|| "md-git".to_owned()),
            color: None,
        });
        let keys = BTreeMap::from([("program.Dev server".to_owned(), "Ctrl+Shift+6".to_owned())]);
        let (keymap, warnings) = Keymap::from_config(&keys, programs.iter().map(action));
        assert_eq!(warnings, []);
        let shown = |items: &[PaletteItem]| -> Vec<String> {
            let chord = |item: &PaletteItem| item.chord.map(|c| format!(" {c}")).unwrap_or_default();
            let row = |item: &PaletteItem| format!("{} = {}{}", item.id, item.title, chord(item));
            items.iter().map(row).collect()
        };
        let menu: Vec<PaletteItem> = rows(&programs, &keymap).collect();
        assert_eq!(
            shown(&menu),
            [
                "program:lazygit = lazygit",
                "program:Dev server = Dev server Ctrl+Shift+6"
            ]
        );
        // The one with a look has its sign in the palette too.
        let git = Style {
            icon: Some(ChosenIcon::Nf("md-git".to_owned())),
            color: None,
        };
        assert_eq!(menu[0].lead, Lead::Own(Icon::Shell, git.clone()));
        assert_eq!(menu[1].lead, Lead::Own(Icon::Shell, Style::default()));
        let item = |id: &'static str| PaletteItem::new(id, id);
        let mut items = vec![
            item("tab.new"),
            item("tab.new_shell"),
            item("tab.new_pi"),
            item("tab.close"),
        ];
        add_actions(&mut items, &programs, &keymap);
        assert_eq!(
            shown(&items[2..]),
            [
                "tab.new_pi = tab.new_pi",
                "program.lazygit = New lazygit tab",
                "program.Dev server = New Dev server tab Ctrl+Shift+6",
                "tab.close = tab.close"
            ]
        );
        assert_eq!(
            (&items[3].lead, &items[4].lead),
            (&Lead::Own(Icon::Shell, git), &Lead::None)
        );
        assert_eq!(of_action("program.Dev server"), Some("Dev server"));
        assert_eq!(of_row(&menu[1].id), Some("Dev server"));
        assert_eq!((of_action("program:x"), of_row("program.x")), (None, None));
    }
}
