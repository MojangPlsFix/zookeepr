//! Platform socket syscalls of the core server: the listener and stream types, the owner-only bind, the
//! socket-path probe and the peer uid (`SO_PEERCRED`). Thin `sys_*` wrappers only; decisions live in `server`.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// What exists at the socket path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    Missing,
    // Windows reports no socket until its server exists.
    #[cfg_attr(windows, allow(dead_code))]
    Socket,
    /// A regular file, directory or anything else that is not a socket.
    Other,
}
