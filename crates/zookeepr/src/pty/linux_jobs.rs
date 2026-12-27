//! Linux only: what else runs in and from the shells of terminals, by `/proc`: the jobs that end with a shell, and what
//! outlives its terminal ([`detached`]) and ends only with the PTY holder's systemd unit.

use std::cell::OnceCell;
use std::fs;
use std::io;
use std::path::Path;

use rustix::fs::{AtFlags, CWD, FileType, StatxFlags, statx};
use zookeepr_proto::msg::MULTIPLEXER_CLIENTS;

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

/// Detached processes that are nobody's loss, by name: each starts again by itself when it is needed.
const PASSED_OVER: [&str; 22] = [
    // Keys and passphrases of the login: asked for again.
    "ssh-agent",
    "gpg-agent",
    "scdaemon",
    "dirmngr",
    "keyboxd",
    "keychain",
    "gnome-keyring-d",
    // The desktop's bus and what it starts.
    "dbus-daemon",
    "dbus-launch",
    "dbus-broker",
    "dbus-broker-lau",
    "dconf-service",
    "gvfsd",
    "at-spi-bus-laun",
    "at-spi2-registr",
    // Powerlevel10k's, by each prompt.
    "gitstatusd",
    // They hold what was copied until the next copy.
    "wl-copy",
    "xclip",
    "xsel",
    // Servers and caches that their own command starts on its next call.
    "adb",
    "watchman",
    "sccache",
];

/// The same by a part of the command line, where the name says too little (`java`, `git`, `ssh`, `dotnet`). They may stay in
/// the session of the shell that needed them.
const PASSED_OVER_COMMANDS: [&str; 8] = [
    // git's passwords, for 15 minutes.
    "credential-cache--daemon",
    // Build daemons that wait for the next build.
    "GradleDaemon",
    "KotlinCompileDaemon",
    "VBCSCompiler.dll",
    "MSBuild.dll /nologo /nodemode:",
    "rzc.dll",
    // `bazel(<workspace>)`, its server.
    "bazel(",
    // `ssh: <socket> [mux]`: a shared connection after its last session (`ControlPersist`).
    "[mux]",
];

/// What the streams of a process group are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Streams {
    /// One of them is a terminal, or this user may not read them (`sudo`): the user started it, and no prompt's helper
    /// runs as somebody else.
    Terminal,
    /// Files and `/dev/null`: redirected by who started it.
    Files,
    /// What was started has a pipe there or nothing at all: a program talks to it (gitstatus of Powerlevel10k). What it
    /// started in its turn may have pipes as it likes.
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
    let left = left.map(|member| Command::of(proc, member));
    names.extend(
        left.filter(|command| !command.passed_over())
            .map(|command| command.name),
    );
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
        // One that hears it ends, also below a script that does not (Node takes the signal back from `nohup`).
        let ignores = || of.iter().all(|member| ignores_hangup(proc, member.pid));
        let lasts = match streams(proc, &of) {
            Streams::Private => return None,
            Streams::Terminal => ignores(),
            // The shell hangs its own jobs up; one that `( … & )` started is not.
            Streams::Files => ignores() || !of.iter().any(|member| member.parent == shell.pid),
        };
        let named = of.iter().find(|member| member.pid == id).or_else(|| of.first())?;
        // Suspended: its server is not of this session.
        if MULTIPLEXER_CLIENTS.contains(&named.name.as_str()) {
            return None;
        }
        let command = Command::of(proc, named);
        (!command.passed_over()).then_some((command.name, lasts))
    };
    ids.into_iter().filter_map(group).collect()
}

fn streams(proc: &Path, group: &[&&Member]) -> Streams {
    let mut kind = Streams::Files;
    for member in group {
        let top = !group.iter().any(|other| other.pid == member.parent);
        let dir = proc.join(member.pid.to_string()).join("fd");
        for fd in ["0", "1", "2"] {
            let fd = dir.join(fd);
            match fs::read_link(&fd) {
                Ok(file) if file.starts_with("/dev/pts") || file == Path::new("/dev/tty") => return Streams::Terminal,
                Ok(file) if file == Path::new("/dev/null") => {}
                // By what it is: a fifo has a path too.
                Ok(_) if regular_file(&fd) => {}
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => return Streams::Terminal,
                _ if top => kind = Streams::Private,
                _ => {}
            }
        }
    }
    kind
}

/// Whether the descriptor at `fd` is open on a regular file, by what the kernel already knows: an ordinary `stat` of a
/// file on a network mount whose server is gone waits for it, and `core stop` with it.
fn regular_file(fd: &Path) -> bool {
    let kind = statx(CWD, fd, AtFlags::STATX_DONT_SYNC, StatxFlags::TYPE);
    kind.is_ok_and(|found| FileType::from_raw_mode(found.stx_mode.into()).is_file())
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

/// The command of a process.
struct Command {
    /// What the user calls it: `tmux` for `tmux: server`, the script an interpreter runs, and else the name.
    name: String,
    /// Its arguments, with spaces between them.
    line: String,
    /// WSL's relay of a Windows program, which stays open. Its process name is cut to 15 characters, so `.exe` may be gone
    /// from it.
    relay: bool,
}

impl Command {
    fn of(proc: &Path, member: &Member) -> Command {
        let base = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
        let line = fs::read(proc.join(member.pid.to_string()).join("cmdline")).unwrap_or_default();
        let line = String::from_utf8_lossy(&line);
        let mut raw = line.split('\0');
        let relay = raw.next() == Some("/init")
            && raw
                .next()
                .is_some_and(|program| program.to_ascii_lowercase().ends_with(".exe"));
        let line = line.trim_end_matches('\0').replace('\0', " ");
        let mut args = line.split(' ');
        let program = args.next().map(base).unwrap_or_default();
        // A program that gave itself a name is called by that.
        let runtime = runtime(&program).is_some_and(|name| member.name.starts_with(name));
        let script = args
            .next()
            .filter(|arg| !arg.starts_with('-') && arg.contains(['.', '/']));
        let name = match script {
            Some(script) if runtime => base(script),
            _ if runtime => program,
            _ => member.name.split(": ").next().unwrap_or_default().to_owned(),
        };
        Command { name, line, relay }
    }

    fn passed_over(&self) -> bool {
        self.relay || PASSED_OVER_COMMANDS.iter().any(|part| self.line.contains(part))
    }
}

/// The runtime that `program` is, whose first argument is what the user started: its name alone or with a version
/// (`python3.12`).
fn runtime(program: &str) -> Option<&'static str> {
    let version = |rest: &str| rest.chars().all(|c| c.is_ascii_digit() || c == '.');
    ["node", "bun", "deno", "python", "ruby", "perl"]
        .into_iter()
        .find(|name| program.strip_prefix(name).is_some_and(version))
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
