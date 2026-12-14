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

/// Starts `cmd` detached from the caller's process group, so the caller's terminal job control and exit do not
/// reach it.
pub fn sys_spawn_detached(cmd: &mut std::process::Command) -> io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0).spawn()
}
