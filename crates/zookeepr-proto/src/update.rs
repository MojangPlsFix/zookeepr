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
