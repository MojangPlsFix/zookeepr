//! A verified directory handle held for a whole operation: the skill root, opened without following a symlink (a
//! reparse point on Windows) and then the only way its files are reached, so replacing the directory by a link
//! after the check changes nothing. Unix names every file relative to the directory's descriptor (`openat`
//! style); Windows keeps the handle open without `FILE_SHARE_DELETE`, which keeps the directory from being renamed
//! or removed, so its path keeps naming the same directory. Thin syscalls only; decisions live in `skill`.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::PinnedDir;
#[cfg(windows)]
pub use windows::PinnedDir;

impl PinnedDir {
    /// The directory `path`, created when missing (its parents too, which may be links), then opened like
    /// [`PinnedDir::open`]: the directory itself is never a link.
    pub fn create(path: &Path) -> io::Result<PinnedDir> {
        fs::create_dir_all(path)?;
        PinnedDir::open(path)?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    /// The bytes of the regular file `name` in the directory (`Ok(None)`: no such file), at most `limit` of them. A
    /// link or anything but a regular file, and a file over `limit`, are errors.
    pub fn read(&self, name: &str, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let Some(file) = self.open_file(name)? else {
            return Ok(None);
        };
        read_limited(file, limit).map(Some)
    }
}

/// The bytes of `file`, at most `limit` of them; more is an error.
fn read_limited(file: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other("too long for a zookeepr stub"));
    }
    Ok(bytes)
}

/// The error of a path that is a link, or not a regular file or directory where one is required.
fn refused(what: &str) -> io::Error {
    io::Error::other(format!("{what} is a link or the wrong kind of file"))
}

/// `file` once it is proven a regular file.
fn regular(file: File) -> io::Result<File> {
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(refused("the skill file"))
    }
}
