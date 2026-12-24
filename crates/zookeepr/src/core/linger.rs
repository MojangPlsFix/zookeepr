//! `core.linger` (docs/DECISIONS.md "Linux servers over SSH"): which processes leave the login's session, where to, and
//! what the answer is. The IO is in `ipc::linger` and `ipc::platform`.

use std::collections::{HashMap, HashSet};

use zookeepr_proto::linger::{LingerResult, LingerState};

/// Whether systemd keeps the user's manager without a login now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linger {
    On,
    /// The server refused it.
    Refused,
    /// There is no `loginctl`.
    NoTool,
}

/// The answer for `user`: `left` when something of the instance is still in a login's session.
pub fn answer(linger: Linger, left: bool, user: &str) -> LingerResult {
    let (state, command) = match (linger, left) {
        (Linger::On, false) => (LingerState::Kept, None),
        (Linger::On, true) => (LingerState::NextStart, None),
        (Linger::Refused, _) => (LingerState::NotAllowed, Some(command(user))),
        (Linger::NoTool, _) => (LingerState::NoLoginctl, None),
    };
    LingerResult { state, command }
}

/// What an administrator types for `user`: his name where it is one plain word, else the variable his shell has it in.
fn command(user: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-@".contains(c);
    let name = if user.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') && user.chars().all(plain) {
        user
    } else {
        "\"$USER\""
    };
    format!("sudo loginctl enable-linger {name}")
}

/// A process of the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    /// It runs as the core's own user: nobody may move another's.
    pub own: bool,
    /// It belongs to a login's session, which ends with it.
    pub in_session: bool,
    /// Its environment names this instance's socket: the core, a PTY holder, or a program of a terminal.
    pub marked: bool,
}

/// The processes to move: those of the instance that are in a login's session. A program that dropped its environment
/// counts by its parents. The user's other programs, his shell and `sshd` stay.
pub fn to_move(procs: &[Proc]) -> Vec<u32> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|proc| (proc.pid, proc)).collect();
    let ours = |proc: &Proc| {
        let mut seen = HashSet::new();
        let mut next = Some(proc);
        while let Some(proc) = next.filter(|proc| seen.insert(proc.pid)) {
            if proc.marked {
                return true;
            }
            next = by_pid.get(&proc.parent).copied();
        }
        false
    };
    procs
        .iter()
        .filter(|proc| proc.own && proc.in_session && ours(proc))
        .map(|proc| proc.pid)
        .collect()
}

/// The user's manager unit and the path below it of a process with this `/proc/<pid>/cgroup` that runs under it.
pub fn manager_path(cgroup: &str) -> Option<(&str, &str)> {
    cgroup.lines().find_map(|line| {
        let path = line.splitn(3, ':').nth(2)?;
        let unit = path.find("/user@")? + 1;
        let end = unit + path[unit..].find('/')?;
        path[unit..end]
            .ends_with(".service")
            .then(|| (&path[unit..end], &path[end..]))
    })
}

#[cfg(test)]
#[path = "linger_tests.rs"]
mod tests;
