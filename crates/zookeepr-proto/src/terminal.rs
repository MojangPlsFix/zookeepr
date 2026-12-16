//! `terminal.send` and the CLI's terminal params (M3.C2, PLAN §Command table): the `terminal.list` scope,
//! `terminal.close --force` and `terminal.send`.

use serde::{Deserialize, Serialize};

use crate::ids::TerminalId;
use crate::msg::TerminalNew;

/// `terminal.send` [`TerminalSend`] → [`TerminalSent`]: one logical input, admitted whole or refused
/// (`input_overflow`); a bracketed paste when the program enabled mode 2004, then Enter after 50 ms.
pub const TERMINAL_SEND: &str = "terminal.send";

/// `terminal.new` params as a whole: [`TerminalNew`] plus `worktree`, a worktree selector (`id`,
/// `<project>/<name>`, path, `current`) the terminal starts in instead of `cwd`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNewAt {
    #[serde(flatten)]
    pub params: TerminalNew,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// `terminal.list` params: only the terminals of one project or one worktree (selectors).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// `terminal.close` params: `force` closes an agent that is working or blocked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalClose {
    pub id: TerminalId,
    #[serde(default)]
    pub force: bool,
}

fn yes() -> bool {
    true
}

/// `terminal.send` params: `enter` (default on) presses Enter after the text; `force` sends to a blocked agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSend {
    pub id: TerminalId,
    pub text: String,
    #[serde(default = "yes")]
    pub enter: bool,
    #[serde(default)]
    pub force: bool,
}

/// `terminal.send` result: the bytes written to the program (paste markers and Enter included).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSent {
    pub sent: u64,
}

/// The line a resumed command's fresh shell shows first (AC-STATE-21, D41): `copy.resumed_command_note` with the
/// command, in `colors.muted` (`#8a8a8a`, 24-bit), then the colour reset. The core writes it; the app's UI suite
/// draws it from here. Control characters in the command are shown as `?` so a stored string can never drive the
/// terminal.
pub fn command_note(command: &str) -> String {
    let mut note = String::from("\x1b[38;2;138;138;138mPrevious command ");
    note.extend(command.chars().map(|ch| if ch.is_control() { '?' } else { ch }));
    note.push_str(" ended; not re-run\x1b[39m\r\n");
    note
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn send_and_close_defaults() {
        let send: TerminalSend = serde_json::from_value(json!({"id":"t_1","text":"hi"})).unwrap();
        assert!(send.enter && !send.force);
        let send: TerminalSend = serde_json::from_value(json!({"id":"t_1","text":"","enter":false})).unwrap();
        assert!(!send.enter);
        let close: TerminalClose = serde_json::from_value(json!({"id":"t_1"})).unwrap();
        assert!(!close.force);
        let new: TerminalNewAt = serde_json::from_value(json!({"argv":["sh"],"worktree":"w_1","focus":true})).unwrap();
        assert_eq!(new.worktree.as_deref(), Some("w_1"));
        assert_eq!((new.params.argv, new.params.focus), (vec!["sh".to_owned()], true));
        let scope: TerminalScope = serde_json::from_value(json!({})).unwrap();
        assert_eq!(scope, TerminalScope::default());
    }

    #[test]
    fn command_note_is_muted_and_neutralises_control_characters() {
        assert_eq!(
            command_note("cargo watch -x test"),
            "\x1b[38;2;138;138;138mPrevious command cargo watch -x test ended; not re-run\x1b[39m\r\n"
        );
        assert_eq!(
            command_note("a\x1b]0;x\x07b\nc\u{9b}d"),
            "\x1b[38;2;138;138;138mPrevious command a?]0;x?b?c?d ended; not re-run\x1b[39m\r\n"
        );
    }
}
