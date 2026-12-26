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

/// The names of the jobs in the background of the shell `leader`, which is at its prompt: the process groups of its session
/// beside its own, each by its leader. A shell with job control gives every job a group. What a prompt starts for itself
/// while the shell comes up (`oh-my-posh serve`) stays in the shell's group and is none.
pub fn jobs_of(leader: u32, proc: &Path, seen: &Processes) -> Vec<String> {
    let mut jobs: Vec<&Member> = Vec::new();
    for member in seen.0.get_or_init(|| members(proc)) {
        if member.session != leader {
            continue;
        }
        match jobs.iter_mut().find(|job| job.group == member.group) {
            Some(job) if member.pid == member.group => *job = member,
            Some(_) => {}
            None => jobs.push(member),
        }
    }
    jobs.into_iter().map(|job| job.name.clone()).collect()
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

    #[test]
    fn jobs_are_the_other_groups_of_the_shells_session() {
        let root = std::env::temp_dir().join(format!("zk-pty-jobs-{}", std::process::id()));
        let process = |pid: u32, name: &str, state: &str, group: u32, session: u32| {
            fs::create_dir_all(root.join(pid.to_string())).unwrap();
            let rest = "0 ".repeat(15);
            let stat = format!("{pid} ({name}) {state} 1 {group} {session} {rest}77 0\n");
            fs::write(root.join(pid.to_string()).join("stat"), stat).unwrap();
        };
        process(10, "zsh", "S", 10, 10);
        process(11, "oh-my-posh", "S", 10, 10);
        // A pipeline is one job, by the name of its leader wherever that is listed.
        process(20, "npm (dev) x", "S", 20, 10);
        process(21, "tee", "S", 20, 10);
        process(30, "stopped", "T", 30, 10);
        process(40, "ended", "Z", 40, 10);
        process(50, "other", "S", 50, 49);
        let mut jobs = jobs_of(10, &root, &Processes::default());
        fs::remove_dir_all(&root).unwrap();
        jobs.sort();
        assert_eq!(jobs, ["npm (dev) x", "stopped"]);
    }

    #[test]
    fn zombie_cmdline_is_empty() {
        assert!(split_cmdline(b"").is_empty());
    }
}
