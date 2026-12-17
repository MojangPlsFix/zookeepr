//! Windows: the directory is opened with `FILE_FLAG_OPEN_REPARSE_POINT` (a symlink or junction opens as itself and
//! is refused) and kept open without `FILE_SHARE_DELETE`, so nothing can rename, replace or remove it while the
//! handle lives: its path names the same directory throughout, and the files are reached through that path.
#![allow(unsafe_code)]

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FileDispositionInfo, SYNCHRONIZE, SetFileInformationByHandle,
};

use super::{refused, regular};

/// See the module header: an open skill root.
#[derive(Debug)]
pub struct PinnedDir {
    path: PathBuf,
    handle: File,
}

impl PinnedDir {
    /// The directory `path` (`Ok(None)`: it is missing). A link, or anything that is not a directory, is an error.
    pub fn open(path: &Path) -> io::Result<Option<PinnedDir>> {
        let opened = OpenOptions::new()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path);
        let handle = match opened {
            Ok(handle) => handle,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let attributes = handle.metadata()?.file_attributes();
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(refused("the skill root"));
        }
        Ok(Some(PinnedDir {
            path: path.to_owned(),
            handle,
        }))
    }

    /// The path of `name` in the directory.
    pub fn named(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The regular file `name` opened for reading (`Ok(None)`: missing). A link (reparse point) is refused.
    pub(super) fn open_file(&self, name: &str) -> io::Result<Option<File>> {
        let opened = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name));
        match opened {
            Ok(file) if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
                Err(refused("the skill file"))
            }
            Ok(file) => regular(file).map(Some),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Creates `name` holding `bytes`, synced; fails when anything (a link too) has the name.
    pub fn create_new_synced(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.path.join(name))?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    /// Renames `from` to `to`, replacing a file there: the name `to` always resolves to the old or the new file
    /// (a superseding `std::fs::rename`, retried while another process's handle blocks it).
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        let (from, to) = (self.path.join(from), self.path.join(to));
        zookeepr_proto::atomic::rename_retrying(|| fs::rename(&from, &to), std::thread::sleep)
    }

    /// Renames `from` to `to` unless `to` exists (`AlreadyExists` then).
    pub fn rename_noreplace(&self, from: &str, to: &str) -> io::Result<()> {
        crate::ipc::platform::sys_rename_noreplace(&self.path.join(from), &self.path.join(to))
    }

    /// A file that is replaced without an exchange must not be moved aside first: there is a window with no file.
    pub const MOVE_ASIDE: bool = false;

    /// No atomic exchange on Windows.
    pub fn exchange(&self, _a: &str, _b: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Deletes the file `name`.
    pub fn remove_file(&self, name: &str) -> io::Result<()> {
        fs::remove_file(self.path.join(name))
    }

    /// Removes the directory if it is empty (an error otherwise): its own handle marks it for deletion, which the
    /// close of the handle carries out, so a directory swapped in under the name is never touched.
    pub fn remove_dir(self) -> io::Result<()> {
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: the handle is open for the lifetime of `self`, and `info` is a `FILE_DISPOSITION_INFO` of the
        // size passed.
        let done = unsafe {
            SetFileInformationByHandle(
                self.handle.as_raw_handle() as HANDLE,
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
