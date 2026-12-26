//! Linux only: what `/proc` says about processes (identity, parent, user, directory, the foreground group), and the
//! close-on-exec master.

use std::cell::OnceCell;
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::pty::OpenptFlags;

use super::Foreground;
use crate::resume::pid;
use crate::resume::program::{Identity, Proc};

/// The live processes outside their session leader's own process group, read once when first needed and shared by the
/// terminals read together.
#[derive(Default)]
pub struct Processes(OnceCell<Vec<Member>>);

struct Member {
    pid: u32,
    group: u32,
    session: u32,
    name: String,
}

/// The names of the jobs in the background of the shell `leader`: the process groups of its session beside its own and the
/// one in front, each by its leader, without the group of process `known`. Only what still holds the terminal
/// ([`on_terminal`]) is one: the helpers of prompts (gitstatus of Powerlevel10k, in a group of its own as long as the shell
/// lives) redirect all three.
pub fn jobs_of(leader: u32, proc: &Path, seen: &Processes, known: Option<u32>) -> Vec<String> {
    let all = seen.0.get_or_init(|| members(proc));
    let session: Vec<&Member> = all.iter().filter(|member| member.session == leader).collect();
    let mut groups: Vec<u32> = session.iter().map(|member| member.group).collect();
    groups.sort_unstable();
    groups.dedup();
    if groups.is_empty() {
        return Vec::new();
    }
    let front = tpgid(proc, leader).ok();
    let job = |group: u32| {
        let of = || session.iter().filter(move |member| member.group == group);
        let skipped = Some(group) == front || of().any(|member| Some(member.pid) == known);
        if skipped || !of().any(|member| on_terminal(proc, member.pid)) {
            return None;
        }
        let named = of().find(|member| member.pid == group).or_else(|| of().next())?;
        Some(named.name.clone())
    };
    groups.into_iter().filter_map(job).collect()
}

/// Whether one of the standard streams of process `pid` is a terminal. One whose streams this user may not read (`sudo`)
/// counts: the user started it, and no prompt's helper runs as somebody else.
fn on_terminal(proc: &Path, pid: u32) -> bool {
    let streams = proc.join(pid.to_string()).join("fd");
    ["0", "1", "2"].iter().any(|fd| match fs::read_link(streams.join(fd)) {
        Ok(file) => file.starts_with("/dev/pts") || file == Path::new("/dev/tty"),
        Err(err) => err.kind() == io::ErrorKind::PermissionDenied,
    })
}

fn members(proc: &Path) -> Vec<Member> {
    let Ok(dir) = fs::read_dir(proc) else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
            let (name, group, session) = pid::stat_member(&stat)?;
            (group != session).then(|| Member {
                pid,
                group,
                session,
                name: name.to_owned(),
            })
        })
        .collect()
}

/// A new terminal's master: close-on-exec, and never this process's controlling terminal.
pub(super) fn open_master() -> io::Result<OwnedFd> {
    Ok(rustix::pty::openpt(
        OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC,
    )?)
}

/// The pid and start time of live process `pid` (the resume duplicate guard's identity, PLAN Risk 6c).
pub fn sys_pid_start(pid: u32) -> Option<(u32, u64)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    pid::stat_start(&stat).map(|start| (pid, start))
}

/// What the system says about process `pid` (OSC 7577 owner validation): its identity, parent and effective uid; a
/// zombie is gone.
pub fn sys_process(pid: u32) -> Proc {
    let read = |file: &str| match fs::read_to_string(format!("/proc/{pid}/{file}")) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound || err.raw_os_error() == Some(libc::ESRCH) => Err(Proc::Gone),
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

/// The user this daemon accepts OSC 7577 reports as: its uid, when real and effective agree and it is not root.
/// `None` gives no terminal a token.
pub fn sys_resume_user() -> Option<String> {
    Some(rustix::process::getuid())
        .filter(|uid| *uid == rustix::process::geteuid() && !uid.is_root())
        .map(|uid| uid.as_raw().to_string())
}

/// The working directory of process `pid`, when readable.
pub fn sys_process_cwd(pid: u32) -> Option<String> {
    fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .and_then(|cwd| cwd.into_os_string().into_string().ok())
}

/// Process `pid` as `<proc>/<pid>/{comm,cmdline,cwd}` describes it.
pub(super) fn read_process(proc: &Path, pid: u32) -> io::Result<Foreground> {
    let dir = proc.join(pid.to_string());
    let comm = fs::read_to_string(dir.join("comm"))?;
    let cmdline = fs::read(dir.join("cmdline"))?;
    Ok(Foreground {
        pid,
        comm: comm.strip_suffix('\n').unwrap_or(&comm).to_owned(),
        cmdline: split_cmdline(&cmdline),
        cwd: fs::read_link(dir.join("cwd"))?,
    })
}

/// The foreground process group's leader of the terminal whose session leader is `leader` (a program a PTY holder
/// runs: the core has no descriptor of its terminal), from the `tpgid` of `<proc>/<leader>/stat`.
pub fn foreground_of(leader: u32, proc: &Path, _seen: &Processes) -> io::Result<Foreground> {
    let group = tpgid(proc, leader)?;
    read_process(proc, group)
}

/// Field 8 of `<proc>/<pid>/stat`: the foreground group of the process's controlling terminal.
fn tpgid(proc: &Path, pid: u32) -> io::Result<u32> {
    let stat = fs::read_to_string(proc.join(pid.to_string()).join("stat"))?;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "no foreground process group");
    let (_, fields) = stat.rsplit_once(')').ok_or_else(invalid)?;
    // `fields` starts at field 3 (state): field 8 is its sixth.
    let group: i64 = fields
        .split_whitespace()
        .nth(5)
        .and_then(|field| field.parse().ok())
        .ok_or_else(invalid)?;
    u32::try_from(group).ok().filter(|group| *group > 0).ok_or_else(invalid)
}

/// `/proc/<pid>/cmdline`: NUL-terminated arguments, empty for a zombie or a process inside `exec`.
fn split_cmdline(raw: &[u8]) -> Vec<String> {
    let raw = raw.strip_suffix(b"\0").unwrap_or(raw);
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split(|byte| *byte == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn foreground_fields_come_from_the_given_proc_root() {
        let root = std::env::temp_dir().join(format!("zk-pty-proc-{}", std::process::id()));
        let dir = root.join("4242");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("comm"), "zk-test-block\n").unwrap();
        fs::write(dir.join("cmdline"), b"zk-test-block\0--ignore-hup\0two words\0").unwrap();
        std::os::unix::fs::symlink("/tmp/zk-ü 空 白", dir.join("cwd")).unwrap();
        let found = read_process(&root, 4242);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            found.unwrap(),
            Foreground {
                pid: 4242,
                comm: "zk-test-block".into(),
                cmdline: vec!["zk-test-block".into(), "--ignore-hup".into(), "two words".into()],
                cwd: PathBuf::from("/tmp/zk-ü 空 白"),
            }
        );
    }

    /// A `/proc` with these processes; pts/7 is in front with group `front`.
    struct Table(PathBuf);

    impl Table {
        fn new(name: &str) -> Table {
            Table(std::env::temp_dir().join(format!("zk-pty-{name}-{}", std::process::id())))
        }

        fn add(&self, pid: u32, name: &str, state: &str, group: u32, front: u32, streams: [&str; 3]) {
            let dir = self.0.join(pid.to_string());
            fs::create_dir_all(dir.join("fd")).unwrap();
            let rest = "0 ".repeat(13);
            let stat = format!("{pid} ({name}) {state} 1 {group} 10 34823 {front} {rest}77 0\n");
            fs::write(dir.join("stat"), stat).unwrap();
            for (fd, file) in streams.iter().enumerate().filter(|(_, file)| !file.is_empty()) {
                std::os::unix::fs::symlink(file, dir.join("fd").join(fd.to_string())).unwrap();
            }
        }

        fn jobs(&self, known: Option<u32>) -> Vec<String> {
            jobs_of(10, &self.0, &Processes::default(), known)
        }
    }

    impl Drop for Table {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const TTY: [&str; 3] = ["/dev/pts/7"; 3];

    #[test]
    fn jobs_are_the_other_groups_that_hold_the_terminal() {
        let table = Table::new("jobs");
        table.add(10, "zsh", "S", 10, 60, TTY);
        table.add(11, "oh-my-posh", "S", 10, 60, TTY);
        // A pipeline is one job, by the name of its leader.
        table.add(19, "tee", "S", 20, 60, TTY);
        table.add(20, "npm (dev) x", "S", 20, 60, ["", "pipe:[1]", ""]);
        table.add(30, "stopped", "T", 30, 60, TTY);
        table.add(31, "quiet", "S", 31, 60, ["/dev/tty", "/w/log", "/w/log"]);
        table.add(40, "ended", "Z", 40, 60, TTY);
        // gitstatus of Powerlevel10k, as it runs beside every prompt.
        let piped = ["/tmp/gitstatus.fifo (deleted)", "pipe:[2]", "/dev/null"];
        table.add(50, "zsh", "S", 50, 60, ["", "/dev/null", "/dev/null"]);
        table.add(51, "gitstatusd", "S", 50, 60, piped);
        // An agent in front of them.
        table.add(60, "claude", "S", 60, 60, TTY);
        assert_eq!(table.jobs(None), ["npm (dev) x", "stopped", "quiet"]);
        assert_eq!(
            table.jobs(Some(19)),
            ["stopped", "quiet"],
            "the group of a known program"
        );
    }

    /// `sudo` in the background: its streams are root's to read, so it counts.
    #[test]
    fn a_job_whose_streams_cannot_be_read_counts() {
        use std::os::unix::fs::PermissionsExt;
        let table = Table::new("sudo");
        table.add(10, "zsh", "S", 10, 10, TTY);
        table.add(20, "sudo", "S", 20, 10, ["pipe:[1]"; 3]);
        assert_eq!(table.jobs(None), [] as [&str; 0]);
        let fds = table.0.join("20/fd");
        fs::set_permissions(&fds, fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads everything.
        let counted = !rustix::process::geteuid().is_root();
        assert_eq!(!table.jobs(None).is_empty(), counted);
        fs::set_permissions(&fds, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn zombie_cmdline_is_empty() {
        assert!(split_cmdline(b"").is_empty());
    }
}
