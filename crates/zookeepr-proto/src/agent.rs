//! `agent.spawn` (M3.A4–A6, D40, PLAN §Command table): start a harness in a new terminal, with zookeepr's session
//! id and the prompt as argv.

use serde::{Deserialize, Serialize};

use crate::handshake::Persistence;
use crate::ids::TerminalId;
use crate::model::{BlockKind, Reason, Shown, Word};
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
    /// No notification when the agent's turn is done; blocked and failed still notify. A daemon that predates the
    /// field ignores it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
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
    /// A way a newer daemon reports.
    #[serde(other)]
    Unknown,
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
    /// Whether the tab is in front (only with `focus`): as `focus` says, or else that the app was asked.
    #[serde(default)]
    pub focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<crate::msg::FocusOutcome>,
    pub persistence: Persistence,
}

/// `agent.list` [`AgentList`] → `[`[`Agent`]`]`.
pub const AGENT_LIST: &str = "agent.list";
/// `agent.send` ([`crate::terminal::TerminalSend`]) → [`crate::terminal::TerminalSent`]: `terminal.send`, refused
/// with `not_an_agent` for a terminal that is no agent.
pub const AGENT_SEND: &str = "agent.send";
/// `agent.output` ([`crate::msg::TerminalRead`]) → [`crate::msg::TerminalText`]: `terminal.read` for agents.
pub const AGENT_OUTPUT: &str = "agent.output";
/// `agent.wait` [`AgentWait`] → [`AgentWaited`].
pub const AGENT_WAIT: &str = "agent.wait";
/// `agent.mark_unread` ([`crate::msg::TerminalTarget`]) → `{}`: the agent's finished, seen result is unseen again
/// until its tab is left and entered (D39). `conflict` while it works, is blocked or has no finished turn. Also the
/// `welcome.features` entry of a daemon that takes it.
pub const AGENT_MARK_UNREAD: &str = "agent.mark_unread";
/// `agent.restart` [`AgentRestart`] → [`crate::msg::TerminalInfo`]: ends the agent and starts it again in its tab, in the
/// same conversation. `conflict` where it would not come back with that. Also the `welcome.features` entry of a daemon that
/// takes it.
pub const AGENT_RESTART: &str = "agent.restart";

/// `agent.restart` params: `force` also ends one that works or waits for an answer, or whose shell runs something in its
/// background.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRestart {
    pub id: TerminalId,
    #[serde(default)]
    pub force: bool,
}

/// `agent.list` params: only the agents of one project or one worktree (selectors), and/or showing one state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentList {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Shown>,
}

/// One `agent.list` row (PLAN §Command table). `state` is the displayed state, absent (`null`) until the agent
/// first reports one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub terminal: TerminalId,
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub state: Option<Shown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BlockKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    pub since_ms: u64,
    /// The status record's reported word (AC-AGENT-14/19); `state` is what it displays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<Word>,
    /// The status generations a consumer compares across polls: the report sequence, the completion count, the
    /// count the user has seen and the reason of the latest transition.
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub completion_gen: u32,
    #[serde(default)]
    pub seen_gen: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reason: Option<Reason>,
    pub seen: bool,
    /// The harness session; absent for Codex until its own id is captured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// A Codex resume without a captured id: its session is a guess (`resume --last`, D40).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session_ambiguous: bool,
    /// Spawned with `--quiet`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    pub running: bool,
    /// The project holding the agent's worktree, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The worktree id, else the worktree path.
    pub worktree: String,
}

/// `agent wait --until`: the only mode (D44).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Until {
    #[serde(rename = "turn-end")]
    TurnEnd,
    /// A mode a newer client asks for; the daemon refuses it.
    #[serde(other)]
    Unknown,
}

/// The default `agent wait` timeout, in seconds; it stays under Claude's 2-minute Bash default.
pub const WAIT_TIMEOUT_S: u64 = 110;

/// The longest `agent wait` timeout, in seconds (PLAN §Command table): a larger one is cut to it, so a waiter whose
/// caller went away unnoticed never holds the daemon longer.
pub const WAIT_TIMEOUT_MAX_S: u64 = 600;

/// `agent wait` params: the first of `ids` to end its turn wins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWait {
    pub ids: Vec<TerminalId>,
    pub until: Until,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

impl AgentWait {
    /// The timeout in seconds, at most [`WAIT_TIMEOUT_MAX_S`].
    pub fn timeout_s(&self) -> u64 {
        self.timeout_s.unwrap_or(WAIT_TIMEOUT_S).min(WAIT_TIMEOUT_MAX_S)
    }
}

/// `agent wait` result: the terminal that matched (the first id on a timeout), why it did, and its latest result
/// generation. `timed_out` is a check-in, not a failure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWaited {
    pub terminal: TerminalId,
    pub state: Option<Shown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    pub completion_gen: u32,
    pub timed_out: bool,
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
        let full =
            json!({"harness":"pi","worktree":"w_1","prompt":"go","focus":true,"quiet":true,"extra":["--model","x"]});
        let p: AgentSpawn = serde_json::from_value(full.clone()).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), full);
    }

    #[test]
    fn wait_params_default_and_wire_words() {
        let w: AgentWait = serde_json::from_value(json!({"ids":["t_1"],"until":"turn-end"})).unwrap();
        assert_eq!(w.timeout_s(), 110);
        let w: AgentWait = serde_json::from_value(json!({"ids":["t_1"],"until":"turn-end","timeout_s":7})).unwrap();
        assert_eq!(w.timeout_s(), 7);
        let w: AgentWait = serde_json::from_value(json!({"ids":["t_1"],"until":"turn-end","timeout_s":600})).unwrap();
        assert_eq!(w.timeout_s(), 600);
        let w: AgentWait = serde_json::from_value(json!({"ids":["t_1"],"until":"turn-end","timeout_s":601})).unwrap();
        assert_eq!(w.timeout_s(), WAIT_TIMEOUT_MAX_S, "capped");
        let w: AgentWait = serde_json::from_value(json!({"ids":["t_1"],"until":"idle"})).unwrap();
        assert_eq!(w.until, Until::Unknown, "the core refuses it");
        let list: AgentList = serde_json::from_value(json!({"state":"blocked"})).unwrap();
        assert_eq!(list.state, Some(Shown::Blocked));
    }

    #[test]
    fn prompt_delivery_words() {
        assert_eq!(serde_json::to_value(PromptDelivery::Argv).unwrap(), json!("argv"));
        assert_eq!(serde_json::to_value(PromptDelivery::None).unwrap(), json!("none"));
    }
}

/// `agent.report_session` [`SessionReport`] → `{}`: a harness's session hook or extension names the session of the
/// agent the user typed into a shell tab (D41, User decisions 2026-12-19). Accepted only on a `reporter`
/// connection.
pub const AGENT_REPORT_SESSION: &str = "agent.report_session";

/// `agent.report_session` params, as `zookeepr agent report-session` sends them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionReport {
    /// The shell tab the agent runs in (its `ZOOKEEPR_TERMINAL_ID`).
    pub terminal: TerminalId,
    /// `claude`, `codex`, `omp` or `pi`.
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The session's transcript or session file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// How the session started (`startup`, `resume`, `clear`, `compact`, `fork`, …), as the harness says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The options the agent was started with, as it tells them itself: its command line may no longer hold them. Only those
    /// that a resume repeats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    /// Increases with every report (the reporter's wall clock in ns): a lower one than the last accepted is stale.
    pub seq: u64,
}
