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

/// `argv` as a program that starts only once a line reaches its input, and ends without starting when that closes first:
/// what waits for the note that it runs is never left running without one. Its process id stays the same.
pub fn sys_gated(argv: &[String]) -> Option<Vec<String>> {
    let gate = "read -r _ && exec \"$0\" \"$@\" </dev/null";
    Some(
        ["/bin/sh", "-c", gate]
            .map(str::to_owned)
            .into_iter()
            .chain(argv.iter().cloned())
            .collect(),
    )
}

/// Whether anything still runs of the session that `pid`, started at `start`, leads or led. While it does, no other
/// process gets that id.
pub fn sys_session_runs((pid, start): (u32, u64)) -> bool {
    if crate::pty::sys_pid_start(pid).is_some_and(|now| now != (pid, start)) {
        return false;
    }
    let Some(leader) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    let alive = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| runs_in(&stat, leader.as_raw_nonzero().get()));
    alive || !members(leader).is_empty()
}

/// Ends the session that `pid`, started at `start`, leads. One whose leader is gone is left alone: nothing proves that it
/// is still the same.
pub fn sys_end_session((pid, start): (u32, u64)) {
    if crate::pty::sys_pid_start(pid) == Some((pid, start))
        && let Some(leader) = i32::try_from(pid).ok().and_then(Pid::from_raw)
    {
        ProcessTree(leader).end();
    }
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
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero()))
                .is_ok_and(|stat| runs_in(&stat, session))
        })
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
}
