//! The setup of an agent on the wire (User decisions 2026-12-22, PLAN §Agent setup): the skill and the session hook of
//! one harness as one thing with one status and one action. `setup.*` acts in the daemon's own environment; a core that
//! has it lists [`SETUP_STATUS`] in `welcome.features`. Every method answers with a [`SetupStatus`]; what went wrong
//! with one harness is in its row, never an error of the whole request.

use serde::{Deserialize, Serialize};

/// `setup.status {}` → [`SetupStatus`]; read-only. Also the feature's name.
pub const SETUP_STATUS: &str = "setup.status";
/// `setup.install` [`SetupInstall`] → [`SetupStatus`] afterwards, with the [`SetupRow::outcome`] of each harness that
/// was not complete before.
pub const SETUP_INSTALL: &str = "setup.install";
/// `setup.remove` [`SetupRemove`] → [`SetupStatus`] afterwards.
pub const SETUP_REMOVE: &str = "setup.remove";
/// `setup.answer` [`SetupAnswer`] → [`SetupStatus`] afterwards: the user saw the offer and installed nothing with it.
pub const SETUP_ANSWER: &str = "setup.answer";

/// `setup.install` params: these harnesses by key, or every one found here without a complete setup when omitted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupInstall {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harnesses: Option<Vec<String>>,
}

/// `setup.remove` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupRemove {
    pub harness: String,
}

/// `setup.answer` params.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupAnswer {
    pub answer: Answer,
}

/// How the user took the offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// The user looked at the agents page and decides there; a harness that appears later is offered.
    Choose,
    /// Nothing is offered again until the user opens the page.
    NotNow,
    /// An answer a newer app sends: a `bad_request`.
    #[serde(other)]
    Unknown,
}

/// The one status of a harness's setup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupState {
    NotInstalled,
    Installed,
    /// Set up in part, or by an earlier build.
    UpdateAvailable,
    /// The user edited the skill: it is never overwritten or deleted. The session hook is still zookeepr's.
    Modified,
    /// A file could not be read or changed; [`SetupRow::note`] says why.
    Failed,
    /// A state a newer daemon sends.
    #[serde(other)]
    Unknown,
}

/// The one thing to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupAction {
    Install,
    Update,
    Remove,
    /// An action a newer daemon offers: nothing is offered for it.
    #[serde(other)]
    Unknown,
}

/// What an install did for a harness that was not complete before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupOutcome {
    Done,
    /// The user's edited skill stays; the session hook is in place.
    Modified,
    Failed,
    #[serde(other)]
    Unknown,
}

/// One harness installed in the environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupRow {
    /// Its wire key, as in `harnesses`.
    pub harness: String,
    pub name: String,
    pub state: SetupState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<SetupAction>,
    /// One plain sentence: why it failed, what is missing or what stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The files it is made of, in the environment's own spelling.
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<SetupOutcome>,
    /// The user neither chose for it nor saw it offered yet: the app offers it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offer: bool,
}

/// The result of every `setup.*` method.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStatus {
    /// The harnesses found here, in the chooser's order.
    pub harnesses: Vec<SetupRow>,
    /// The user already answered for this environment once, so an offer is made without the question.
    #[serde(default)]
    pub answered: bool,
    /// `[resume] harness_hooks = false`: the setup is the skill alone.
    #[serde(default)]
    pub hooks_off: bool,
}

impl SetupStatus {
    /// The harnesses to offer, by key.
    pub fn offered(&self) -> Vec<String> {
        let offered = self.harnesses.iter().filter(|row| row.offer);
        offered.map(|row| row.harness.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_status_names_what_is_to_be_offered() {
        let status: SetupStatus = serde_json::from_value(json!({"harnesses": [
            {"harness": "claude", "name": "Claude Code", "state": "installed", "action": "remove"},
            {"harness": "pi", "name": "Pi", "state": "not_installed", "action": "install", "offer": true},
        ]}))
        .expect("a status");
        assert_eq!(status.offered(), ["pi"]);
        assert!(!status.answered && !status.hooks_off);
        let sent = serde_json::to_value(&status.harnesses[0]).expect("a row");
        assert_eq!(sent.get("offer"), None);
    }
}
