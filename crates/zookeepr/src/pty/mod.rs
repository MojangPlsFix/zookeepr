//! PTY spawn, IO and child lifecycle (D20, PLAN §PTY layer): M1.T5 Unix in `unix.rs`, M1.T6 Windows ConPTY in
//! `windows.rs` with the same shapes; the Windows command line, environment block and foreground choice are the
//! pure [`win_plan`].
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
use std::time::{Duration, Instant};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Front, Kill, Pty, foreground_of, front_of, sys_new_session};
pub mod win_plan;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Front, Kill, Pty, foreground_of, front_of, profile_dir};

/// The bytes of an OS string for the PTY holder's wire: Unix, exactly its bytes; Windows, its UTF-8 (an unpaired
/// surrogate becomes U+FFFD).
pub fn os_bytes(text: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStrExt::as_bytes(text).to_vec();
    #[cfg(not(unix))]
    text.to_string_lossy().into_owned().into_bytes()
}

/// The inverse of [`os_bytes`].
pub fn os_string(bytes: Vec<u8>) -> OsString {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::from_vec(bytes);
    #[cfg(not(unix))]
    OsString::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// The base a new terminal's environment is built from: the daemon's own; on Windows refreshed from the registry
/// first (user and system variables as a new logon would see them), so a `PATH` the user changed after the
/// daemon started reaches new terminals.
pub fn base_env() -> Vec<(OsString, OsString)> {
    #[cfg(windows)]
    return windows::refreshed_env();
    #[cfg(not(windows))]
    std::env::vars_os().collect()
}

/// Whether `path` is a file someone may execute: Unix, a file with an execute bit (links followed); Windows runs
/// any file (the `PATHEXT` search picks which).
pub fn executable(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    return meta.is_file() && std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    meta.is_file()
}

/// This machine's name as shells put it in OSC 7 (`/proc/sys/kernel/hostname`; Windows `COMPUTERNAME`); empty
/// when unreadable.
pub fn hostname() -> String {
    #[cfg(windows)]
    return std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

/// Machine-readable warnings about the PTY layer for the handshake: `conpty_inbox` when Windows runs on the
/// inbox ConPTY because the bundled one is missing or does not load ("status degraded", D20). Loads ConPTY.
pub fn warnings() -> Vec<String> {
    #[cfg(windows)]
    return windows::warnings();
    #[cfg(not(windows))]
    Vec::new()
}

/// The pid and start time of live process `pid` (the resume duplicate guard's identity, PLAN Risk 6c), read from
/// `/proc`.
#[cfg(target_os = "linux")]
pub fn sys_pid_start(pid: u32) -> Option<(u32, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    crate::resume::pid::stat_start(&stat).map(|start| (pid, start))
}

/// No process identity outside Linux: the duplicate guard never holds a resume back there.
#[cfg(not(target_os = "linux"))]
pub fn sys_pid_start(_pid: u32) -> Option<(u32, u64)> {
    None
}

/// What the system says about process `pid` (OSC 7577 owner validation): its identity, parent and effective uid
/// from `/proc`; a zombie is gone.
#[cfg(target_os = "linux")]
pub fn sys_process(pid: u32) -> crate::resume::program::Proc {
    use crate::resume::pid;
    use crate::resume::program::{Identity, Proc};
    let read = |file: &str| match std::fs::read_to_string(format!("/proc/{pid}/{file}")) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound || err.raw_os_error() == Some(libc::ESRCH) => {
            Err(Proc::Gone)
        }
        Err(_) => Err(Proc::Unknown),
    };
    let facts = read("stat").and_then(|stat| {
        let (parent, start) = pid::stat_parent_start(&stat).ok_or(Proc::Gone)?;
        let status = read("status")?;
        let user = pid::status_uid(&status).ok_or(Proc::Unknown)?.to_owned();
        Ok(Proc::Alive {
            identity: Identity { pid, start },
            parent,
            user,
        })
    });
    facts.unwrap_or_else(|state| state)
}

/// What the system says about process `pid`: its identity, parent and user SID.
#[cfg(windows)]
pub fn sys_process(pid: u32) -> crate::resume::program::Proc {
    windows::process::process(pid)
}

/// No process facts elsewhere.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn sys_process(_pid: u32) -> crate::resume::program::Proc {
    crate::resume::program::Proc::Unknown
}

/// The user this daemon accepts OSC 7577 reports as: Linux its uid, when real and effective agree and it is not
/// root; Windows its SID, when not elevated. `None` gives no terminal a token.
pub fn sys_resume_user() -> Option<String> {
    #[cfg(target_os = "linux")]
    return Some(rustix::process::getuid())
        .filter(|uid| *uid == rustix::process::geteuid() && !uid.is_root())
        .map(|uid| uid.as_raw().to_string());
    #[cfg(windows)]
    return windows::process::user();
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// The working directory of process `pid`, when readable.
pub fn sys_process_cwd(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    return std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .and_then(|cwd| cwd.into_os_string().into_string().ok());
    #[cfg(windows)]
    return windows::process::cwd(pid);
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// Bound on the final-output drain after the direct child exits. A descendant that still holds the terminal
/// does not delay the exit event beyond it.
pub const EXIT_DRAIN: Duration = Duration::from_millis(200);

/// Time between the hangup and the hard kill of a program that is still running.
pub const KILL_GRACE: Duration = Duration::from_millis(500);

/// Size of the reader's buffer (PLAN §Threading model).
pub const READ_BUFFER: usize = 64 * 1024;

/// What a kill does next.
#[derive(Debug, PartialEq, Eq)]
enum Escalation {
    Done,
    Wait,
    Kill,
}

/// A kill escalates only while the program runs, from its deadline on.
fn escalation(exited: bool, now: Instant, deadline: Instant) -> Escalation {
    if exited {
        Escalation::Done
    } else if now < deadline {
        Escalation::Wait
    } else {
        Escalation::Kill
    }
}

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
    /// Empty for a zombie, and while the process is inside `exec` (the kernel switches `comm` before it lays out
    /// the new arguments).
    pub cmdline: Vec<String>,
    pub cwd: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escalation_kills_only_a_running_program_from_the_deadline_on() {
        let start = Instant::now();
        let deadline = start + KILL_GRACE;
        assert_eq!(
            escalation(false, start + Duration::from_millis(499), deadline),
            Escalation::Wait
        );
        assert_eq!(escalation(false, deadline, deadline), Escalation::Kill);
        assert_eq!(
            escalation(false, deadline + Duration::from_secs(5), deadline),
            Escalation::Kill
        );
        assert_eq!(escalation(true, start, deadline), Escalation::Done);
        assert_eq!(escalation(true, deadline, deadline), Escalation::Done);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn own_process_has_a_start_time() {
        let me = std::process::id();
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let start = crate::resume::pid::stat_start(&stat).unwrap();
        assert_eq!(sys_pid_start(me), Some((me, start)));
        assert_eq!(sys_pid_start(u32::MAX), None);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn no_process_identity_elsewhere() {
        assert_eq!(sys_pid_start(std::process::id()), None);
    }

    /// OSC 7577 owner validation reads these facts: this test process is alive as this user below a live parent,
    /// with a cwd; a pid nobody has is gone.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn own_process_facts_name_this_user_and_a_live_parent() {
        use crate::resume::program::Proc;
        let me = std::process::id();
        let Proc::Alive { identity, parent, user } = sys_process(me) else {
            panic!("this process is alive");
        };
        assert_eq!(identity.pid, me);
        assert_eq!(sys_process(me), sys_process(me), "a stable identity");
        assert!(matches!(sys_process(parent), Proc::Alive { identity: up, .. } if up.start <= identity.start));
        if let Some(resume_user) = sys_resume_user() {
            assert_eq!(user, resume_user);
        }
        assert_eq!(sys_process(u32::MAX - 1), Proc::Gone);
        assert!(sys_process_cwd(me).is_some_and(|cwd| !cwd.is_empty()));
    }
}
