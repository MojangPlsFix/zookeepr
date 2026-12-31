//! Daemon-internal subprocess runner: capped output, timeout kill, bounded worker pool (M1.D10).
//!
//! No wire method exposes this; git (M2), `wslpath` and usage (M4) call [`run`] or [`submit`].
//! [`tree`] is for what may take minutes: a run of its own, off the pool.
//! Jobs queue to a 2-thread pool and additionally pass a process-global semaphore of the same size.

pub mod cap;
pub mod plan;
mod sys;
pub mod tree;

use std::path::PathBuf;
use std::time::Duration;

pub use sys::{Pending, Pool, run, run_first, submit};

/// Worker threads of the global pool.
pub const WORKERS: usize = 2;
/// Children running at once, across every pool in the process.
pub const MAX_CONCURRENT: usize = 2;
/// Children running at once beside those, for what the user looks at and waits for ([`run_first`]).
pub const MAX_FIRST: usize = 2;
/// Default per-stream output cap.
pub const DEFAULT_MAX_OUTPUT: usize = 1024 * 1024;
/// Default wall-clock limit.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Requests to a program that answers them on its stdout: each is written once the one before has its answer, and stdin is
/// closed after the last one's, not before, for a program that stops at the end of its input.
#[derive(Debug, Clone)]
pub struct Dialogue {
    /// Each request with its number.
    pub requests: Vec<(u32, Vec<u8>)>,
    /// Whether the output so far has the answer to the request of that number.
    pub answered: fn(&str, u32) -> bool,
}

/// One command to run.
#[derive(Debug, Clone)]
pub struct ExecRequest {
    pub argv: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Bytes written to the child's stdin, then closed; `None` gives it an empty stdin.
    pub stdin: Option<Vec<u8>>,
    /// What is written to the child's stdin instead, one after another.
    pub dialogue: Option<Dialogue>,
    pub timeout: Duration,
    /// Bytes kept per output stream; the rest is dropped and a marker appended.
    pub max_output: usize,
    /// Variables set in the child on top of the inherited environment.
    pub env: Vec<(String, String)>,
    /// Variables removed from the child's environment (applied before `env`).
    pub env_remove: Vec<String>,
    /// Keep stdout's bytes too ([`ExecOutput::bytes`]): its text replaces what is not UTF-8.
    pub keep_bytes: bool,
}

impl ExecRequest {
    #[must_use]
    pub fn new<I, S>(argv: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            argv: argv.into_iter().map(Into::into).collect(),
            cwd: None,
            stdin: None,
            dialogue: None,
            timeout: DEFAULT_TIMEOUT,
            max_output: DEFAULT_MAX_OUTPUT,
            env: Vec::new(),
            env_remove: Vec::new(),
            keep_bytes: false,
        }
    }

    /// Keep stdout as bytes as well.
    #[must_use]
    pub fn keep_bytes(mut self) -> Self {
        self.keep_bytes = true;
        self
    }

    /// Remove `key` from the child's inherited environment.
    #[must_use]
    pub fn env_remove(mut self, key: impl Into<String>) -> Self {
        self.env_remove.push(key.into());
        self
    }

    /// Set `key=value` in the child's environment.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    #[must_use]
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    #[must_use]
    pub fn stdin(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(bytes.into());
        self
    }

    /// Ask `dialogue` on stdin.
    #[must_use]
    pub fn dialogue(mut self, dialogue: Dialogue) -> Self {
        self.dialogue = Some(dialogue);
        self
    }

    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    #[must_use]
    pub fn max_output(mut self, max_output: usize) -> Self {
        self.max_output = max_output;
        self
    }
}

/// A finished command. `code` is `None` when a signal ended it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// Stdout as it came, up to the cap, where [`ExecRequest::keep_bytes`] asked for it; else empty.
    pub bytes: Vec<u8>,
    /// Wall time from spawn to exit; time queued for a worker or a permit is not included.
    pub elapsed: Duration,
}

/// Why a command produced no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecError {
    /// `argv` is empty or its program name is empty.
    NoProgram,
    /// The program could not be started (not found, not executable, bad cwd).
    Spawn(String),
    /// The deadline passed; the child and its process group were killed.
    Timeout,
    /// Waiting for the child or reading its pipes failed.
    Io(String),
    /// The worker pool is unavailable.
    Pool(String),
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoProgram => f.write_str("no program to run"),
            Self::Spawn(e) => write!(f, "cannot start program: {e}"),
            Self::Timeout => f.write_str("command timed out"),
            Self::Io(e) => write!(f, "command I/O failed: {e}"),
            Self::Pool(e) => write!(f, "exec pool unavailable: {e}"),
        }
    }
}

impl std::error::Error for ExecError {}
