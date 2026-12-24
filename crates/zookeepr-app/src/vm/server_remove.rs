//! The question before a server leaves the list (AC-SSH-42): what still runs there, and whether zookeepr goes from it too.

use zookeepr_proto::msg::TerminalInfo;

use super::close::{Action, Dialog};
use super::server::Server;
use super::status;

/// `copy.confirm_title_remove_server`, `copy.confirm_action_remove_server`.
pub const TITLE: &str = "Remove a server?";
pub const REMOVE: &str = "Remove server";

/// `copy.confirm_option_uninstall`.
pub const OPTION: &str = "Also stop everything there and remove zookeepr from the server";

/// The running terminals of a server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Runs {
    agents: usize,
    others: usize,
}

impl Runs {
    pub fn of(terminals: &[TerminalInfo]) -> Runs {
        let running = terminals.iter().filter(|t| t.running);
        running.fold(Runs::default(), |mut runs, t| {
            let reported = t.status.as_ref().and_then(|s| s.status.harness.as_deref());
            match status::harness_of(t.harness.as_deref(), reported) {
                Some(_) => runs.agents += 1,
                None => runs.others += 1,
            }
            runs
        })
    }

    /// `1 agent and 2 terminals are`; `None` when nothing runs.
    fn text(self) -> Option<String> {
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
pub enum There {
    /// It is not connected: it can still be removed here, but nothing on it can change.
    Away,
    /// Connected, and it has not listed its terminals yet.
    Untold,
    Told(Runs),
}

/// The question about `server`.
pub fn dialog(server: &Server, there: There) -> Dialog {
    let name = server.name();
    let runs = match there {
        There::Told(runs) => runs.text(),
        There::Away | There::Untold => None,
    };
    let body = match (there, runs) {
        (There::Away, _) => {
            format!("{name} is not connected. What runs there goes on, and you can add the server again.")
        }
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
        option: (there != There::Away).then(|| OPTION.to_owned()),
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
            let body = dialog(&server(), There::Told(Runs::of(&tabs))).body;
            assert!(body.starts_with(said), "{body}");
        }
    }

    /// AC-SSH-42: nothing on the server changes unless the box is ticked, and one that is away is only taken off the list.
    #[test]
    fn zookeepr_goes_from_the_server_only_when_ticked() {
        let removes = |uninstall| Action::RemoveServer {
            key: ServerKey::new("box").unwrap(),
            uninstall,
        };
        let connected = dialog(&server(), There::Untold);
        assert!(connected.option.is_some() && connected.body.starts_with("What runs on Build box goes on"));
        assert_eq!(connected.action_for(Resolution::Confirmed, false), Some(removes(false)));
        assert_eq!(connected.action_for(Resolution::Confirmed, true), Some(removes(true)));
        assert_eq!(connected.action_for(Resolution::Cancelled, true), None);
        assert_eq!(
            connected.subject(),
            Subject::App,
            "a lost connection does not answer it"
        );
        let away = dialog(&server(), There::Away);
        assert_eq!(away.option, None);
        assert!(away.body.starts_with("Build box is not connected."), "{}", away.body);
    }
}
