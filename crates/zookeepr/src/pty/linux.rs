//! Linux only: what `/proc` says about processes (identity, parent, user, directory, the foreground group), and the
//! close-on-exec master.

use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::pty::OpenptFlags;

use super::{Foreground, Processes};
use crate::resume::pid;
use crate::resume::program::{Identity, Proc};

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

/// [`super::Front::pid`] of the terminal whose session leader is `leader`: its foreground group's leader while that is
/// not `leader` itself.
pub fn front_of(leader: u32) -> Option<u32> {
    let group = tpgid(Path::new("/proc"), leader).ok()?;
    (group != leader).then_some(group)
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
    fn zombie_cmdline_is_empty() {
        assert!(split_cmdline(b"").is_empty());
    }
}
