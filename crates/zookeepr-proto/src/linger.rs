//! `core.linger`: what a Linux server ends at logout is kept, on the user's one click ("Linux servers over SSH").

use serde::{Deserialize, Serialize};

/// `core.linger {}` → [`LingerResult`], and the `features` entry of a daemon that knows it. An app offers it only for a
/// server whose core warns of `logout_ends_terminals`. The core turns on that systemd keeps its user's manager without a
/// login (`loginctl enable-linger`, for its own user only) and moves itself and its terminals there out of the login's
/// session, so no program is ended or started again. Asked again it goes on with what is left to do, also after the user
/// turned it on himself.
pub const CORE_LINGER: &str = "core.linger";

/// How far `core.linger` got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LingerState {
    /// The core and its terminals outlive the logout. A `core` event says `durable` before this answer.
    Kept,
    /// The server does not let its user turn it on: [`LingerResult::command`] does. Nothing changed.
    NotAllowed,
    /// The server has no `loginctl`. Nothing changed.
    NoLoginctl,
    /// It is on, but something that runs could not be moved and still ends at logout; what the next core starts stays.
    NextStart,
    /// A state a newer daemon sends.
    #[serde(other)]
    Unknown,
}

/// `core.linger` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LingerResult {
    pub state: LingerState,
    /// What the user can type on the server instead, before he asks again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}
