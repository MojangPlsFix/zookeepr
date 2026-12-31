//! The question before zookeepr is put anywhere for the first time (DECISIONS "A distro is added by the user"): one for a WSL
//! distro and for a server, whoever wanted it. Pure; `ui/root/set_up.rs` asks it.

use super::close::{Action, Alternate, CANCEL, Dialog};
use super::trust::is_server;

/// `copy.set_up_title`: for a distro and for a server; `copy.set_up_action`.
pub const TITLE: [&str; 2] = ["Set up zookeepr in {name}?", "Set up zookeepr on {name}?"];
pub const SET_UP: &str = "Set up";
/// `copy.set_up_does`: what a yes does there; Windows gets no command.
pub const DOES: [&str; 2] = [
    "Puts zookeepr's program and command into your folder there.",
    "Puts zookeepr's program into your folder there.",
];
/// `copy.set_up_starts`: behind it, for a stopped distro.
pub const STARTS: &str = "Starts {name}.";
/// `copy.set_up_wanted`: before it, when a command wants the server.
pub const WANTED: &str = "{who} wants to connect it.";
/// `copy.set_up_running`: while it is put there.
pub const SETTING_UP: &str = "Setting up {name}…";

/// Where the question comes from, which is where its answer goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// The user chose a distro.
    Distro { on_page: bool },
    /// The user connects a server, whose connection waits for the answer; `adding`: the dialog that adds it is open.
    Server { adding: bool },
    /// A command wants a server: its connection is made again after a yes.
    Agent,
}

impl From {
    /// Whether the question answers what the user did just now in a dialog, and does not come while he may be typing.
    pub fn expected(self) -> bool {
        matches!(self, From::Distro { .. } | From::Server { adding: true })
    }
}

/// What the user is asked about.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    /// The environment's id and what the user calls it.
    pub id: &'a str,
    pub name: &'a str,
    /// It runs Windows.
    pub windows: bool,
    /// A distro that has to be started for it.
    pub stopped: bool,
}

/// The question about `place`; `who`: the command's terminal, for [`From::Agent`].
pub fn question(place: Place<'_>, from: From, who: Option<&str>) -> Dialog {
    let answer = |yes| Action::SetUp {
        id: place.id.to_owned(),
        yes,
        from,
    };
    let wanted = who.map(|who| WANTED.replace("{who}", who));
    let starts = place.stopped.then(|| STARTS.replace("{name}", place.name));
    let does = DOES[usize::from(place.windows)].to_owned();
    let body: Vec<String> = wanted.into_iter().chain([does]).chain(starts).collect();
    Dialog {
        title: TITLE[usize::from(is_server(place.id))].replace("{name}", place.name),
        body: body.join(" "),
        confirm: SET_UP.to_owned(),
        action: answer(true),
        alternate: None,
        decline: Some(Box::new(Alternate {
            label: CANCEL.to_owned(),
            action: answer(false),
        })),
        option: None,
    }
}

/// `Setting up Arch…`, as `Starting Arch…`.
pub fn setting_up(name: &str) -> String {
    SETTING_UP.replace("{name}", name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::close::{Button, DialogState};

    fn place(windows: bool, stopped: bool) -> Place<'static> {
        Place {
            id: "wsl:Arch",
            name: "Arch",
            windows,
            stopped,
        }
    }

    /// AC-RAIL-29, AC-SSH-104: it says what a yes puts there, that it starts a stopped distro, and who wants it.
    #[test]
    fn the_question_says_what_a_yes_does() {
        let body = |windows, stopped, who| question(place(windows, stopped), From::Agent, who).body;
        assert_eq!(body(false, false, None), DOES[0]);
        assert_eq!(body(false, true, None), format!("{} Starts Arch.", DOES[0]));
        assert_eq!(
            body(true, false, Some("Codex")),
            format!("Codex wants to connect it. {}", DOES[1])
        );
    }

    /// Enter says yes where the user has just begun it in a dialog. A question that comes while he may be typing starts on the
    /// no.
    #[test]
    fn enter_never_says_yes_by_accident() {
        for (from, focus) in [
            (From::Distro { on_page: false }, Button::Confirm),
            (From::Server { adding: true }, Button::Confirm),
            (From::Server { adding: false }, Button::Cancel),
            (From::Agent, Button::Cancel),
        ] {
            assert_eq!(
                DialogState::of(&question(place(false, false), from, None)).focus(),
                focus,
                "{from:?}"
            );
        }
    }
}
