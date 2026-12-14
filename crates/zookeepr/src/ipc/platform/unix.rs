//! Unix: `AF_UNIX` stream sockets from `std`, owner-only mode, `SO_PEERCRED` through `rustix`.

use std::io;
use std::net::Shutdown;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::Path;

pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};

use super::PathKind;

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
