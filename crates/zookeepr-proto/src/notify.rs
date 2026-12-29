//! Attention and notifications (D30; PLAN §Requests, §Events): the `notify` request (`zookeepr notify`, M3.C1),
//! the `notify` event it and OSC 9/777 raise, and the `attention` event an agent's status raises (M3.A11). The
//! app turns both events into its own notifications; the daemon never shows one.

use serde::{Deserialize, Serialize};

use crate::ids::TerminalId;

/// `notify` [`Notify`] → [`NotifyResult`]: routed to the attached app as a `notify` event tagged with the caller's
/// terminal (a `terminal` in the params is ignored); dropped (`shown:false`) when no app is attached.
pub const NOTIFY: &str = "notify";

/// The `notify` event (OSC 9/777, `zookeepr notify`), and the `notify` request's params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notify {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub body: String,
}

/// `clipboard`: text a program in `terminal` put on the clipboard (OSC 52), at most 1 MiB; app-only, sent to the
/// current app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardWrite {
    pub terminal: TerminalId,
    pub text: String,
}

/// The `notify` result: whether an attached app was sent the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyResult {
    pub shown: bool,
}

/// The `attention` event: an agent asks for the user (it entered blocked, or has a new result) while its tab is
/// not watched. Sent only to the current app connection, at most once per terminal per 5 s; dropped when no app is
/// attached, never queued.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attention {
    pub terminal: TerminalId,
    pub reason: AttentionReason,
}

/// The `command_ended` event: a command the user started in a shell ran for long and ended while its tab is not watched.
/// Sent as [`Attention`] is. Nothing tells of one that he stopped, of an agent, or of what a command of an agent's started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandEnded {
    pub terminal: TerminalId,
    /// What he typed, short and without what reads like a secret; absent where the shell does not mark it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// How long it ran.
    pub ms: u64,
    /// Its exit code, where the shell says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
}

/// Why an agent asks for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionReason {
    /// It entered blocked (a permission prompt, a question).
    Blocked,
    /// A new error result (shown as blocked until seen, D39).
    Error,
    /// A new result: `done`, or idle after a turn from a harness that never reports done (D38).
    Done,
    /// A reason a newer daemon sends: the agent asks for the user, for something unnamed.
    #[serde(other)]
    Unknown,
}
