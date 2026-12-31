//! The question before a server leaves the list (AC-SSH-42): what still runs there, and whether zookeepr goes from it too.

use zookeepr_proto::msg::TerminalInfo;

use super::close::{Action, Choice, Dialog};
use super::server::Server;
use super::{server_state, server_words, status};

/// `copy.confirm_title_remove_server`, `copy.confirm_action_remove_server`.
pub const TITLE: &str = "Remove a server?";
pub const REMOVE: &str = "Remove server";

/// `copy.confirm_option_uninstall`.
pub const OPTION: &str = "Also stop everything and remove zookeepr there";

/// The running terminals of a server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Runs {
    agents: usize,
    others: usize,
}

impl Runs {
    /// The core's `terminals`, and `unlisted` more that run in it.
    pub fn of(terminals: &[TerminalInfo], unlisted: usize) -> Runs {
        let running = terminals.iter().filter(|t| t.running);
        let first = Runs {
            agents: 0,
            others: unlisted,
        };
        running.fold(first, |mut runs, t| {
            let reported = t.status.as_ref().and_then(|s| s.status.harness.as_deref());
            match status::harness_of(t.harness.as_deref(), reported) {
                Some(_) => runs.agents += 1,
                None => runs.others += 1,
            }
            runs
        })
    }

    /// `1 agent and 2 terminals are`; `None` when nothing runs.
    pub(super) fn text(self) -> Option<String> {
        let count = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {one}s")),
        };
        let parts = [count(self.agents, "agent"), count(self.others, "terminal")];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        let verb = if self.agents + self.others == 1 { "is" } else { "are" };
        (!parts.is_empty()).then(|| format!("{} {verb}", parts.join(" and ")))
    }
}

/// What is known of a server when it is to be removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum There<'a> {
    /// It is the core of the environment with this id and name.
    Same(&'a str, &'a str),
    /// It is not connected: it can still be removed here, but nothing on it can change.
    Away,
    /// Connected, and it has not listed its terminals yet.
    Untold,
    Told(Runs),
}

/// What becomes of what runs there when only the entry goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    GoesOn,
    /// The server ends everything of a user who disconnects.
    Ends,
}

/// The question about `server`.
pub fn dialog(server: &Server, there: There<'_>, after: After) -> Dialog {
    let name = server.name();
    let runs = match there {
        There::Told(runs) => runs.text(),
        There::Same(..) | There::Away | There::Untold => None,
    };
    let ticked = match &runs {
        Some(running) => format!("{running} still running on {name} and will end. zookeepr goes from it."),
        None if there == There::Untold => format!("What runs on {name} ends, and zookeepr goes from it."),
        None => format!("Nothing runs on {name} now. zookeepr goes from it."),
    };
    let body = match (there, runs) {
        (There::Same(id, other), _) => {
            format!("{} What runs there goes on.", server_words::same(name, id, other))
        }
        (There::Away, _) => {
            format!("{name} is not connected. What runs there goes on, and you can add the server again.")
        }
        (There::Untold, _) if after == After::Ends => {
            format!("{} You can add the server again.", server_state::ends(server))
        }
        (There::Told(_), Some(running)) if after == After::Ends => format!(
            "{running} still running on {name}. {} You can add the server again.",
            server_state::ends(server)
        ),
        (There::Untold, _) => format!("What runs on {name} goes on, and you can add the server again."),
        (There::Told(_), None) => format!("Nothing runs on {name} now. You can add the server again."),
        (There::Told(_), Some(running)) => format!(
            "{running} still running on {name} and will go on. You can add the server again and find them there."
        ),
    };
    Dialog {
        title: TITLE.to_owned(),
        body,
        confirm: REMOVE.to_owned(),
        action: Action::RemoveServer {
            key: server.key.clone(),
            uninstall: false,
        },
        alternate: None,
        decline: None,
        option: matches!(there, There::Untold | There::Told(_)).then(|| Choice {
            label: OPTION.to_owned(),
            body: Some(ticked),
        }),
    }
}

/// `copy.server_removing`, `copy.server_removed`.
pub fn removing(server: &Server) -> String {
    format!("Removing zookeepr from {}…", server.name())
}

pub fn removed(server: &Server) -> String {
    format!("zookeepr is gone from {}.", server.name())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use zookeepr_proto::model::ServerKey;

    use super::*;
    use crate::vm::close::{Resolution, Subject};
    use crate::vm::server::Destination;

    fn tab(harness: Value, running: bool) -> TerminalInfo {
        serde_json::from_value(json!({
            "id": "t_00000001", "title": "x", "env": "ssh:box", "cwd": "/w", "kind": "shell", "harness": harness,
            "running": running, "persistence": "durable", "sessions": 0,
        }))
        .unwrap()
    }

    fn server() -> Server {
        Server {
            key: ServerKey::new("box").unwrap(),
            destination: Destination::new("dev@box").unwrap(),
            name: Some("Build box".into()),
        }
    }

    #[test]
    fn it_says_what_still_runs_there() {
        let (agent, shell) = (|| tab(json!("claude"), true), || tab(Value::Null, true));
        for (tabs, said) in [
            (vec![], "Nothing runs on Build box now."),
            (vec![tab(json!("claude"), false)], "Nothing runs on Build box now."),
            (vec![agent()], "1 agent is still running on Build box and will go on."),
            (vec![shell(), shell()], "2 terminals are still running on"),
            (vec![agent(), shell()], "1 agent and 1 terminal are still running on"),
            (vec![agent(), agent(), shell()], "2 agents and 1 terminal are still"),
        ] {
            let body = dialog(&server(), There::Told(Runs::of(&tabs, 0)), After::GoesOn).body;
            assert!(body.starts_with(said), "{body}");
        }
    }

    /// The sentence says what the tick does, and what runs unlisted counts. An entry that leads to another one's core has
    /// no tick, since that would end the other's terminals.
    #[test]
    fn the_sentence_follows_the_tick() {
        let runs = Runs::of(&[tab(json!("claude"), true)], 2);
        let told = dialog(&server(), There::Told(runs), After::GoesOn);
        assert!(
            told.body(false)
                .starts_with("1 agent and 2 terminals are still running on Build box and will go on.")
        );
        assert_eq!(
            told.body(true),
            "1 agent and 2 terminals are still running on Build box and will end. zookeepr goes from it."
        );
        let none = dialog(&server(), There::Told(Runs::default()), After::GoesOn);
        assert!(none.body(true).starts_with("Nothing runs on Build box now."));
        let untold = dialog(&server(), There::Untold, After::GoesOn);
        assert!(untold.body(true).starts_with("What runs on Build box ends"));
        let same = dialog(&server(), There::Same("ssh:a", "A"), After::GoesOn);
        assert_eq!(same.option, None);
        assert_eq!(same.body, "Build box is the same server as A. What runs there goes on.");
    }

    /// AC-SSH-42: nothing on the server changes unless the box is ticked, and one that is away is only taken off the list.
    #[test]
    fn zookeepr_goes_from_the_server_only_when_ticked() {
        let removes = |uninstall| Action::RemoveServer {
            key: ServerKey::new("box").unwrap(),
            uninstall,
        };
        let connected = dialog(&server(), There::Untold, After::GoesOn);
        assert!(connected.option.is_some() && connected.body.starts_with("What runs on Build box goes on"));
        assert_eq!(connected.action_for(Resolution::Confirmed, false), Some(removes(false)));
        assert_eq!(connected.action_for(Resolution::Confirmed, true), Some(removes(true)));
        assert_eq!(connected.action_for(Resolution::Cancelled, true), None);
        assert_eq!(
            connected.subject(),
            Subject::App,
            "a lost connection does not answer it"
        );
        let away = dialog(&server(), There::Away, After::GoesOn);
        assert_eq!(away.option, None);
        assert!(away.body.starts_with("Build box is not connected."), "{}", away.body);
    }

    /// AC-SSH-82: where a logout ends everything, the question does not promise that it goes on.
    #[test]
    fn it_says_when_a_logout_ends_what_runs_there() {
        let runs = Runs::of(&[tab(Value::Null, true), tab(Value::Null, true)], 0);
        let ends = |there| dialog(&server(), there, After::Ends);
        assert_eq!(
            ends(There::Told(runs)).body(false),
            "2 terminals are still running on Build box. Programs on Build box end when you disconnect. You can add the \
             server again."
        );
        assert_eq!(
            ends(There::Untold).body(false),
            "Programs on Build box end when you disconnect. You can add the server again."
        );
        for there in [There::Told(runs), There::Untold, There::Told(Runs::default())] {
            let goes_on = dialog(&server(), there, After::GoesOn);
            assert_eq!(ends(there).body(true), goes_on.body(true), "ticked, it ends either way");
        }
    }
}
