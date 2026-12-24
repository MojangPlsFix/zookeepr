//! Linux only: the peer's uid (`SO_PEERCRED`), the boot facts and running executables from `/proc`, the start as a
//! transient `systemd --user` service, the `renameat2` flags and the directory watch (inotify). What another OS has to
//! answer in a file of its own; what every Unix shares is in `unix.rs` and `unix_file.rs`.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::fs::{RenameFlags, renameat_with};
use rustix::io::Errno;
use rustix::path::Arg;
use zookeepr_proto::layout::{Env, Platform};

use super::{Stream, sys_euid, sys_spawn_daemon};
use crate::core::boot::{BootFacts, parse_btime_ms, parse_linux_boot_id};
use crate::ipc::launch::detach::{self, Detach, Login};
use crate::ipc::launch::{DaemonCommand, SpawnError};

/// The peer's effective uid at `connect` time (`SO_PEERCRED`).
pub fn sys_peer_uid(stream: &Stream) -> io::Result<u32> {
    Ok(rustix::net::sockopt::socket_peercred(stream)?.uid.as_raw())
}

/// The current boot: the kernel boot id and `btime`. Unreadable facts are `None`.
pub fn sys_boot_facts() -> BootFacts {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    BootFacts {
        id: read("/proc/sys/kernel/random/boot_id").and_then(|text| parse_linux_boot_id(&text)),
        time_ms: read("/proc/stat").and_then(|stat| parse_btime_ms(&stat)),
    }
}

/// The executables of the processes this user can inspect (`/proc/<pid>/exe`), to keep version dirs in use.
pub fn sys_running_exes() -> io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir("/proc")?
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok())
        .collect())
}

/// Starts `cmd` detached from this process: as the transient user service `unit` where `caller` has a user systemd
/// manager that outlives its login (it gives the service its own log and working directory), else, or without `systemd-run`, by [`sys_spawn_daemon`].
pub fn sys_start_detached(unit: &str, caller: &Env, cmd: &DaemonCommand) -> Result<(), SpawnError> {
    if !user_manager(caller) {
        return sys_spawn_daemon(cmd);
    }
    let args: Vec<&str> = cmd.args.iter().map(String::as_str).collect();
    let argv = detach::systemd_argv(unit, &cmd.bin, &cmd.env, &args);
    match systemd_tool(&argv[0], &argv[1..], caller) {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(SpawnError::Failed(io::Error::other(format!(
            "systemd-run exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            tracing::warn!(unit, "systemd-run not found; starting it with setsid");
            sys_spawn_daemon(cmd)
        }
        Err(err) => Err(SpawnError::Failed(err)),
    }
}

/// Whether a service [`sys_start_detached`] started under a name that begins with `unit_prefix` may still have
/// processes.
pub fn sys_service_busy(unit_prefix: &str, caller: &Env) -> io::Result<bool> {
    if !user_manager(caller) {
        return Ok(false);
    }
    match systemd_tool("systemctl", &detach::list_units_argv(unit_prefix), caller) {
        Ok(out) => Ok(detach::units_busy(&String::from_utf8_lossy(&out.stdout))),
        // No systemctl: a start falls back to setsid, so no unit of ours can exist.
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

/// Whether what `caller` starts goes to its user systemd manager: one runs, and outlives the login. Another user's
/// (`$XDG_RUNTIME_DIR` after `su`) refuses the caller.
fn user_manager(caller: &Env) -> bool {
    let private = detach::systemd_private(Platform::Linux, caller);
    let ours = |path: PathBuf| std::fs::metadata(path).is_ok_and(|md| md.uid() == sys_euid());
    private.is_some_and(ours) && detach::choose(true, sys_login(caller)) == Detach::Systemd
}

/// The login `caller` comes from; nothing is read unless it is an SSH login.
pub fn sys_login(caller: &Env) -> Login {
    let platform = Platform::detect(false, caller.get("WSL_DISTRO_NAME"));
    if !detach::from_ssh(platform, caller) {
        return Login::default();
    }
    // logind's file names escape a backslash (`DOMAIN\user`).
    let user = caller.get("USER").map(|user| user.replace('\\', "\\\\"));
    Login {
        ssh: true,
        linger: user.is_some_and(|user| Path::new("/var/lib/systemd/linger").join(user).exists()),
        in_unit: detach::in_manager(&cgroup("self")),
    }
}

/// Whether the core at the other end of `core` ends at the last logout unless `caller`'s login stays
/// ([`detach::needs_login`]).
pub fn sys_core_needs_login(caller: &Env, core: &Stream) -> bool {
    let login = sys_login(caller);
    login.ssh
        && rustix::net::sockopt::socket_peercred(core)
            .is_ok_and(|peer| detach::needs_login(login, &cgroup(&peer.pid.as_raw_nonzero().to_string())))
}

fn cgroup(pid: &str) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default()
}

/// Whether the logout of the SSH login `caller` comes from ends this process or one of `held`: one of them is in a login
/// session, and logind ends those. When it does not answer it may.
pub fn sys_logout_ends(caller: &Env, held: impl IntoIterator<Item = u32>) -> bool {
    let in_session = |pid: String| detach::in_session(&cgroup(&pid));
    if !sys_login(caller).ssh
        || !std::iter::once("self".to_owned())
            .chain(held.into_iter().map(|pid| pid.to_string()))
            .any(in_session)
    {
        return false;
    }
    match Command::new("busctl")
        .args(detach::LOGIND_ARGV)
        .stdin(Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => detach::kills_at_logout(
            caller.get("USER").unwrap_or_default(),
            &String::from_utf8_lossy(&out.stdout),
        ),
        other => {
            tracing::warn!(?other, "cannot ask logind whether a logout ends this user's programs");
            true
        }
    }
}

/// Runs `systemctl`/`systemd-run`, which reach the user manager through the caller's runtime dir.
fn systemd_tool(program: &str, args: &[String], caller: &Env) -> io::Result<Output> {
    let mut cmd = Command::new(program);
    if let Some(rt) = caller.get("XDG_RUNTIME_DIR") {
        cmd.env("XDG_RUNTIME_DIR", rt);
    }
    cmd.args(args).stdin(Stdio::null()).output()
}

/// Renames `from` (in the directory `from_dir`) to `to` (in `to_dir`) unless `to` exists: `renameat2(RENAME_NOREPLACE)`.
/// `Unsupported` where the kernel or the file system has no such call.
pub(super) fn rename_noreplace_at(
    from_dir: impl AsFd,
    from: impl Arg,
    to_dir: impl AsFd,
    to: impl Arg,
) -> io::Result<()> {
    renameat_with(from_dir, from, to_dir, to, RenameFlags::NOREPLACE).map_err(no_such_call)
}

/// Swaps the files `a` and `b` of `dir` in one step: `renameat2(RENAME_EXCHANGE)`. `Unsupported` as for
/// [`rename_noreplace_at`].
pub(super) fn exchange_at(dir: impl AsFd, a: impl Arg, b: impl Arg) -> io::Result<()> {
    renameat_with(&dir, a, &dir, b, RenameFlags::EXCHANGE).map_err(no_such_call)
}

fn no_such_call(errno: Errno) -> io::Error {
    match errno {
        Errno::INVAL | Errno::NOSYS => io::ErrorKind::Unsupported.into(),
        errno => errno.into(),
    }
}

/// Wakes its waiter whenever a name leaves a directory (removed or renamed away) or the directory itself goes: one
/// inotify watch, nothing done until then.
pub struct DirWatch(OwnedFd);

pub fn sys_watch_dir(dir: &Path) -> io::Result<DirWatch> {
    let fd = inotify::init(CreateFlags::CLOEXEC)?;
    let flags = WatchFlags::DELETE | WatchFlags::MOVED_FROM | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
    inotify::add_watch(&fd, dir, flags)?;
    Ok(DirWatch(fd))
}

impl DirWatch {
    /// Blocks until the next such change.
    pub fn wait(&self) -> io::Result<()> {
        // Room for one event with the longest name.
        let mut events = [0u8; 512];
        loop {
            match rustix::io::read(&self.0, &mut events[..]) {
                Ok(_) => return Ok(()),
                Err(Errno::INTR) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
}
