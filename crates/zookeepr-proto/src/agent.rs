//! `agent.spawn` (M3.A4–A6, D40, PLAN §Command table): start a harness in a new terminal, with zookeepr's session
//! id and the prompt as argv.

use serde::{Deserialize, Serialize};

use crate::handshake::Persistence;
use crate::msg::TerminalInfo;

/// `agent.spawn` [`AgentSpawn`] → [`AgentSpawned`].
pub const AGENT_SPAWN: &str = "agent.spawn";

/// `agent.spawn` params. Where it starts: `worktree` (a selector), `cwd`, or `project` (its root); with none, a
/// managed caller's own worktree, else the daemon's home. `prompt` and `prompt_file` exclude each other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSpawn {
    /// `claude`, `codex`, `omp` or `pi`.
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// An absolute path in the daemon's environment; its UTF-8 text is the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub focus: bool,
    /// Harness arguments after `--`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
}

/// How the initial prompt reached the harness: as one argv element, or there was none. Never typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptDelivery {
    Argv,
    None,
}

/// `agent.spawn` result: `{terminal, harness, session_id?, prompt, focused, persistence}` (AC-CLI-26).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSpawned {
    pub terminal: TerminalInfo,
    /// The harness key (`claude`, `codex`, `omp`, `pi`).
    pub harness: String,
    /// zookeepr's session id; absent for Codex until its own id is captured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub prompt: PromptDelivery,
    /// Whether the attached app was asked to show the tab (only with `focus`).
    #[serde(default)]
    pub focused: bool,
    pub persistence: Persistence,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn spawn_params_default_and_round_trip() {
        let p: AgentSpawn = serde_json::from_value(json!({"harness":"claude"})).unwrap();
        assert_eq!(
            p,
            AgentSpawn {
                harness: "claude".to_owned(),
                ..AgentSpawn::default()
            }
        );
        let full = json!({"harness":"pi","worktree":"w_1","prompt":"go","focus":true,"extra":["--model","x"]});
        let p: AgentSpawn = serde_json::from_value(full.clone()).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), full);
    }

    #[test]
    fn prompt_delivery_words() {
        assert_eq!(serde_json::to_value(PromptDelivery::Argv).unwrap(), json!("argv"));
        assert_eq!(serde_json::to_value(PromptDelivery::None).unwrap(), json!("none"));
    }
}
