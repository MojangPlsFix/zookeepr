//! Every Unix: private files and dirs of this user (the resume launch files, D41) and in-place rewrites of a user's
//! config file that keep its mode and group (the session hooks).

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

/// Opens the file `path` leads to for reading, without blocking where it became a FIFO or a device meanwhile; the
/// caller looks at what it got.
pub fn sys_open_listed(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)
}

/// Whether the open `file` belongs to this user and no one else may use it: owned by the effective user, no group or
/// other bits and, for anything but a dir, one name.
pub fn sys_owner_only(file: &File) -> io::Result<bool> {
    let meta = file.metadata()?;
    Ok(meta.uid() == super::sys_euid() && meta.mode() & 0o077 == 0 && (meta.is_dir() || meta.nlink() == 1))
}
