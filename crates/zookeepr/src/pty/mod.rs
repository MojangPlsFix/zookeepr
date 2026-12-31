//! PTY spawn, IO and child lifecycle (D20, PLAN §PTY layer): M1.T5 Unix in `unix.rs`, M1.T6 Windows ConPTY in
//! `windows.rs` with the same shapes; the Windows command line, environment block and foreground choice are the
//! pure [`win_plan`].
//!
//! What a process is (its identity, parent, user, directory and foreground group) every OS answers its own way, with
//! the same functions: `linux.rs` and `windows/process.rs`. Another Unix gets a file beside `linux.rs`; until then
//! `unported.rs` refuses.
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

#[cfg(target_os = "linux")]
#[path = "linux_jobs.rs"]
mod jobs;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "linux")]
pub use jobs::{Processes, detached, jobs_of};
#[cfg(all(unix, not(target_os = "linux")))]
pub use os::{Processes, detached, jobs_of};
#[cfg(all(unix, not(target_os = "linux")))]
#[path = "unported.rs"]
mod os;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use os::{foreground_of, sys_pid_start, sys_process, sys_process_command, sys_process_cwd, sys_resume_user};
#[cfg(unix)]
pub use unix::{Kill, Pty, hostname, sys_default_signals, sys_new_session};
pub mod win_plan;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::process::{sys_pid_start, sys_process, sys_process_command, sys_process_cwd, sys_resume_user};
#[cfg(all(windows, test))]
pub(crate) use windows::snapshots;
#[cfg(windows)]
pub use windows::{Kill, Processes, Pty, detached, foreground_of, hostname, jobs_of, profile_dir};

/// Whether a console host stands between a program and its terminal, with a screen of its own and no scrollback:
/// ConPTY. A terminal that grows then gets its rows below, where the host has them ([`Terminal::
/// set_resize_pulls_scrollback`](zookeepr_vt::Terminal::set_resize_pulls_scrollback)).
pub const CONSOLE_HOST: bool = cfg!(windows);

/// The title the console of `program` has from the start: its name. Without one Windows takes the program's path, and a shell
/// puts back what it began with after every command, so it is none that the program set itself. `None` without a console host.
pub fn console_title(program: &std::ffi::OsStr) -> Option<String> {
    CONSOLE_HOST.then(|| win_plan::program_name(&program.to_string_lossy()).to_owned())
}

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

/// Machine-readable warnings about the PTY layer for the handshake: `conpty_inbox` when Windows runs on the
/// inbox ConPTY because the bundled one is missing or does not load ("status degraded", D20). Loads ConPTY.
pub fn warnings() -> Vec<String> {
    #[cfg(windows)]
    return windows::warnings();
    #[cfg(not(windows))]
    Vec::new()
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
    /// Width and height of a cell in pixels, which programs size pictures by; 0 is not known.
    pub cell: (u16, u16),
}

impl Size {
    /// A size whose cells have no known size in pixels.
    pub const fn new(cols: u16, rows: u16) -> Size {
        Size {
            cols,
            rows,
            cell: (0, 0),
        }
    }

    /// The same with cells of `width` × `height` pixels.
    pub fn with_cell(self, (width, height): (u32, u32)) -> Size {
        let px = |n| u16::try_from(n).unwrap_or(0);
        Size {
            cell: (px(width), px(height)),
            ..self
        }
    }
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

/// A shell of a terminal: its process, and that of the program in it that comes back by its own record.
#[derive(Clone, Copy, Debug)]
pub struct Shell {
    pub pid: u32,
    pub known: Option<u32>,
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

#[cfg(not(windows))]
impl Pty {
    /// [`Pty::spawn`]: only a console host has a screen of its own to be told that the terminal shows something
    /// already.
    pub fn spawn_at<O, E, I>(spec: &Spawn, _below: bool, output: O, exited: E, input: I) -> std::io::Result<Pty>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator + Send + 'static,
        I::Item: AsRef<[u8]>,
    {
        Pty::spawn(spec, output, exited, input)
    }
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

    #[cfg(windows)]
    #[test]
    fn a_process_that_runs_has_a_start_time_and_one_that_ended_has_none() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "set /p _="])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let start = sys_pid_start(pid).unwrap();
        assert_eq!((start.0, sys_pid_start(pid)), (pid, Some(start)));
        child.kill().unwrap();
        child.wait().unwrap();
        // `child` still holds its handle, so the pid is not another process's yet.
        assert_eq!(sys_pid_start(pid), None);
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
        let command = sys_process_command(me).map(|front| front.cmdline);
        assert_eq!(command, Some(std::env::args().collect()));
    }
}
