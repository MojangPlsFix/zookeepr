//! Every Unix: `AF_UNIX` stream sockets from `std`, owner-only mode, the SIGTERM watcher and the double-fork spawn of
//! the daemon lifecycle. What only Linux has is in `linux.rs`.
#![allow(unsafe_code)]

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;

pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};

use super::PathKind;
use crate::ipc::launch::{DaemonCommand, SpawnError};

pub fn sys_euid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Which programs may use a user's saved logins depends on how he signed in on Windows only.
pub fn sys_from_network() -> bool {
    false
}

/// The elevation refusal is a Windows rule (a root daemon on Unix is the user's own choice): never elevated.
pub fn sys_is_elevated() -> io::Result<bool> {
    Ok(false)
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

/// Lets at most about `bytes` wait in the kernel for the peer to read them.
pub fn sys_send_buffer(stream: &Stream, bytes: usize) -> io::Result<()> {
    Ok(rustix::net::sockopt::set_socket_send_buffer_size(stream, bytes)?)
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

/// Starts the daemon without a service manager (AC-CORE-27): fork, fork again and let the middle process exit, then
/// `setsid` in the grandchild, so the daemon leads its own session (sid = pid), is not the launcher's child and
/// no SIGHUP of the caller's terminal or process group reaches it. Only `cmd.env` is its environment; fd 0 is
/// `/dev/null`, fds 1 and 2 append to the log. A signal its caller ignores is not ignored there. An `exec` failure of the grandchild is still reported: std's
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
    // `fork`, `_exit`, `setsid` and `signal` (`sys_default_signals`). It touches no memory shared with the parent and allocates nothing.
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
            crate::pty::sys_default_signals()
        });
    }
    let mut middle = command.spawn()?;
    // Reaps the middle process, which exits right after the second fork.
    middle.wait()?;
    Ok(())
}

/// The arguments that start the daemon.
pub const SERVE_ARGS: &[&str] = &["core", "serve"];

/// Only Windows needs a program for the middle process: [`sys_spawn_daemon`] forks it here.
pub fn sys_detach(_args: &[std::ffi::OsString]) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Lets this process wait for its children: a caller that ignores `SIGCHLD` hands that on, and the system then drops their exit
/// codes.
pub fn sys_keep_exit_codes() {
    // SAFETY: `signal` with `SIG_DFL` installs no handler and takes numbers alone. It cannot fail for `SIGCHLD`.
    unsafe {
        libc::signal(libc::SIGCHLD, libc::SIG_DFL);
    }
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

/// Renames `from` to `to` unless `to` exists (`AlreadyExists` then): in one step, else, where the system or the file
/// system cannot, a hard link and the unlink of `from`.
pub fn sys_rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::CWD;
    match super::rename_noreplace_at(CWD, from, CWD, to) {
        Err(err) if err.kind() == io::ErrorKind::Unsupported => {}
        done => return done,
    }
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

/// Hands this process over to `cmd` (`execvp`, the resume helper, D41): returns only when it could not run.
pub fn sys_hand_over(cmd: &mut std::process::Command) -> io::Result<i32> {
    use std::os::unix::process::CommandExt;
    Err(cmd.exec())
}

/// [`sys_hand_over`] for the terminals' `zookeepr` ([`crate::serving`]): `exec` leaves no second process.
pub fn sys_forward(cmd: &mut std::process::Command) -> io::Result<i32> {
    sys_hand_over(cmd)
}

/// The system's manager ends a Unix's services; no process has a say in the order.
pub fn sys_shutdown_order(_first: bool) -> io::Result<()> {
    Ok(())
}
