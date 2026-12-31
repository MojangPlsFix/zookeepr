//! What a terminal asks of the app through its core: the environments of the window and the user's own programs, which
//! are the app's and not a core's (D43, DECISIONS "Agents and the environments").
//!
//! `app.ask` (CLI → core) becomes the event `app.asked` for the attached app, whose request `app.answer` the core passes on
//! as the reply. The core only carries it: the app decides, and it refuses a core behind SSH by the link it came over.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ErrorBody;
use crate::files::Against;
use crate::ids::TerminalId;
use crate::msg::OpOutcome;

/// `app.ask` [`AppAsk`] → what [`AppOp`] says; `not_available` without an app.
pub const APP_ASK: &str = "app.ask";
/// `app.answer` [`AppAnswer`] → `{}`, from the app connection that was asked.
pub const APP_ANSWER: &str = "app.answer";

/// What an app says in `hello.features` when it answers [`APP_ASKED`-events](AppAsked): the core asks no other.
pub const ANSWERS: &str = "app.asked";

/// What a core lists in `welcome.features` when it carries the questions about the user's own programs beside
/// [`AppOp::Program`].
pub const APP_PROGRAMS: &str = "app.programs";

/// How long a question without a [`AppAsk::timeout_s`] waits for the app, in seconds.
pub const ASK_TIMEOUT_S: u64 = 8;
/// The longest [`AppAsk::timeout_s`].
pub const ASK_TIMEOUT_MAX_S: u64 = 600;

/// `app.ask` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAsk {
    pub op: AppOp,
    /// For what may take long: a connection, a removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

impl AppAsk {
    /// How long the core waits for the answer, in seconds.
    pub fn wait_s(&self) -> u64 {
        self.timeout_s.unwrap_or(ASK_TIMEOUT_S).min(ASK_TIMEOUT_MAX_S)
    }
}

/// What the app is asked. An `env` is an environment's id or its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum AppOp {
    /// → `[`[`EnvRow`]`]`, in the order of the rail, then the hidden ones, then the distros that the user has not added.
    EnvList,
    /// A server → [`EnvRow`], once it is connected. A distro is the user's to add.
    EnvAdd {
        address: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// → [`EnvRow`]. What is absent stays; `none` as icon or colour and an empty name bring the default back. Only a server
    /// has an address.
    EnvEdit {
        env: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
    },
    /// Takes a server or a distro out of the list → [`EnvRemoved`]. `uninstall`: zookeepr is taken off the server first. `force`: also while
    /// terminals run there.
    EnvRemove {
        env: String,
        #[serde(default)]
        uninstall: bool,
        #[serde(default)]
        force: bool,
    },
    /// → [`EnvRow`], once it is connected.
    EnvConnect { env: String },
    /// → [`EnvRow`]. `force`: also where its terminals end with the connection.
    EnvDisconnect {
        env: String,
        #[serde(default)]
        force: bool,
    },
    /// → [`EnvRow`]. `force` as for [`AppOp::EnvDisconnect`]: a hidden environment is not connected.
    EnvShow {
        env: String,
        shown: bool,
        #[serde(default)]
        force: bool,
    },
    /// To place `order` on the rail, 0 first → [`EnvRow`].
    EnvMove { env: String, order: u32 },
    /// The core's alone, for `--focus`: brings the target before the user → `{"focus": `[`FocusOutcome`]`}`.
    ///
    /// [`FocusOutcome`]: crate::msg::FocusOutcome
    Show(crate::msg::Activate),
    /// The command of the user's own program `name` (`[[programs]]`) → [`Program`].
    Program { name: String },
    /// → `[`[`ProgramRow`]`]`: the user's own programs in the order of his menu, without their commands, which may hold a
    /// token.
    ProgramList,
    /// Puts one below the others → [`ProgramRow`]. Nothing is started.
    ProgramAdd {
        name: String,
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// → [`ProgramRow`]. What is absent stays; its shortcut stays with it. `none` as icon or colour takes it away.
    ProgramEdit {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// → [`ProgramRemoved`]. Its shortcut goes with it; a terminal it runs in stays.
    ProgramRemove { name: String },
    /// Asks for zookeepr's newest release now → [`UpdateChecked`]. Nothing is installed.
    UpdateCheck,
    /// → `[`[`ConfigRow`]`]`: the settings whose key starts with `section`; without one all but the shortcuts (`keys`).
    ConfigList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
    },
    /// → [`ConfigRow`]. A `key` is the dotted path in `config.toml`.
    ConfigGet { key: String },
    /// `value` as it is written in `config.toml`, a word also without quotes → [`ConfigRow`].
    ConfigSet { key: String, value: String },
    /// Back to the default → [`ConfigRow`].
    ConfigReset { key: String },
    /// Shows a file in the app's tab for files → `{}`. The file is one of the environment that asks.
    FileOpen {
        /// A worktree selector as the caller wrote it; the core hands the app the worktree's id.
        worktree: String,
        /// Relative to the worktree's root, as `files.read` takes it.
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        /// Bring it before the user; without, nothing he looks at changes and no keyboard focus moves.
        #[serde(default)]
        focus: bool,
    },
    /// Shows what changed in a worktree in the app's sidebar → `{}`; with `path` at that file.
    ChangesOpen {
        /// As in [`AppOp::FileOpen`].
        worktree: String,
        #[serde(default)]
        against: Against,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// As in [`AppOp::FileOpen`].
        #[serde(default)]
        focus: bool,
    },
    /// One that a newer build asks: refused, never sent.
    #[serde(other)]
    Unknown,
}

/// The event `app.asked`, for the attached app alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAsked {
    /// What [`AppAnswer::ask`] names.
    pub ask: u64,
    /// The terminal the question comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<TerminalId>,
    pub op: AppOp,
}

/// `app.answer` params: `{ask, ok}` or `{ask, err}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppAnswer {
    pub ask: u64,
    #[serde(flatten)]
    pub outcome: OpOutcome,
}

impl AppAnswer {
    pub fn new(ask: u64, result: Result<Value, ErrorBody>) -> AppAnswer {
        let outcome = match result {
            Ok(value) => OpOutcome::Ok(value),
            Err(error) => OpOutcome::Err(error),
        };
        AppAnswer { ask, outcome }
    }
}

/// What an environment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvRowKind {
    /// The computer the app runs on.
    Native,
    Wsl,
    /// A Linux server over SSH.
    Server,
    #[serde(other)]
    Unknown,
}

/// Whether an environment can be used now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvRowState {
    Connected,
    Connecting,
    /// A server that does not answer; the app tries it again by itself.
    Away,
    /// Not connected until somebody connects it, or not running.
    Stopped,
    #[serde(other)]
    Unknown,
}

/// An environment as the app lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvRow {
    /// `native`, `wsl:<distro>` or `ssh:<key>`.
    pub id: String,
    pub name: String,
    pub kind: EnvRowKind,
    pub state: EnvRowState,
    /// Why a server is not connected, or a distro is not added, and who can change that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Of a server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Whether it is on the rail.
    pub shown: bool,
    /// Its place there, 0 first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// The user's own icon and colour, as `EnvEdit` takes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// [`AppOp::EnvRemove`]'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvRemoved {
    /// The id it had.
    pub removed: String,
    /// zookeepr is gone from the server too.
    pub uninstalled: bool,
}

/// [`AppOp::UpdateCheck`]'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateChecked {
    /// The version of the app that runs.
    pub installed: String,
    pub state: UpdateState,
    /// The newest release the app knows, also when it could not ask now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
    /// When GitHub was asked last, with an answer or not (Unix ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_ms: Option<u64>,
    /// Why there was no answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    Current,
    Newer,
    /// There was no answer, or this app never asks.
    #[serde(other)]
    Unknown,
}

/// A setting of `config.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfigRow {
    pub key: String,
    /// In force now.
    pub value: Value,
    pub default: Value,
    /// Whether the file sets it.
    pub set: bool,
    /// The values it takes, or `{min, max}`, or a sentence.
    pub allowed: Value,
    /// Its name and explanation on the settings page.
    pub title: String,
    pub about: String,
    /// What is wrong with it in the file, where it does not count then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Whether a command may change it.
    pub changeable: bool,
    /// Why not, and who does it how.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead: Option<String>,
}

/// [`AppOp::Program`]'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// The program and its arguments.
    pub command: Vec<String>,
    /// The look of its tab, as `terminal.new` takes it in the environment that asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// One of the user's own programs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRow {
    pub name: String,
    /// As [`AppOp::ProgramEdit`] takes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// [`AppOp::ProgramRemove`]'s result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramRemoved {
    /// The name it had.
    pub removed: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;
    use crate::msg::{Event, EventBody};

    #[test]
    fn a_question_reads_back_as_it_was_sent() {
        let ask: AppAsk =
            serde_json::from_value(json!({"op": {"do": "env_add", "address": "dev@box"}, "timeout_s": 9})).unwrap();
        let op = AppOp::EnvAdd {
            address: "dev@box".into(),
            name: None,
        };
        assert_eq!((&ask.op, ask.wait_s()), (&op, 9));
        let event = Event {
            seq: 4,
            body: EventBody::AppAsked(AppAsked { ask: 7, by: None, op }),
        };
        let wire = json!({"ev": "app.asked", "seq": 4, "ask": 7, "op": {"do": "env_add", "address": "dev@box"}});
        assert_eq!(serde_json::to_value(&event).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Event>(wire).unwrap(), event);
    }

    /// Nobody waits without an end, whatever the caller asks for.
    #[test]
    fn a_question_waits_a_limited_time() {
        let wait = |timeout_s| {
            AppAsk {
                op: AppOp::EnvList,
                timeout_s,
            }
            .wait_s()
        };
        assert_eq!((wait(None), wait(Some(1)), wait(Some(u64::MAX))), (8, 1, 600));
    }

    #[test]
    fn what_a_newer_build_asks_or_lists_is_unknown_and_no_mistake() {
        let op: AppOp = serde_json::from_value(json!({"do": "zz_future", "x": 1})).unwrap();
        assert_eq!(op, AppOp::Unknown);
        let row: EnvRow = serde_json::from_value(
            json!({"id": "x", "name": "x", "kind": "zz_future", "state": "zz_future", "shown": true}),
        )
        .unwrap();
        assert_eq!((row.kind, row.state), (EnvRowKind::Unknown, EnvRowState::Unknown));
    }

    #[test]
    fn an_answer_is_a_result_or_an_error() {
        let good = AppAnswer::new(3, Ok(json!([])));
        assert_eq!(serde_json::to_value(&good).unwrap(), json!({"ask": 3, "ok": []}));
        let bad = AppAnswer::new(3, Err(ErrorBody::new(ErrorCode::NeedsUser, "x")));
        let wire = json!({"ask": 3, "err": {"code": "needs_user", "message": "x"}});
        assert_eq!(serde_json::to_value(&bad).unwrap(), wire);
        assert_eq!(serde_json::from_value::<AppAnswer>(wire).unwrap(), bad);
    }
}
