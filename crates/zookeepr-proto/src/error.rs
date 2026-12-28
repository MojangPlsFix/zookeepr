//! Stable error kinds (PLAN §Errors, §CLI › Error codes, D43).
//!
//! The handshake's `refused{code}` namespace ([`crate::handshake::RefusedCode`], including the keeper-only
//! `already`) is separate from this list.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A stable snake_case error code. The set is PLAN's canonical list; the last two are client-side only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    ProjectNotFound,
    WorktreeNotFound,
    GroupNotFound,
    TerminalNotFound,
    NotInWorktree,
    /// `terminal.new`/`agent.spawn` with no project to place the terminal in (2026-12-14).
    NotInProject,
    /// `hint` lists the candidates.
    Ambiguous,
    Conflict,
    Busy,
    TargetBlocked,
    NotRunning,
    NotAnAgent,
    NotARepo,
    PathNotFound,
    PathExists,
    InvalidName,
    InvalidBranch,
    DirtyWorktree,
    LockedWorktree,
    IsMainWorktree,
    CallerInside,
    GitMissing,
    GitTooOld,
    /// git's stderr (≤ 4 KiB) in `message`.
    GitFailed,
    HarnessNotFound,
    PromptTooLong,
    PromptUnencodable,
    SpawnFailed,
    InputOverflow,
    /// A message was typed into an agent's input and still stands there.
    NotTaken,
    UsageDisabled,
    /// A harness's updater ran and its version is the old one, or several updates failed.
    UpdateFailed,
    /// What the app does was asked where no app can do it: none is connected, or the core is on a server. Or a picture that
    /// the core no longer keeps, or a file or folder its user may not read.
    NotAvailable,
    EnvNotFound,
    /// A server was not connected; `message` says why.
    NotConnected,
    /// Only the user can go on, in the window: a sign-in, a server's fingerprint.
    NeedsUser,
    /// The op id goes in `hint` for long operations.
    Timeout,
    ProtoMismatch,
    BreakawayDenied,
    Internal,
    /// Client-side: no daemon and autostart failed.
    Unavailable,
    /// Client-side: the socket is unreachable inside a managed terminal (D43).
    SandboxDenied,
    /// A code a newer build sends: an ordinary failed request whose `message` says what happened. Not in
    /// [`ErrorCode::ALL`] and never sent.
    #[serde(other)]
    Unknown,
}

impl ErrorCode {
    /// Every code, in PLAN order.
    pub const ALL: [ErrorCode; 43] = [
        ErrorCode::BadRequest,
        ErrorCode::ProjectNotFound,
        ErrorCode::WorktreeNotFound,
        ErrorCode::GroupNotFound,
        ErrorCode::TerminalNotFound,
        ErrorCode::NotInWorktree,
        ErrorCode::NotInProject,
        ErrorCode::Ambiguous,
        ErrorCode::Conflict,
        ErrorCode::Busy,
        ErrorCode::TargetBlocked,
        ErrorCode::NotRunning,
        ErrorCode::NotAnAgent,
        ErrorCode::NotARepo,
        ErrorCode::PathNotFound,
        ErrorCode::PathExists,
        ErrorCode::InvalidName,
        ErrorCode::InvalidBranch,
        ErrorCode::DirtyWorktree,
        ErrorCode::LockedWorktree,
        ErrorCode::IsMainWorktree,
        ErrorCode::CallerInside,
        ErrorCode::GitMissing,
        ErrorCode::GitTooOld,
        ErrorCode::GitFailed,
        ErrorCode::HarnessNotFound,
        ErrorCode::PromptTooLong,
        ErrorCode::PromptUnencodable,
        ErrorCode::SpawnFailed,
        ErrorCode::InputOverflow,
        ErrorCode::NotTaken,
        ErrorCode::UsageDisabled,
        ErrorCode::UpdateFailed,
        ErrorCode::NotAvailable,
        ErrorCode::EnvNotFound,
        ErrorCode::NotConnected,
        ErrorCode::NeedsUser,
        ErrorCode::Timeout,
        ErrorCode::ProtoMismatch,
        ErrorCode::BreakawayDenied,
        ErrorCode::Internal,
        ErrorCode::Unavailable,
        ErrorCode::SandboxDenied,
    ];
}

/// `detail` of a `not_a_repo` for a path with no work tree (a bare repository or a `.git` directory): unlike a
/// plain directory, it is never added as a folder project in its place.
pub const NO_WORK_TREE: &str = "no_work_tree";

/// The hint every `proto_mismatch` carries (D11, AC-PROTO-14).
pub const PROTO_MISMATCH_HINT: &str = "run `zookeepr core restart`";

/// `{code, message, hint?}`, plus the `core.restart {if_idle:true}` refusal details.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Set with `busy` from `core.restart {if_idle:true}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy: Option<Busy>,
    /// A finer reason within `code` that clients act on (such as [`NO_WORK_TREE`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> ErrorBody {
        ErrorBody {
            code,
            message: message.into(),
            hint: None,
            busy: None,
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> ErrorBody {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> ErrorBody {
        self.hint = Some(hint.into());
        self
    }

    pub fn bad_request(message: impl Into<String>) -> ErrorBody {
        ErrorBody::new(ErrorCode::BadRequest, message)
    }

    /// A request outside the management envelope on a connection whose `proto` did not match.
    pub fn proto_mismatch(message: impl Into<String>) -> ErrorBody {
        ErrorBody::new(ErrorCode::ProtoMismatch, message).with_hint(PROTO_MISMATCH_HINT)
    }
}

impl fmt::Display for ErrorBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for ErrorBody {}

/// Why `core.restart {if_idle:true}` refused: live terminals and outstanding work (D11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Busy {
    pub live_terminals: u32,
    /// Pending/backoff records, queued resumes, admitted spawns, in-flight mutations and long operations.
    pub pending: u32,
}
