//! Unix: `AF_UNIX` stream sockets from `std`, owner-only mode, `SO_PEERCRED` through `rustix`; the boot facts,
//! the SIGTERM watcher and the detached spawn of the daemon lifecycle.
#![allow(unsafe_code)]

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;

pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};

use super::PathKind;
use crate::core::boot::{BootFacts, parse_btime_ms, parse_linux_boot_id};
use crate::ipc::launch::{DaemonCommand, SpawnError};

pub fn sys_euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Binds and listens at `path`, then restricts the socket file to its owner (0600). The run dir is already an
/// owner-checked 0700 directory, so no other user can reach the socket in between.
pub fn sys_bind_owner_only(path: &Path) -> io::Result<Listener> {
    let listener = Listener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub fn sys_accept(listener: &Listener) -> io::Result<Stream> {
    listener.accept().map(|(stream, _)| stream)
}

pub fn sys_connect(path: &Path) -> io::Result<Stream> {
    Stream::connect(path)
}

pub fn sys_try_clone(stream: &Stream) -> io::Result<Stream> {
    stream.try_clone()
}

/// Shuts both directions down: a writer blocked on a full socket buffer and a reader blocked in `read` wake up.
pub fn sys_shutdown(stream: &Stream) -> io::Result<()> {
    stream.shutdown(Shutdown::Both)
}

/// `lstat` of the socket path: a symlink is `Other`, never followed.
pub fn sys_path_kind(path: &Path) -> io::Result<PathKind> {
    match std::fs::symlink_metadata(path) {
        Ok(md) if md.file_type().is_socket() => Ok(PathKind::Socket),
        Ok(_) => Ok(PathKind::Other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(PathKind::Missing),
        Err(err) => Err(err),
    }
}

/// The peer's effective uid at `connect` time (`SO_PEERCRED`).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn sys_peer_uid(stream: &Stream) -> io::Result<u32> {
    Ok(rustix::net::sockopt::socket_peercred(stream)?.uid.as_raw())
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn sys_peer_uid(_stream: &Stream) -> io::Result<u32> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "peer credentials are implemented on Linux only",
    ))
}

/// The current boot: the kernel boot id and `btime` (Linux). Unreadable facts are `None`.
pub fn sys_boot_facts() -> BootFacts {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    BootFacts {
        id: read("/proc/sys/kernel/random/boot_id").and_then(|text| parse_linux_boot_id(&text)),
        time_ms: read("/proc/stat").and_then(|stat| parse_btime_ms(&stat)),
    }
}

/// Calls `on_term` on a dedicated thread each time the process receives SIGTERM. The signal handler only writes
/// one byte to a non-blocking socket (async-signal-safe); handlers are reset by `exec`, so children never inherit
/// it.
pub fn sys_on_terminate(on_term: impl Fn() + Send + 'static) -> io::Result<()> {
    let (mut rx, tx) = Stream::pair()?;
    tx.set_nonblocking(true)?;
    // SAFETY: the action only calls `write(2)` on a socket it owns, which is async-signal-safe; it allocates
    // nothing, takes no lock and never panics (the result is ignored: a full buffer already holds a wakeup).
    unsafe {
        signal_hook_registry::register(rustix::process::Signal::TERM.as_raw(), move || {
            let _ = (&tx).write(&[1]);
        })
    }?;
    std::thread::Builder::new()
        .name("zk-sigterm".to_owned())
        .stack_size(64 << 10)
        .spawn(move || {
            let mut byte = [0u8; 1];
            while matches!(rx.read(&mut byte), Ok(1)) {
                on_term();
            }
        })
        .map(drop)
}

/// Starts the daemon without systemd (AC-CORE-27): fork, fork again and let the middle process exit, then
/// `setsid` in the grandchild, so the daemon leads its own session (sid = pid), is not the launcher's child and
/// no SIGHUP of the caller's terminal or process group reaches it. Only `cmd.env` is its environment; fd 0 is
/// `/dev/null`, fds 1 and 2 append to the log. An `exec` failure of the grandchild is still reported: std's
/// close-on-exec error pipe is inherited through the second fork.
pub fn sys_spawn_daemon(cmd: &DaemonCommand) -> Result<(), SpawnError> {
    use std::os::unix::process::CommandExt;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&cmd.log)?;
    let mut command = std::process::Command::new(&cmd.bin);
    command
        .args(&cmd.args)
        .current_dir(&cmd.cwd)
        .env_clear()
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    // SAFETY: the closure runs in the single-threaded forked child and calls only async-signal-safe functions:
    // `fork`, `_exit` and `setsid`. It touches no memory shared with the parent and allocates nothing.
    unsafe {
        command.pre_exec(|| {
            match libc::fork() {
                -1 => return Err(io::Error::last_os_error()),
                0 => {}
                _ => libc::_exit(0),
            }
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut middle = command.spawn()?;
    // Reaps the middle process, which exits right after the second fork.
    middle.wait()?;
    Ok(())
}

/// Unix has no job objects.
pub fn sys_job_limits() -> Option<u32> {
    None
}

/// Unix has no Job Objects: the daemon's children end with its process group, or its systemd unit.
pub struct OwnJob;

pub fn sys_own_job() -> io::Result<OwnJob> {
    Ok(OwnJob)
}

impl OwnJob {
    /// Nothing to wait for here.
    pub fn wait_children(&self, _deadline: std::time::Instant) -> u32 {
        0
    }
}

/// Job Objects are Windows-only: the `ZOOKEEPR_TEST_JOB` hook is refused here.
pub fn sys_join_job(_name: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Job Objects exist only on Windows",
    ))
}

/// Unix daemons unlink a stale socket themselves, as the `core.lock` holder.
pub fn sys_unlink_stale_socket(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Renames `from` to `to` unless `to` exists (`AlreadyExists` then): `renameat2(RENAME_NOREPLACE)`, else, where the
/// file system has no such flag, a hard link and the unlink of `from`.
pub fn sys_rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Err(Errno::INVAL | Errno::NOSYS) => {}
            done => return done.map_err(io::Error::from),
        }
    }
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

/// Swaps the files at `a` and `b` in one step (`renameat2(RENAME_EXCHANGE)`), so both paths name a file throughout.
/// `Unsupported` where the kernel or the file system has no such call; `NotFound` when either is missing.
#[cfg(target_os = "linux")]
pub fn sys_exchange(a: &Path, b: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE).map_err(|errno| match errno {
        Errno::INVAL | Errno::NOSYS => io::ErrorKind::Unsupported.into(),
        errno => errno.into(),
    })
}

#[cfg(not(target_os = "linux"))]
pub fn sys_exchange(_a: &Path, _b: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The executables of the processes this user can inspect (`/proc/<pid>/exe`), to keep version dirs in use.
#[cfg(target_os = "linux")]
pub fn sys_running_exes() -> Vec<std::path::PathBuf> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok())
        .collect()
}

#[cfg(not(target_os = "linux"))]
pub fn sys_running_exes() -> Vec<std::path::PathBuf> {
    Vec::new()
}
