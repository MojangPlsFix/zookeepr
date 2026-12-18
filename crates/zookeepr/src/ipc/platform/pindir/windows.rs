//! Windows: the directory is opened with `FILE_FLAG_OPEN_REPARSE_POINT` (a symlink or junction opens as itself and
//! is refused) and kept open without `FILE_SHARE_DELETE`, so nothing can rename, replace or remove it while the
//! handle lives: its path names the same directory throughout, and the files are reached through that path.
//!
//! With no atomic exchange, a file is replaced while [`Held`]: open without `FILE_SHARE_WRITE` from the read that
//! verifies it until the rename over it, so nobody writes to it meanwhile, and the rename only goes ahead while the
//! name still resolves to that same file.
#![allow(unsafe_code)]

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileDispositionInfo, GetFileInformationByHandle, SYNCHRONIZE, SetFileInformationByHandle,
};
use zookeepr_proto::atomic::rename_retrying;

use super::{read_limited, refused, regular};

/// A regular file of a [`PinnedDir`] held open for reading without `FILE_SHARE_WRITE`: while it is held nobody can
/// open it for writing, and opening it waits for a writer that has it open to let go. Renaming over it or deleting
/// it stays possible ([`PinnedDir::replace_held`] notices).
#[derive(Debug)]
pub struct Held(File);

impl Held {
    /// The held file's bytes, at most `limit` of them; more is an error.
    pub fn read(&self, limit: u64) -> io::Result<Vec<u8>> {
        read_limited(&self.0, limit)
    }
}

/// The identity of an open file: its volume and file index.
fn identity(file: &File) -> io::Result<(u32, u32, u32)> {
    // SAFETY: an all-zero `BY_HANDLE_FILE_INFORMATION` is valid plain data.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open for the call, and `info` is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &raw mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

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
        self.open_shared(name, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
    }

    /// [`PinnedDir::open_file`] with the share mode `share`.
    fn open_shared(&self, name: &str, share: u32) -> io::Result<Option<File>> {
        let opened = OpenOptions::new()
            .read(true)
            .share_mode(share)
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

    /// Creates `name` holding `bytes`, synced; fails when anything (a link too) has the name. A file it created is
    /// removed again when the write fails.
    pub fn create_new_synced(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let path = self.path.join(name);
        let mut file = OpenOptions::new().write(true).create_new(true).open(&path)?;
        file.write_all(bytes).and_then(|()| file.sync_all()).inspect_err(|_| {
            drop(file);
            let _ = fs::remove_file(&path);
        })
    }

    /// Renames `from` to `to` unless `to` exists (`AlreadyExists` then), retried while another process's handle
    /// without `FILE_SHARE_DELETE` blocks it: an editor that holds the file open for writing finishes its write
    /// before the file moves.
    pub fn rename_noreplace(&self, from: &str, to: &str) -> io::Result<()> {
        let (from, to) = (self.path.join(from), self.path.join(to));
        zookeepr_proto::atomic::rename_retrying(
            || crate::ipc::platform::sys_rename_noreplace(&from, &to),
            std::thread::sleep,
        )
    }

    /// No atomic exchange on Windows.
    pub fn exchange(&self, _a: &str, _b: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// The regular file `name` held (`Ok(None)`: missing), retried briefly while another process has it open for
    /// writing (or without `FILE_SHARE_DELETE`). A link (reparse point) is refused.
    pub fn hold(&self, name: &str) -> io::Result<Option<Held>> {
        let mut held = None;
        // The same sharing errors as a blocked rename, and the same brief retry.
        rename_retrying(
            || {
                held = self.open_shared(name, FILE_SHARE_READ | FILE_SHARE_DELETE)?;
                Ok(())
            },
            std::thread::sleep,
        )?;
        Ok(held.map(Held))
    }

    /// Renames `tmp` over `name` (a superseding rename, so `name` always resolves to a file) if `name` is still the
    /// `held` file; `Ok(false)` leaves `tmp` and `name` as they are when it no longer is (renamed over or deleted
    /// since it was opened). Retried briefly while another process's handle blocks the rename, checking again each
    /// time.
    pub fn replace_held(&self, held: &Held, tmp: &str, name: &str) -> io::Result<bool> {
        let (from, to) = (self.path.join(tmp), self.path.join(name));
        let id = identity(&held.0)?;
        let mut still = true;
        rename_retrying(
            || {
                still = self.names(name, id)?;
                if still { fs::rename(&from, &to) } else { Ok(()) }
            },
            std::thread::sleep,
        )?;
        Ok(still)
    }

    /// Whether `name` resolves to the file of identity `id` (itself, not through a link).
    fn names(&self, name: &str, id: (u32, u32, u32)) -> io::Result<bool> {
        let opened = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name));
        match opened {
            Ok(file) => Ok(identity(&file)? == id),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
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
