//! Unix: private files and dirs of this user (the resume launch files, D41), in-place rewrites of a user's config
//! file that keep its mode and group (the session hooks) and the PTY holder's watch of its run dir (inotify).

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Creates `path`, which must not exist, readable and writable by its owner only (0600).
pub fn sys_create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Makes `dir` (and its parents) and restricts `dir` to its owner (0700).
pub fn sys_private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// Gives `file` the mode and, where this user may, the group of `like`.
pub fn sys_take_access(file: &File, like: &fs::Metadata) -> io::Result<()> {
    // Changing to a group this user is not in fails; the file keeps the user's group then.
    let _ = std::os::unix::fs::fchown(file, None, Some(like.gid()));
    file.set_permissions(fs::Permissions::from_mode(like.mode() & 0o7777))
}

/// Replaces `to` with `from` (a rename).
pub fn sys_replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// Opens `path` for reading without following a symlink at its end and without blocking on a FIFO.
pub fn sys_open_nofollow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

/// Wakes its waiter whenever a name leaves a directory (removed or renamed away) or the directory itself goes: one
/// inotify watch, nothing done until then.
#[cfg(target_os = "linux")]
pub struct DirWatch(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
pub fn sys_watch_dir(dir: &Path) -> io::Result<DirWatch> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let fd = inotify::init(CreateFlags::CLOEXEC)?;
    let flags = WatchFlags::DELETE | WatchFlags::MOVED_FROM | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
    inotify::add_watch(&fd, dir, flags)?;
    Ok(DirWatch(fd))
}

#[cfg(target_os = "linux")]
impl DirWatch {
    /// Blocks until the next such change.
    pub fn wait(&self) -> io::Result<()> {
        // Room for one event with the longest name.
        let mut events = [0u8; 512];
        loop {
            match rustix::io::read(&self.0, &mut events[..]) {
                Ok(_) => return Ok(()),
                Err(rustix::io::Errno::INTR) => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
}

/// No directory watch outside Linux.
#[cfg(not(target_os = "linux"))]
pub struct DirWatch;

#[cfg(not(target_os = "linux"))]
pub fn sys_watch_dir(_dir: &Path) -> io::Result<DirWatch> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(not(target_os = "linux"))]
impl DirWatch {
    pub fn wait(&self) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// Whether the open `file` belongs to this user and no one else may use it: owned by the effective user, no group or
/// other bits and, for anything but a dir, one name.
pub fn sys_owner_only(file: &File) -> io::Result<bool> {
    let meta = file.metadata()?;
    Ok(meta.uid() == super::sys_euid() && meta.mode() & 0o077 == 0 && (meta.is_dir() || meta.nlink() == 1))
}
