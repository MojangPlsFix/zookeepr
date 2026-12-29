//! How a tab's command goes (AC-TABS-41): it runs, worked or failed, by the marks of its shell; a program's own tab shows
//! that it failed. A tab with an agent has the agent's state instead, whose signs these are not: the same colours for the
//! same words, but smaller, of other shapes, and still.

use zookeepr_proto::msg::{TerminalInfo, TerminalKind};
use zookeepr_proto::terminal::CommandState;

use crate::vm::rail::Tooltip;

/// What a shell says of a program that Ctrl+C ended (128 + SIGINT), and Windows of one (`STATUS_CONTROL_C_EXIT`).
const STOPPED_BY_USER: [i32; 2] = [130, 0xc000_013a_u32 as i32];

/// `command.box`: the sign is this wide, in the place of an agent's.
pub const SIZE: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandSign {
    Runs,
    Worked,
    Failed(i32),
}

impl CommandSign {
    /// The sign of terminal `t`. A tab that is a program's own shows only that it failed: that it runs says the tab itself.
    /// None before the first command, where the shell does not say how it ended, and for one the
    /// user stopped himself: that neither worked nor failed.
    pub fn of(t: &TerminalInfo) -> Option<CommandSign> {
        if t.agent().is_some() {
            return None;
        }
        let state = match t.kind {
            TerminalKind::Shell if t.running => t.command?,
            TerminalKind::Command if !t.running => CommandState::Ended { code: t.exit_code },
            _ => return None,
        };
        match state {
            CommandState::Running => Some(CommandSign::Runs),
            CommandState::Ended { code: Some(0) } => Some(CommandSign::Worked),
            CommandState::Ended { code: Some(code) } if !STOPPED_BY_USER.contains(&code) => {
                Some(CommandSign::Failed(code))
            }
            CommandState::Ended { .. } | CommandState::Unknown => None,
        }
    }

    /// `copy.command_signs`: the accessible name and the tooltip.
    pub fn tooltip(self) -> Tooltip {
        let (title, note) = match self {
            CommandSign::Runs => ("Command runs", None),
            CommandSign::Worked => ("Command worked", None),
            CommandSign::Failed(code) => ("Command failed", Some(format!("Exit code {code}"))),
        };
        Tooltip {
            title: title.to_owned(),
            note,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn sign(kind: &str, more: Value) -> Option<CommandSign> {
        let mut info = json!({
            "id": "t_00000001", "title": "sh", "env": "native", "cwd": "/w", "worktree": "/w", "kind": kind,
            "running": true, "persistence": "durable",
        });
        info.as_object_mut()
            .expect("a map")
            .extend(more.as_object().expect("a map").clone());
        CommandSign::of(&serde_json::from_value(info).expect("a terminal"))
    }

    #[test]
    fn a_shell_shows_its_last_command() {
        // AC-TABS-41
        let ended = |code: i32| sign("shell", json!({"command": {"state": "ended", "code": code}}));
        assert_eq!(sign("shell", json!({})), None, "nothing was run yet");
        assert_eq!(
            sign("shell", json!({"command": {"state": "running"}})),
            Some(CommandSign::Runs)
        );
        assert_eq!(ended(0), Some(CommandSign::Worked));
        assert_eq!(ended(1), Some(CommandSign::Failed(1)));
        assert_eq!(ended(130), None, "Ctrl+C");
        assert_eq!(ended(-1_073_741_510), None, "Ctrl+C on Windows");
        assert_eq!(sign("shell", json!({"command": {"state": "ended"}})), None);
        assert_eq!(sign("shell", json!({"command": {"state": "newer"}})), None);
        let gone = json!({"running": false, "command": {"state": "running"}});
        assert_eq!(sign("shell", gone), None);
    }

    #[test]
    fn a_command_tab_shows_its_own_end_and_an_agent_nothing() {
        assert_eq!(sign("command", json!({})), None);
        let failed = json!({"running": false, "exit_code": 2});
        assert_eq!(sign("command", failed), Some(CommandSign::Failed(2)));
        assert_eq!(sign("command", json!({"harness": "claude"})), None);
        let typed = json!({"harness": "claude", "command": {"state": "running"}});
        assert_eq!(sign("shell", typed), None, "an agent typed by hand is no command");
        let tip = CommandSign::Failed(101).tooltip();
        assert_eq!(
            (tip.title.as_str(), tip.note.as_deref()),
            ("Command failed", Some("Exit code 101"))
        );
    }
}
