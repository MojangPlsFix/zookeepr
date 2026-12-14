//! PTY spawn, IO and child lifecycle (D20, PLAN §PTY layer): M1.T5 Unix in `unix.rs`; M1.T6 adds the Windows
//! ConPTY half beside it under `#[cfg(windows)]` with the same shapes.
//!
//! A `Pty` runs one program on its own terminal and owns three threads:
//! - the reader blocks until output (or cancel) and hands every chunk to the `output` callback;
//! - the writer writes each `input` item whole, blocking only while the kernel buffer is full;
//! - the waiter reaps the direct child independently of PTY EOF, lets the reader drain for at most
//!   [`EXIT_DRAIN`], then calls `exited` after the last `output` call.
//!
//! An idle terminal costs no wakeups: every thread blocks in the kernel until something happens.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Kill, Pty};

/// Bound on the final-output drain after the direct child exits. A descendant that still holds the terminal
/// does not delay the exit event beyond it.
pub const EXIT_DRAIN: Duration = Duration::from_millis(200);

/// Time between the hangup and the hard kill of a program that is still running.
pub const KILL_GRACE: Duration = Duration::from_millis(500);

/// Size of the reader's buffer (PLAN §Threading model).
pub const READ_BUFFER: usize = 64 * 1024;

/// Terminal size in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

/// What to start on a new terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spawn {
    /// Program and arguments; the program is looked up on the `PATH` of `env`.
    pub argv: Vec<OsString>,
    /// Working directory; spawning fails when it does not exist.
    pub cwd: PathBuf,
    /// The child's whole environment: nothing else is inherited.
    pub env: Vec<(OsString, OsString)>,
    pub size: Size,
}

/// How the direct child ended. `code` is set for a normal exit, `signal` (Unix only) for a kill by signal; both
/// are `None` when the status could not be collected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// The terminal's foreground process, read on demand only (never polled).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreground {
    /// Process id of the foreground group's leader.
    pub pid: u32,
    /// Short program name.
    pub comm: String,
    pub cmdline: Vec<String>,
    pub cwd: PathBuf,
}
