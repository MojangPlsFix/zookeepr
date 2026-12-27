//! The launcher's decisions (D10, D43, PLAN §Autostart 1): what a failed `connect` means for a managed or an
//! unmanaged caller, and the autostart sequence itself, run over an injected [`LaunchIo`] whose clock is injected
//! too, so the 15 s bounds are tested in virtual time.
//!
//! The sequence: connect; on a failure the [`action`] table decides. Only an unmanaged caller that found no
//! socket (`ENOENT`) or no listener (`ECONNREFUSED`, Windows 10061) autostarts: it takes `spawn.lock` (waiting up
//! to 15 s), connects again, ensures the versioned copy, waits until the previous daemon is gone, spawns
//! `core serve` detached and polls the socket for up to 15 s.

use std::fmt;
use std::io;
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};

/// How long a launcher waits for another launcher's `spawn.lock`.
pub const LOCK_WAIT: Duration = Duration::from_secs(15);
/// How long a launcher waits for the previous daemon to go and the new one to answer.
pub const START_WAIT: Duration = Duration::from_secs(15);
/// Poll interval of both waits.
pub const POLL: Duration = Duration::from_millis(10);
/// Every launcher failure is a transport error (D43).
pub const EXIT_TRANSPORT: i32 = 3;
/// The `hint` of `sandbox_denied` (D43, AC-CLI-05).
pub const SANDBOX_HINT: &str =
    "the core socket is blocked, probably by a sandbox: rerun the command with escalated permissions";

/// Whether a connection whose core closed it before sending a byte is followed by another launch, `elapsed`
/// after the caller first connected. A killed core's listener can still queue a connect for a moment after its
/// client connections closed (the kernel releases them first), so a caller that reconnects at their EOF may
/// reach it; the next launch finds or starts its successor. Only within [`START_WAIT`], so a core that never
/// answers still ends the caller.
pub fn relaunches(elapsed: Duration) -> bool {
    elapsed < START_WAIT
}

/// Who is connecting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// Inside a managed terminal (`ZOOKEEPR_SOCKET` set): never autostarts (D43).
    Managed,
    Unmanaged,
}

impl Caller {
    /// The caller for the value of `ZOOKEEPR_SOCKET`; an empty value counts as unset, as in the layout.
    pub fn from_socket_var(value: Option<&str>) -> Caller {
        match value {
            Some(v) if !v.is_empty() => Caller::Managed,
            _ => Caller::Unmanaged,
        }
    }
}

/// A failed `connect`, by cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// `ENOENT`: no socket file. On Windows (Server 2022) `WSAENETDOWN` (10050) when the socket's directory does
    /// not exist yet, as on an instance's first start.
    Missing,
    /// `ECONNREFUSED`: a socket file without a listener. On Windows a missing file reports this too (10061, S6), and
    /// `WSAEINVAL` (10022) a file whose core is just binding or going.
    Refused,
    /// `EACCES` or `EPERM` (Rust maps both to `PermissionDenied`; Windows `WSAEACCES` 10013 too).
    Denied,
    Other,
}

/// `WSAENETDOWN`: what an `AF_UNIX` connect to a path in a missing directory returns on Windows. Unix errno
/// values stay far below the Winsock range, so the raw code never means anything else.
pub const WSAENETDOWN: i32 = 10050;
/// `WSAEINVAL`: what an `AF_UNIX` connect returns on Windows in the moment a listener binds its file or goes.
pub const WSAEINVAL: i32 = 10022;

pub fn classify(err: &io::Error) -> Failure {
    match err.raw_os_error() {
        Some(WSAENETDOWN) => return Failure::Missing,
        Some(WSAEINVAL) => return Failure::Refused,
        _ => {}
    }
    match err.kind() {
        io::ErrorKind::NotFound => Failure::Missing,
        io::ErrorKind::ConnectionRefused => Failure::Refused,
        io::ErrorKind::PermissionDenied => Failure::Denied,
        _ => Failure::Other,
    }
}

/// What a failed `connect` leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Exit 3 `sandbox_denied`: no lock, no spawn.
    SandboxDenied,
    /// Take `spawn.lock` and start a daemon.
    Autostart,
    /// Exit 3 `unavailable`.
    Unavailable,
}

/// The decision table (D43): a managed caller never autostarts, and a permission error is `sandbox_denied` for
/// everyone.
pub fn action(caller: Caller, failure: Failure) -> Action {
    match (caller, failure) {
        (_, Failure::Denied) | (Caller::Managed, Failure::Missing | Failure::Refused) => Action::SandboxDenied,
        (Caller::Unmanaged, Failure::Missing | Failure::Refused) => Action::Autostart,
        (_, Failure::Other) => Action::Unavailable,
    }
}

/// Why no connection was made. Every case exits 3.
#[derive(Debug, PartialEq, Eq)]
pub enum LaunchError {
    SandboxDenied(String),
    Unavailable(String),
    /// Windows: the daemon could not leave the caller's job (D10).
    BreakawayDenied(String),
}

impl LaunchError {
    /// The `error` object of the CLI envelope.
    pub fn body(&self) -> ErrorBody {
        match self {
            LaunchError::SandboxDenied(message) => {
                ErrorBody::new(ErrorCode::SandboxDenied, message.as_str()).with_hint(SANDBOX_HINT)
            }
            LaunchError::Unavailable(message) => ErrorBody::new(ErrorCode::Unavailable, message.as_str()),
            LaunchError::BreakawayDenied(message) => ErrorBody::new(ErrorCode::BreakawayDenied, message.as_str()),
        }
    }
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (LaunchError::SandboxDenied(m) | LaunchError::Unavailable(m) | LaunchError::BreakawayDenied(m)) = self;
        f.write_str(m)
    }
}

/// Why a spawn failed.
#[derive(Debug)]
pub enum SpawnError {
    /// Windows: the job forbids breakaway, or the child landed in the caller's kill job (D10).
    BreakawayDenied(String),
    Failed(io::Error),
}

impl From<io::Error> for SpawnError {
    fn from(err: io::Error) -> Self {
        SpawnError::Failed(err)
    }
}

/// The effects the sequence needs. The real implementation is `launch::RealIo`.
pub trait LaunchIo {
    type Conn;
    type Lock;
    fn connect(&mut self) -> io::Result<Self::Conn>;
    /// `spawn.lock` without waiting; `None` while another launcher holds it.
    fn try_spawn_lock(&mut self) -> io::Result<Option<Self::Lock>>;
    /// Ensures the versioned copy (and collects old ones).
    fn prepare(&mut self) -> io::Result<()>;
    /// No previous daemon of this instance remains: `core.lock` is free and, under systemd, its units are
    /// inactive (their cgroup cleanup has finished).
    fn predecessor_gone(&mut self) -> io::Result<bool>;
    /// Starts `core serve` detached; returns once it is launched, not once it answers.
    fn spawn(&mut self) -> Result<(), SpawnError>;
    /// Why the spawned core ended before it answered, in its own words; `None` while it says nothing.
    fn spawn_failure(&mut self) -> Option<String>;
    /// Monotonic time since an arbitrary origin.
    fn now(&self) -> Duration;
    fn sleep(&mut self, duration: Duration);
}

/// The decision for a failed connect, as an error unless it is [`Action::Autostart`].
pub fn decide(caller: Caller, err: &io::Error, socket: &str) -> Result<(), LaunchError> {
    match action(caller, classify(err)) {
        Action::Autostart => Ok(()),
        // A sandbox can hide a socket as well as refuse it, so a missing one is named as what it may be.
        Action::SandboxDenied => Err(LaunchError::SandboxDenied(match classify(err) {
            Failure::Missing => {
                format!("there is no core socket at {socket}: no core runs there, or a sandbox hides it")
            }
            _ => format!("cannot connect to the core socket {socket}: {err}"),
        })),
        Action::Unavailable => Err(LaunchError::Unavailable(format!(
            "cannot connect to the core socket {socket}: {err}"
        ))),
    }
}

/// Connects, autostarting the daemon when the [`action`] table says so. `socket` names the path in messages.
pub fn ensure_daemon<I: LaunchIo>(io: &mut I, caller: Caller, socket: &str) -> Result<I::Conn, LaunchError> {
    match io.connect() {
        Ok(conn) => return Ok(conn),
        Err(err) => decide(caller, &err, socket)?,
    }
    let _lock = take_spawn_lock(io)?;
    match io.connect() {
        Ok(conn) => return Ok(conn),
        Err(err) => decide(caller, &err, socket)?,
    }
    io.prepare()
        .map_err(|err| LaunchError::Unavailable(format!("cannot prepare the versioned core: {err}")))?;
    let start = io.now();
    let timed_out = |io: &I| io.now() - start >= START_WAIT;
    loop {
        match io.predecessor_gone() {
            Ok(true) => break,
            Ok(false) => {}
            Err(err) => {
                return Err(LaunchError::Unavailable(format!(
                    "cannot check the previous core: {err}"
                )));
            }
        }
        if let Ok(conn) = io.connect() {
            return Ok(conn);
        }
        if timed_out(io) {
            return Err(LaunchError::Unavailable(
                "the previous core did not exit within 15 s".to_owned(),
            ));
        }
        io.sleep(POLL);
    }
    match io.spawn() {
        Ok(()) => {}
        Err(SpawnError::BreakawayDenied(message)) => return Err(LaunchError::BreakawayDenied(message)),
        Err(SpawnError::Failed(err)) => {
            return Err(LaunchError::Unavailable(format!("cannot start the core: {err}")));
        }
    }
    loop {
        if let Ok(conn) = io.connect() {
            return Ok(conn);
        }
        if let Some(why) = io.spawn_failure() {
            return Err(LaunchError::Unavailable(format!("the core did not start: {why}")));
        }
        if timed_out(io) {
            return Err(LaunchError::Unavailable(
                "the core did not answer within 15 s of its start".to_owned(),
            ));
        }
        io.sleep(POLL);
    }
}

/// Waits up to [`LOCK_WAIT`] for `spawn.lock`.
fn take_spawn_lock<I: LaunchIo>(io: &mut I) -> Result<I::Lock, LaunchError> {
    let start = io.now();
    loop {
        match io.try_spawn_lock() {
            Ok(Some(lock)) => return Ok(lock),
            Ok(None) => {}
            Err(err) => return Err(LaunchError::Unavailable(format!("cannot open spawn.lock: {err}"))),
        }
        if io.now() - start >= LOCK_WAIT {
            return Err(LaunchError::Unavailable(
                "another launcher held spawn.lock for 15 s".to_owned(),
            ));
        }
        io.sleep(POLL);
    }
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
