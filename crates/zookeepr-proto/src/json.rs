//! The larger messages from and to JSON, compiled in this crate. `serde_json::from_value` is generic: each crate that calls it
//! gets code of its own, which the app builds for speed. Here there is one copy, built for size, and `inline(never)` leaves
//! it here.

use serde::{Deserialize, Serialize};
use serde_json::{Result, Value};

/// A message that is read and written in this crate.
pub trait Json: Sized {
    /// # Errors
    /// `value` is no such message.
    fn from_json(value: Value) -> Result<Self>;

    /// # Errors
    /// It is not written: an event this build does not know.
    fn to_json(&self) -> Result<Value>;
}

macro_rules! json {
    ($($message:ty,)*) => {$(
        impl Json for $message {
            #[inline(never)]
            fn from_json(value: Value) -> Result<Self> {
                Self::deserialize(value)
            }

            #[inline(never)]
            fn to_json(&self) -> Result<Value> {
                self.serialize(serde_json::value::Serializer)
            }
        }
    )*};
}

json! {
    crate::agent::AgentSpawned,
    crate::errors::ErrorsList,
    crate::files::Bases,
    crate::files::Changes,
    crate::files::FileContent,
    crate::files::FileEntries,
    crate::files::FilePart,
    crate::files::FoundFiles,
    crate::handshake::Refused,
    crate::handshake::Welcome,
    crate::mgmt::CoreStatus,
    crate::model::ProjectView,
    crate::model::StatusView,
    crate::model::Worktree,
    crate::msg::CoreEvent,
    crate::msg::EventBody,
    crate::msg::Response,
    crate::msg::TerminalInfo,
    crate::msg::TerminalText,
    crate::notes::Notes,
    crate::notes::PlacedNote,
    crate::setup::SetupStatus,
    crate::skill::SkillStatus,
    crate::terminal::Detached,
    crate::update::AgentUpdated,
    crate::update::AgentVersions,
    crate::usage::Reading,
    crate::usage::RefreshResult,
    crate::worktree::Branches,
    crate::worktree::WorktreeCreated,
    crate::worktree::WorktreeRemoved,
    Vec<crate::closed::ClosedTab>,
    Vec<crate::files::FileDiff>,
}
