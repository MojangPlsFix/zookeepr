//! Unix: the directory's descriptor and, for removing it, its parent's; every name is resolved relative to them
//! with `O_NOFOLLOW`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, Mode, OFlags, linkat, openat, renameat, unlinkat};
use rustix::io::Errno;

use super::{refused, regular};

/// See the module header: an open skill root.
#[derive(Debug)]
pub struct PinnedDir {
    path: PathBuf,
    parent: OwnedFd,
    name: OsString,
    dir: OwnedFd,
}

impl PinnedDir {
    /// The directory `path` (`Ok(None)`: it is missing). A link, or anything that is not a directory, is an error.
    pub fn open(path: &Path) -> io::Result<Option<PinnedDir>> {
        let (parent, name) = split(path)?;
        let parent = match rustix::fs::open(
            parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        match openat(&parent, name, flags, Mode::empty()) {
            Ok(dir) => Ok(Some(PinnedDir {
                path: path.to_owned(),
                parent,
                name: name.to_owned(),
                dir,
            })),
            Err(Errno::NOENT) => Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => Err(refused("the skill root")),
            Err(errno) => Err(errno.into()),
        }
    }

    /// The path of `name` in the directory as it was opened, for messages: files are reached through the handle.
    pub fn named(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The regular file `name` opened for reading (`Ok(None)`: missing). Never blocks on a FIFO, never follows a link.
    pub(super) fn open_file(&self, name: &str) -> io::Result<Option<File>> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        match openat(&self.dir, name, flags, Mode::empty()) {
            Ok(fd) => regular(File::from(fd)).map(Some),
            Err(Errno::NOENT) => Ok(None),
            Err(Errno::LOOP) => Err(refused("the skill file")),
            Err(errno) => Err(errno.into()),
        }
    }

    /// Creates `name` holding `bytes`, synced; fails when anything (a link too) has the name.
    pub fn create_new_synced(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut file = File::from(openat(&self.dir, name, flags, Mode::from_raw_mode(0o666))?);
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Renames `from` to `to`, replacing a file there.
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        renameat(&self.dir, from, &self.dir, to).map_err(io::Error::from)
    }

    /// Renames `from` to `to` unless `to` exists (`AlreadyExists` then): `renameat2(RENAME_NOREPLACE)`, else, where
    /// the file system has no such flag, a hard link and the unlink of `from`.
    pub fn rename_noreplace(&self, from: &str, to: &str) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{RenameFlags, renameat_with};
            match renameat_with(&self.dir, from, &self.dir, to, RenameFlags::NOREPLACE) {
                Err(Errno::INVAL | Errno::NOSYS) => {}
                done => return done.map_err(io::Error::from),
            }
        }
        linkat(&self.dir, from, &self.dir, to, AtFlags::empty())?;
        unlinkat(&self.dir, from, AtFlags::empty()).map_err(io::Error::from)
    }

    /// Whether a file that is replaced without an exchange may be moved aside first: the name is briefly absent.
    pub const MOVE_ASIDE: bool = true;

    /// Swaps the files `a` and `b` in one step (`renameat2(RENAME_EXCHANGE)`), so both names hold a file
    /// throughout. `Unsupported` where the kernel or the file system has no such call; `NotFound` when either is
    /// missing.
    #[cfg(target_os = "linux")]
    pub fn exchange(&self, a: &str, b: &str) -> io::Result<()> {
        use rustix::fs::{RenameFlags, renameat_with};
        renameat_with(&self.dir, a, &self.dir, b, RenameFlags::EXCHANGE).map_err(|errno| match errno {
            Errno::INVAL | Errno::NOSYS => io::ErrorKind::Unsupported.into(),
            errno => errno.into(),
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn exchange(&self, _a: &str, _b: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Deletes the file `name`.
    pub fn remove_file(&self, name: &str) -> io::Result<()> {
        unlinkat(&self.dir, name, AtFlags::empty()).map_err(io::Error::from)
    }

    /// Removes the directory if it is empty (an error otherwise). It is removed by name from its parent, which
    /// refuses a link.
    pub fn remove_dir(self) -> io::Result<()> {
        unlinkat(&self.parent, &self.name, AtFlags::REMOVEDIR).map_err(io::Error::from)
    }
}

/// The parent directory of `path` (`.` when relative to the working directory) and its last component.
fn split(path: &Path) -> io::Result<(&Path, &std::ffi::OsStr)> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the skill root has no name"))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    Ok((parent.unwrap_or(Path::new(".")), name))
}
