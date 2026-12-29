//! Adding a WSL distro and taking one out again (DECISIONS "A distro is added by the user"): what `+` offers, what it says
//! before the user chooses, and the question before a distro leaves the list. Pure; `ui/root/distro_add.rs` does it.

use super::close::{Action, Dialog};
use super::env_chooser::runs;
use super::palette::{Group, Lead, Mode, Palette, PaletteItem};
use super::rail::EnvIcon;
use super::server_dialog::ADD_TITLE;
use super::server_remove::{After, There};
use super::settings::catalog::SERVER_ADD;

/// `copy.tooltip_add_env`: `+` while a distro can be added, and the step it opens.
pub const ADD_ENV: &str = "Add WSL distro or server";
/// `copy.distro_add_note`: everything that adding one does there, in front of the user before he chooses.
pub const NOTE: &str = "Adding a distro puts zookeepr's program (~/.local/share/zookeepr) and the command zookeepr \
                        (~/.local/bin) into your home there and connects. A stopped distro is started.";
/// `copy.distro_add_server`: the row that goes on to the dialog for a server.
pub const SERVER_ROW: &str = "Server over SSH…";
/// `copy.distro_states`: at the end of a distro's row.
pub const STATES: [&str; 3] = ["Running", "Stopped", "Hidden"];

const ROW: &str = "distro:";

/// What `+` is called; `distros`: it has one to offer.
pub fn tooltip(distros: bool) -> &'static str {
    if distros { ADD_ENV } else { ADD_TITLE }
}

/// A distro that can be added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// `wsl:<name>`.
    pub id: String,
    /// The distro's own name.
    pub distro: String,
    /// What the user calls it.
    pub name: String,
    /// It is added and hidden.
    pub hidden: bool,
}

/// The rows of the step: the `offers`, each with whether it is among the `running` (nothing while nobody has answered), and
/// the server.
pub fn items(offers: &[Offer], running: Option<&[String]>) -> Vec<PaletteItem> {
    let distro = |offer: &Offer| {
        let icon = EnvIcon::of_distro(&offer.distro).icon();
        let row = PaletteItem::new(format!("{ROW}{}", offer.id), offer.name.clone())
            .group(Group::Choices)
            .lead(icon.map_or(Lead::Blank, Lead::Icon))
            .keywords(format!("WSL {}", offer.distro));
        let state = match runs(running, &offer.distro) {
            _ if offer.hidden => Some(STATES[2]),
            Some(true) => Some(STATES[0]),
            Some(false) => Some(STATES[1]),
            None => None,
        };
        match state {
            Some(state) => row.end(state),
            None => row,
        }
    };
    let server = PaletteItem::new(SERVER_ADD, SERVER_ROW)
        .group(Group::Choices)
        .lead(Lead::Blank);
    offers.iter().map(distro).chain([server]).collect()
}

/// The step `+` opens.
pub fn palette(offers: &[Offer], running: Option<&[String]>) -> Palette {
    Palette::open(Mode::Pick(ADD_ENV), items(offers, running)).noted(NOTE)
}

/// The environment id of the distro that the row `key` adds.
pub fn of_row(key: &str) -> Option<&str> {
    key.strip_prefix(ROW)
}

/// `copy.confirm_title_remove_distro`, `copy.confirm_action_remove_distro`.
pub const REMOVE_TITLE: &str = "Remove a WSL distro?";
pub const REMOVE: &str = "Remove distro";
/// `copy.distro_stays`: what stays in it, since nothing there is changed.
pub const STAYS: &str = "zookeepr's program, its records and the setup of your agents stay there: add the distro again and \
                         everything is back.";

/// The question before the distro `id`, called `name`, leaves the list. Nothing in the distro changes.
pub fn remove_dialog(id: &str, name: &str, there: There<'_>, after: After) -> Dialog {
    let ends = after == After::Ends;
    let running = match there {
        There::Told(runs) => runs.text(),
        There::Same(..) | There::Away | There::Untold => None,
    };
    let runs = match (there, running) {
        (There::Told(_), Some(running)) if ends => {
            format!("{running} still running in {name} and will end with the connection.")
        }
        (There::Told(_), Some(running)) => format!("{running} still running in {name} and will go on."),
        (There::Told(_), None) => format!("Nothing runs in {name} now."),
        (There::Untold, _) if ends => format!("What runs in {name} ends with the connection."),
        (There::Untold, _) => format!("What runs in {name} goes on."),
        (There::Away | There::Same(..), _) => format!("{name} is not connected."),
    };
    Dialog {
        title: REMOVE_TITLE.to_owned(),
        body: format!("{runs} {STAYS}"),
        confirm: REMOVE.to_owned(),
        action: Action::RemoveDistro { id: id.to_owned() },
        alternate: None,
        decline: None,
        option: None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::msg::TerminalInfo;

    use super::*;
    use crate::vm::server_remove::Runs;

    fn offer(name: &str, hidden: bool) -> Offer {
        Offer {
            id: format!("wsl:{name}"),
            distro: name.to_owned(),
            name: name.to_owned(),
            hidden,
        }
    }

    /// AC-RAIL-29: every distro says whether it runs once that is known, a hidden one that it is hidden; the server is last.
    #[test]
    fn a_distro_says_whether_it_runs_once_that_is_known() {
        let offers = [offer("Ubuntu", false), offer("Arch", false), offer("Old", true)];
        let rows = |running: Option<&[String]>| {
            let items = items(&offers, running).into_iter();
            items
                .map(|item| (item.title.to_string(), item.end.map(|end| end.to_string())))
                .collect::<Vec<_>>()
        };
        let row = |title: &str, end: Option<&str>| (title.to_owned(), end.map(str::to_owned));
        assert_eq!(
            rows(None),
            [
                row("Ubuntu", None),
                row("Arch", None),
                row("Old", Some("Hidden")),
                row(SERVER_ROW, None)
            ],
            "nothing is claimed that nobody has answered"
        );
        assert_eq!(
            rows(Some(&["ubuntu".to_owned(), "Old".to_owned()])),
            [
                row("Ubuntu", Some("Running")),
                row("Arch", Some("Stopped")),
                row("Old", Some("Hidden")),
                row(SERVER_ROW, None)
            ]
        );
    }

    /// AC-RAIL-29: the sentence stands there before anything is chosen, and names all that lands in the distro.
    #[test]
    fn the_step_says_what_adding_does() {
        let palette = palette(&[offer("Arch", false)], None);
        let note = palette.note().expect("the sentence");
        for named in [
            "~/.local/share/zookeepr",
            "command zookeepr (~/.local/bin)",
            "is started",
        ] {
            assert!(note.contains(named), "{named}: {note}");
        }
        assert_eq!(of_row(&palette.items()[0].id), Some("wsl:Arch"));
        assert_eq!(of_row(&palette.items()[1].id), None, "a server is no distro");
    }

    /// AC-RAIL-31: the question says what goes on or ends, and what stays there.
    #[test]
    fn the_question_says_what_stays() {
        let tab: TerminalInfo = serde_json::from_value(json!({
            "id": "t_00000001", "title": "x", "env": "wsl:Arch", "cwd": "/w", "kind": "shell", "harness": "claude",
            "running": true, "persistence": "durable", "sessions": 0,
        }))
        .unwrap();
        let one = There::Told(Runs::of(&[tab], 0));
        let none = There::Told(Runs::default());
        for (there, after, said) in [
            (one, After::GoesOn, "1 agent is still running in Arch and will go on."),
            (
                one,
                After::Ends,
                "1 agent is still running in Arch and will end with the connection.",
            ),
            (none, After::Ends, "Nothing runs in Arch now."),
            (There::Untold, After::GoesOn, "What runs in Arch goes on."),
            (
                There::Untold,
                After::Ends,
                "What runs in Arch ends with the connection.",
            ),
            (There::Away, After::GoesOn, "Arch is not connected."),
        ] {
            let dialog = remove_dialog("wsl:Arch", "Arch", there, after);
            assert_eq!(dialog.body, format!("{said} {STAYS}"));
            assert_eq!(dialog.option, None, "nothing is taken off the distro");
            assert_eq!(dialog.action, Action::RemoveDistro { id: "wsl:Arch".into() });
        }
    }
}
