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
}
