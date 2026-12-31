//! Closed tabs (DECISIONS "A closed tab can be opened again"): a core keeps a note of each, its session or folder and
//! not its program, and `terminal.reopen` opens one again.

use serde::{Deserialize, Serialize};

use crate::ids::TerminalId;
use crate::model::{Style, TerminalRec};

/// `terminal.closed` → the closed tabs whose folder is there, the last closed first ([`ClosedTab`]).
pub const TERMINAL_CLOSED: &str = "terminal.closed";
/// `terminal.reopen` [`TerminalReopen`] → the terminal (`terminal.new`'s result).
pub const TERMINAL_REOPEN: &str = "terminal.reopen";

/// How many closed tabs are kept and for how long.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClosedLimits {
    pub tabs: u32,
    pub days: u32,
}

impl Default for ClosedLimits {
    fn default() -> Self {
        Self { tabs: 20, days: 7 }
    }
}

/// The note `tabs.json` keeps of a closed tab: its record without its program, status and prompt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedRec {
    pub closed_ms: u64,
    pub terminal: TerminalRec,
}

/// A closed tab as `terminal.closed` tells it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedTab {
    /// The id the tab had; `terminal.reopen` takes it.
    pub id: TerminalId,
    /// Its title by the user, else its agent's name, else its folder's.
    pub title: String,
    /// The folder it comes back in.
    pub cwd: String,
    pub worktree: String,
    /// The harness whose conversation comes back; absent for a shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    pub closed_ms: u64,
    /// Its project or worktree is not in the list: it can be opened once that is back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off_list: bool,
    #[serde(flatten)]
    pub style: Style,
}

/// `terminal.reopen` params.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalReopen {
    /// The closed tab; absent: the last closed one that can be opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<TerminalId>,
    /// Ask the app to show it.
    #[serde(default)]
    pub focus: bool,
    /// The grid it starts at; absent: the one it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}
