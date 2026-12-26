//! The processes of one program run outside a terminal (`crate::exec::tree`): its session, which the program leads
//! ([`crate::pty::sys_new_session`]). What makes a session of its own leaves it, as from a terminal.

use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

/// How often the session is read again for a process started while the others were ended.
const PASSES: usize = 5;

pub struct ProcessTree(Pid);

/// Starts `command` without a terminal as the leader of a session of its own: its tree.
pub fn sys_spawn_tree(command: &mut Command) -> io::Result<(Child, ProcessTree)> {
    crate::pty::sys_new_session(command);
    let child = command.spawn()?;
    let tree = ProcessTree(Pid::from_child(&child));
    Ok((child, tree))
}

/// A program run here goes on when this process is killed.
pub const OUTLIVES: bool = true;

/// Set for a gated program, to the id of its session: what descends from it is known by it, also once the leader is gone.
const MARK: &str = "ZOOKEEPR_UPDATER";

/// `argv` as a program that starts only once a line reaches its input, and ends without starting when that closes first:
/// what waits for the note that it runs is never left running without one. Its process id stays the same.
pub fn sys_gated(argv: &[String]) -> Option<Vec<String>> {
    let gate = format!("read -r _ && export {MARK}=$$ && exec \"$0\" \"$@\" </dev/null");
    Some(
        ["/bin/sh".to_owned(), "-c".to_owned(), gate]
            .into_iter()
            .chain(argv.iter().cloned())
            .collect(),
    )
}

/// The session that `pid`, started at `start`, leads or led; `None` once another process has that id.
fn session((pid, start): (u32, u64)) -> Option<Pid> {
    let other = crate::pty::sys_pid_start(pid).is_some_and(|now| now != (pid, start));
    i32::try_from(pid).ok().and_then(Pid::from_raw).filter(|_| !other)
}

/// Whether anything still runs of the session that `pid`, started at `start`, leads or led. While it does, no other
/// process gets that id.
pub fn sys_session_runs(process: (u32, u64)) -> bool {
    session(process).is_some_and(|leader| leads(leader) || !members(leader).is_empty())
}

/// Ends the session that `pid`, started at `start`, leads or led; whether nothing of it runs any more. Its members are
/// what it started and did not leave it, as in [`ProcessTree`]: a session is joined by birth alone. That holds while its
/// leader lives, so the leader goes last. Once it is gone the id may name another session, and only what carries the
/// [`MARK`] of this one is ended and counts.
pub fn sys_end_session(process: (u32, u64)) -> bool {
    let Some(leader) = session(process) else { return true };
    let session = leader.as_raw_nonzero().get();
    let ours = |pid: Pid| {
        stat(pid).is_some_and(|stat| runs_in(&stat, session))
            && ((crate::pty::sys_pid_start(process.0) == Some(process) && leads(leader)) || marked(pid, leader))
    };
    for pid in members(leader).into_iter().chain([leader]) {
        end_if(pid, &ours);
    }
    // What is on its way out has no environment to know it by, but still holds its files: it is waited for.
    let runs = |pid: Pid| ours(pid) || stat(pid).is_some_and(|stat| runs_in(&stat, session) && exiting(&stat));
    !members(leader).into_iter().chain([leader]).any(runs)
}

/// Kills `pid` when it is one of `ours`: the process that was looked at, and none that got its id since.
fn end_if(pid: Pid, ours: &dyn Fn(Pid) -> bool) {
    use rustix::process::{PidfdFlags, pidfd_open, pidfd_send_signal};
    let pinned = pidfd_open(pid, PidfdFlags::empty());
    if !ours(pid) {
        return;
    }
    let _ = match pinned {
        Ok(pinned) => pidfd_send_signal(&pinned, Signal::KILL),
        // A kernel without them (before 5.3).
        Err(_) => rustix::process::kill_process(pid, Signal::KILL),
    };
}

/// Whether `leader` runs and leads its session.
fn leads(leader: Pid) -> bool {
    stat(leader).is_some_and(|stat| runs_in(&stat, leader.as_raw_nonzero().get()))
}

/// Whether `pid` was started with the [`MARK`] of the session of `leader`.
fn marked(pid: Pid, leader: Pid) -> bool {
    let mark = format!("{MARK}={}", leader.as_raw_nonzero());
    std::fs::read(format!("/proc/{}/environ", pid.as_raw_nonzero()))
        .is_ok_and(|env| env.split(|&byte| byte == 0).any(|var| var == mark.as_bytes()))
}

fn stat(pid: Pid) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero())).ok()
}

impl ProcessTree {
    /// Whether the program itself ended. It is not reaped: its id, which names the session, stays reserved.
    pub fn exited(&self, _child: &mut Child) -> io::Result<bool> {
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        Ok(rustix::process::waitid(WaitId::Pid(self.0), options)?.is_some())
    }

    /// Ends every process of the session.
    pub fn end(&self) {
        let _ = rustix::process::kill_process_group(self.0, Signal::KILL);
        // Members that lead a group of their own (an interactive shell's jobs).
        for _ in 0..PASSES {
            let mut found = false;
            for pid in members(self.0) {
                found |= rustix::process::kill_process(pid, Signal::KILL).is_ok();
            }
            if !found {
                return;
            }
        }
    }
}

/// The processes of session `leader` that still run, the leader aside (none where there is no `/proc`). Read from
/// `/proc`, not with `getsid`: that answers 0, which is no [`Pid`], for a session of another PID namespace.
fn members(leader: Pid) -> Vec<Pid> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let session = leader.as_raw_nonzero().get();
    dir.flatten()
        .filter_map(|entry| Pid::from_raw(entry.file_name().to_str()?.parse().ok()?))
        .filter(|&pid| pid != leader)
        .filter(|&pid| stat(pid).is_some_and(|stat| runs_in(&stat, session)))
        .collect()
}

/// Whether the process of `/proc/<pid>/stat` text `stat` belongs to `session` and is no zombie.
fn runs_in(stat: &str, session: i32) -> bool {
    // `pid (name) state ppid pgrp session …`; the name may hold anything, a `)` too.
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return false;
    };
    let mut fields = rest.split_ascii_whitespace();
    let state = fields.next();
    let of = fields.nth(2).and_then(|field| field.parse().ok());
    !matches!(state, Some("Z" | "X")) && of == Some(session)
}

/// Whether the process of `/proc/<pid>/stat` text `stat` has given up its memory, the first thing an ending one does.
fn exiting(stat: &str) -> bool {
    // `vsize`, the 23rd field.
    let size = stat
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_ascii_whitespace().nth(20));
    size == Some("0")
}

/// Whether `file` is this user's to replace: the file and its folder belong to the user (`_own` is Windows').
pub fn sys_is_own(file: &Path, _own: &[PathBuf]) -> bool {
    let me = rustix::process::geteuid().as_raw();
    let owned = |path: &Path| std::fs::metadata(path).is_ok_and(|meta| meta.uid() == me);
    owned(file) && file.parent().is_some_and(owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_is_read_from_the_stat_line() {
        assert!(runs_in("12 (a) b) S 1 12 7 0 -1", 7));
        assert!(!runs_in("12 (sh) S 7 7 12 0 -1", 7), "another session");
        assert!(!runs_in("12 (sh) Z 1 12 7 0 -1", 7), "a zombie");
        assert!(!runs_in("", 0) && !runs_in("12 (init) S 1", 0));
    }

    #[test]
    fn a_process_without_memory_is_exiting() {
        let stat = |size| format!("12 (a) b) R 1 12 7 0 -1 4 0 0 0 0 0 0 0 0 20 0 1 0 99 {size} 0 18");
        assert!(exiting(&stat("0")));
        assert!(!exiting(&stat("4096")) && !exiting("12 (sh) S 1"));
        assert!(!exiting(&super::stat(rustix::process::getpid()).unwrap()));
    }

    fn sh(script: &str) -> Vec<String> {
        ["/bin/sh", "-c", script].map(str::to_owned).to_vec()
    }

    /// Starts `argv` as a session whose leader ends at once and leaves `sleep` behind: its process, and what is left.
    fn orphaned(argv: &[String]) -> ((u32, u64), Pid) {
        use std::io::Write as _;
        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]).stdin(std::process::Stdio::piped());
        let (mut child, tree) = sys_spawn_tree(&mut command).unwrap();
        let process = crate::pty::sys_pid_start(child.id()).unwrap();
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        child.wait().unwrap();
        let left = members(tree.0);
        assert_eq!(left.len(), 1);
        (process, left[0])
    }

    /// The updater of a killed core whose leader is gone too: what is left of it is ended, and only then is it over.
    #[test]
    fn what_an_ended_leader_left_is_ended_and_waited_for() {
        let (process, _) = orphaned(&sys_gated(&sh("sleep 60 & exit 0")).unwrap());
        assert!(sys_session_runs(process));
        while !sys_end_session(process) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!sys_session_runs(process));
    }

    /// While the leader lives, the session is its own: what it started ends with it, marked or not.
    #[test]
    fn a_session_whose_leader_runs_ends_whole() {
        let mut command = Command::new("/bin/sh");
        command
            // The leader does not end by itself when what it waits for is ended before it.
            .args(["-c", "env -i sleep 60 & echo; wait; exec sleep 60"])
            .stdout(std::process::Stdio::piped());
        let (mut child, tree) = sys_spawn_tree(&mut command).unwrap();
        let process = crate::pty::sys_pid_start(child.id()).unwrap();
        std::io::Read::read_exact(&mut child.stdout.take().unwrap(), &mut [0]).unwrap();
        assert_eq!(members(tree.0).len(), 1);
        while !sys_end_session(process) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!child.wait().unwrap().success());
        // Killed, and gone as soon as the kernel gets to it.
        while !members(tree.0).is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Once the leader is gone its id may name a session of somebody else.
    #[test]
    fn a_session_without_the_mark_is_left_alone() {
        let (process, left) = orphaned(&sh("read -r _; sleep 60 & exit 0"));
        assert!(sys_session_runs(process));
        assert!(sys_end_session(process), "nothing proves that it is the updater's");
        assert!(sys_session_runs(process), "ended");
        rustix::process::kill_process(left, Signal::KILL).unwrap();
        // Killed, it counts until the kernel is through with it.
        while !sys_end_session((process.0, process.1 + 1)) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
