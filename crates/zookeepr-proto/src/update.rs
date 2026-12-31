//! Harness versions and updates (User decisions 2026-12-22, "Agent versions and updates"): `agent.versions` reads what
//! is installed in the core's environment and what is published, `agent.update` runs a harness's own updater. The row
//! types are additive: a state or outcome a newer core sends reads as `Unknown`, for which nothing is offered.

use serde::{Deserialize, Serialize};

use crate::error::ErrorBody;
use crate::ids::TerminalId;

/// `agent.versions` [`VersionsParams`] → [`AgentVersions`]. It may ask the publishers first, at most daily.
pub const AGENT_VERSIONS: &str = "agent.versions";
/// `agent.update` [`UpdateParams`] → op id, then [`AgentUpdated`]. Also the `welcome.features` entry of a daemon that
/// takes both methods.
pub const AGENT_UPDATE: &str = "agent.update";
/// `agent.session_update` [`SessionUpdateParams`] → `{}`: updates harnesses together with their sessions, or answers
/// what the `core` event's [`SessionUpdate`]s ask; how each goes on is told there. Also the `welcome.features` entry of
/// a daemon that takes it.
pub const AGENT_SESSION_UPDATE: &str = "agent.session_update";

fn is_false(set: &bool) -> bool {
    !set
}

/// `agent.versions` params: the harness keys to read; every installed one when empty.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionsParams {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<String>,
}

/// `agent.versions` result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentVersions {
    /// One row per installed harness, in chooser order.
    pub harnesses: Vec<HarnessVersion>,
    /// Whether this core asks what is published (`[agents] check_updates`, and never in an isolated instance).
    #[serde(default)]
    pub check: bool,
}

/// How the installed version compares with the published one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionState {
    /// Nothing newer is published.
    Current,
    /// A newer version is published.
    Newer,
    /// One of the two is not known; also a state a newer core sends.
    #[default]
    #[serde(other)]
    Unknown,
}

/// One installed harness.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessVersion {
    /// The harness key.
    pub harness: String,
    pub name: String,
    /// Absent when its `--version` gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
    /// The version its updater would install; absent until a check answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    /// When `latest` was read, Unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_ms: Option<u64>,
    #[serde(default)]
    pub state: VersionState,
    /// Whether `agent.update` can update it. Otherwise `manual` says how.
    #[serde(default)]
    pub updatable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<Manual>,
    /// An update of it runs now.
    #[serde(default, skip_serializing_if = "is_false")]
    pub updating: bool,
    /// The terminals it runs in: no update starts while there is one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<RunningIn>,
    /// Something the user should know, e.g. that this version is too old to report its status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// An install zookeepr does not touch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manual {
    pub reason: String,
    /// The command to run, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// A terminal an agent of the harness runs in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningIn {
    pub terminal: TerminalId,
    pub title: String,
    /// It works or waits for the user: nothing ends it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub busy: bool,
    /// The daemon can end it and bring its session back: it knows the session and what the agent is doing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub returns: bool,
    /// Nobody has written to it yet, so it has no session: the daemon can end it and start a new, empty one in its place.
    #[serde(default, skip_serializing_if = "is_false")]
    pub empty: bool,
    /// The user typed it into a shell, which ends and starts again with it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_shell: bool,
    /// It would come back with more access than it has, since what limits it cannot be set again: nothing ends it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub limited: bool,
}

impl RunningIn {
    /// Whether an update may end it, once it rests: it comes back with its session, or had none yet.
    pub fn comes_back(&self) -> bool {
        self.returns || self.empty
    }
}

/// `agent.session_update` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUpdateParams {
    pub op: SessionUpdateOp,
    pub harnesses: Vec<SessionUpdateOf>,
}

/// What the user wants. Each but `start` is about one round as it was shown, and changes nothing once that round is over
/// or further on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionUpdateOp {
    /// End the open sessions, once none works or is blocked, update and bring them back. Only this ends any.
    Start,
    /// [`SessionPhase::Asking`]: update, then resume the lost sessions.
    Update,
    /// [`SessionPhase::Asking`]: resume them without updating.
    Resume,
    /// [`SessionPhase::Waiting`]: do not wait any more.
    Cancel,
    /// [`SessionPhase::Failed`]: the failure was read.
    Read,
    /// What a newer app sends; refused.
    #[serde(other)]
    Unknown,
}

/// One harness of [`SessionUpdateParams`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUpdateOf {
    pub harness: String,
    /// [`SessionUpdate::round`]; not read for `start`.
    #[serde(default)]
    pub round: u64,
}

/// How far a [`SessionUpdate`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPhase {
    /// Its installed version is being read: its lost sessions may be asked about in a moment.
    Checking,
    /// Its lost sessions wait for the user's answer.
    Asking,
    /// Its idle sessions end once no agent of it works or is blocked (`waiting_for`).
    Waiting,
    /// Its sessions have ended and come back after the update, which runs.
    Updating,
    /// It was not updated (`error`); its sessions resumed on the installed version.
    Failed,
    /// A phase a newer core sends.
    #[default]
    #[serde(other)]
    Unknown,
}

/// The update of one harness and its sessions in the `core` event (User decisions 2026-12-22, "Update before the
/// restore").
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUpdate {
    pub harness: String,
    /// Tells this round from every other one, of an earlier core too.
    #[serde(default)]
    pub round: u64,
    pub name: String,
    #[serde(default)]
    pub phase: SessionPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The sessions that wait to come back.
    #[serde(default)]
    pub sessions: u32,
    /// The agents that work or are blocked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_for: Vec<RunningIn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    /// The updater's last lines when it did not end well, without secrets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
}

/// `agent.update` params: the harnesses to update, or `all` the installed ones that are not known to be current.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateParams {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub all: bool,
}

/// `agent.update` result, in the order they were done.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentUpdated {
    pub results: Vec<UpdateResult>,
}

/// How one update ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateOutcome {
    /// The installed version changed.
    Updated,
    /// Nothing newer to install.
    Current,
    /// Not zookeepr's to update: `manual` says how.
    Manual,
    /// Not started: `error` says why (an agent runs, another update does).
    Refused,
    /// It ran and the version is the old one, or unreadable.
    Failed,
    /// An outcome a newer core sends.
    #[default]
    #[serde(other)]
    Unknown,
}

/// The update of one harness.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateResult {
    pub harness: String,
    pub name: String,
    #[serde(default)]
    pub outcome: UpdateOutcome,
    /// The version before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The version read afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<Manual>,
    /// The terminals that kept it from starting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<RunningIn>,
    /// Set exactly when it was refused or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    /// The updater's last lines when it did not end well, without secrets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rows_of_a_newer_core_still_read() {
        let row: HarnessVersion =
            serde_json::from_value(json!({"harness": "x", "name": "X", "state": "zz_future", "zz": 1})).unwrap();
        assert_eq!((row.state, row.updatable), (VersionState::Unknown, false));
        let done: UpdateResult =
            serde_json::from_value(json!({"harness": "x", "name": "X", "outcome": "zz_future"})).unwrap();
        assert_eq!((done.outcome, done.error), (UpdateOutcome::Unknown, None));
    }

    /// A core that does not know of agents without a session yet tells nothing of them: they stay as they are.
    #[test]
    fn only_an_agent_told_to_return_or_to_be_empty_may_end() {
        for (told, may) in [
            (json!({}), false),
            (json!({"returns": true}), true),
            (json!({"empty": true}), true),
            (json!({"limited": true}), false),
        ] {
            let mut at = json!({"terminal": "t_00000001", "title": "api"});
            at.as_object_mut().unwrap().extend(told.as_object().unwrap().clone());
            let at: RunningIn = serde_json::from_value(at).unwrap();
            assert_eq!(at.comes_back(), may, "{told}");
        }
    }

    #[test]
    fn an_update_of_everything_is_asked_for_by_name() {
        // Left out, neither key means "all": the core refuses such a request.
        let none: UpdateParams = serde_json::from_value(json!({})).unwrap();
        assert_eq!((none.harnesses.len(), none.all), (0, false));
        assert_eq!(serde_json::to_value(&none).unwrap(), json!({}));
        let all = UpdateParams {
            all: true,
            ..UpdateParams::default()
        };
        assert_eq!(serde_json::to_value(all).unwrap(), json!({"all": true}));
    }
}
