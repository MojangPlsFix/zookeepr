//! Linux only: what else runs in and from the shells of terminals, by `/proc`: the jobs that end with a shell, and what
//! outlives its terminal ([`detached`]) and ends only with the PTY holder's systemd unit.

use std::cell::OnceCell;
use std::fs;
use std::io;
use std::path::Path;

use super::Shell;
use super::os::tpgid;
use crate::agent::harness::is_shared_daemon;
use crate::resume::pid;

/// The live processes, read once when first needed and shared by the terminals read together.
#[derive(Default)]
pub struct Processes(OnceCell<Vec<Member>>);

struct Member {
    pid: u32,
    parent: u32,
    group: u32,
    session: u32,
    name: String,
}

impl Processes {
    fn read(&self, proc: &Path) -> &[Member] {
        self.0.get_or_init(|| members(proc))
    }
}

/// Agents of the login and of tools, which start again by themselves when they are needed: no reason to ask.
const PASSED_OVER: [&str; 22] = [
    "ssh-agent",
    "gpg-agent",
    "scdaemon",
    "dirmngr",
    "keyboxd",
    "keychain",
    "gnome-keyring-d",
    "dbus-daemon",
    "dbus-launch",
    "dbus-broker",
    "dbus-broker-lau",
    "dconf-service",
    "gvfsd",
    "at-spi-bus-laun",
    "at-spi2-registr",
    "gitstatusd",
    "wl-copy",
    "xclip",
    "xsel",
    "adb",
    "watchman",
    "sccache",
];

/// What the streams of a process group are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Streams {
    /// One of them is a terminal, or this user may not read them (`sudo`): the user started it, and no prompt's helper
    /// runs as somebody else.
    Terminal,
    /// Files and `/dev/null`: redirected by who started it.
    Files,
    /// A pipe or none at all: a program talks to it (gitstatus of Powerlevel10k).
    Private,
}

/// The names of the jobs in the background of `shell` that end with it: the process groups of its session beside its own and
/// the one in front, each by its leader. Not the ones that outlive it ([`detached`]), and not the helpers of prompts.
pub fn jobs_of(shell: Shell, proc: &Path, seen: &Processes) -> Vec<String> {
    let jobs = groups(shell, proc, seen).into_iter();
    jobs.filter(|(_, lasts)| !lasts).map(|(name, _)| name).collect()
}

/// The names of what outlives the terminals it was started from (`nohup`, `setsid`, a tmux server) and is one of `units`, the
/// processes that go with the units of the PTY holders `holders`. A server is one, whatever it started; what a program in a
/// terminal started is that program's.
pub fn detached(shells: &[Shell], holders: &[u32], units: &[u32], proc: &Path, seen: &Processes) -> Vec<String> {
    let held = shells.iter().filter(|shell| units.contains(&shell.pid));
    let mut names: Vec<String> = held
        .flat_map(|shell| groups(*shell, proc, seen))
        .filter_map(|(name, lasts)| lasts.then_some(name))
        .collect();
    let all = seen.read(proc);
    // A terminal's session, whose groups are counted above or are its agent's.
    let of_terminal = |session: u32| {
        let leader = all.iter().find(|member| member.pid == session);
        leader.is_some_and(|leader| holders.contains(&leader.parent))
    };
    // Without a parent in a terminal or in a server that is counted already.
    let left = all.iter().filter(|member| {
        units.contains(&member.pid)
            && !units.contains(&member.parent)
            && !holders.contains(&member.pid)
            && !of_terminal(member.session)
            && !passed_over(&member.name)
    });
    names.extend(left.map(|member| program(proc, member)));
    names
}

/// The process groups of `shell`'s session beside its own, the one in front and that of its known program: the name, and
/// whether it outlives the terminal.
fn groups(shell: Shell, proc: &Path, seen: &Processes) -> Vec<(String, bool)> {
    let all = seen.read(proc).iter();
    let session: Vec<&Member> = all.filter(|member| member.session == shell.pid).collect();
    let mut ids: Vec<u32> = session.iter().map(|member| member.group).collect();
    ids.sort_unstable();
    ids.dedup();
    let front = tpgid(proc, shell.pid).ok();
    let group = |id: u32| {
        let of: Vec<&&Member> = session.iter().filter(|member| member.group == id).collect();
        if id == shell.pid || Some(id) == front || of.iter().any(|member| Some(member.pid) == shell.known) {
            return None;
        }
        let ignores = || of.iter().any(|member| ignores_hangup(proc, member.pid));
        let lasts = match streams(proc, &of) {
            Streams::Private => return None,
            Streams::Terminal => ignores(),
            // The shell hangs its own jobs up; one that `( … & )` started is not.
            Streams::Files => ignores() || !of.iter().any(|member| member.parent == shell.pid),
        };
        let named = of.iter().find(|member| member.pid == id).or_else(|| of.first())?;
        Some((named.name.clone(), lasts))
    };
    ids.into_iter().filter_map(group).collect()
}

fn streams(proc: &Path, group: &[&&Member]) -> Streams {
    let mut kind = Streams::Files;
    for member in group {
        let dir = proc.join(member.pid.to_string()).join("fd");
        for fd in ["0", "1", "2"] {
            let fd = dir.join(fd);
            match fs::read_link(&fd) {
                Ok(file) if file.starts_with("/dev/pts") || file == Path::new("/dev/tty") => return Streams::Terminal,
                Ok(file) if file == Path::new("/dev/null") => {}
                // By what it is: a fifo has a path too.
                Ok(_) if fs::metadata(&fd).is_ok_and(|file| file.is_file()) => {}
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => return Streams::Terminal,
                _ => kind = Streams::Private,
            }
        }
    }
    kind
}

fn ignores_hangup(proc: &Path, pid: u32) -> bool {
    let status = fs::read_to_string(proc.join(pid.to_string()).join("status"));
    status.is_ok_and(|status| pid::status_ignores_hangup(&status))
}

/// Whether the detached process `name` is nobody's loss: an agent of the login, a harness's shared daemon, or the relay of
/// a Windows program, which stays open.
fn passed_over(name: &str) -> bool {
    PASSED_OVER.contains(&name) || name.starts_with("gitstatusd") || name.ends_with(".exe") || is_shared_daemon(name)
}

/// What the user calls detached `member`: `tmux` for `tmux: server`, and the script an interpreter runs.
fn program(proc: &Path, member: &Member) -> String {
    let base = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    let line = fs::read(proc.join(member.pid.to_string()).join("cmdline")).unwrap_or_default();
    let mut args = line.split(|byte| *byte == 0).map(String::from_utf8_lossy);
    let interpreter = args.next().map(|program| base(&program)).unwrap_or_default();
    let runs_scripts = ["node", "bun", "deno", "python", "ruby", "perl"]
        .iter()
        .any(|name| interpreter.starts_with(name));
    let script = args
        .next()
        .filter(|arg| runs_scripts && !arg.starts_with('-') && !arg.is_empty());
    match script {
        Some(script) => base(&script),
        None => member.name.split(": ").next().unwrap_or_default().to_owned(),
    }
}

fn members(proc: &Path) -> Vec<Member> {
    let Ok(dir) = fs::read_dir(proc) else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
            let (name, [parent, group, session]) = pid::stat_member(&stat)?;
            Some(Member {
                pid,
                parent,
                group,
                session,
                name: name.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "linux_jobs_tests.rs"]
mod tests;
