//! Windows: private files and dirs of this user (the resume launch files, D41: a protected DACL with one Allow ACE
//! for the user, inherited by a dir's files), in-place rewrites of a user's config file that keep its ACL and
//! attributes (`ReplaceFileW`, the session hooks) and the PTY holder's watch of its run dir (a change notification).
#![allow(unsafe_code)]

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, GetFileInformationByHandle,
    REPLACEFILE_IGNORE_ACL_ERRORS, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
};
use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

use super::windows::acl;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Wakes its waiter whenever a name in a directory is created, removed or renamed, or the directory itself goes: a
/// change notification handle, nothing done until then.
pub struct DirWatch(HANDLE);

pub fn sys_watch_dir(dir: &Path) -> io::Result<DirWatch> {
    // SAFETY: the name is NUL-terminated; the handle is closed once, by `Drop`.
    let handle = unsafe {
        FindFirstChangeNotificationW(
            wide(dir).as_ptr(),
            0,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(DirWatch(handle))
}

impl DirWatch {
    /// Blocks until the next such change.
    pub fn wait(&self) -> io::Result<()> {
        // SAFETY: `self.0` is a valid change notification handle until `Drop`.
        if unsafe { WaitForSingleObject(self.0, INFINITE) } != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: as above; re-arms the notification for the next wait.
        if unsafe { FindNextChangeNotification(self.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid change notification handle, closed only here.
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// Creates `path`, which must not exist, with a protected DACL for this user alone.
pub fn sys_create_private(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    acl::set_owner_only(path, &acl::current_user_sid()?, false)?;
    Ok(file)
}

/// Makes `dir` (and its parents) and gives `dir` a protected DACL for this user alone, which its files inherit.
pub fn sys_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    acl::set_owner_only(dir, &acl::current_user_sid()?, true)
}

/// Nothing: [`sys_replace`] gives the replacement the replaced file's ACL and attributes.
pub fn sys_take_access(_file: &File, _like: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

/// Replaces `to` with `from`: `ReplaceFileW` when `to` exists, so the file keeps its ACL and attributes, else a
/// rename.
pub fn sys_replace(from: &Path, to: &Path) -> io::Result<()> {
    if !to.exists() {
        return fs::rename(from, to);
    }
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both names are NUL-terminated UTF-16 strings that outlive the call; no backup, no reserved pointers.
    let done = unsafe {
        ReplaceFileW(
            to.as_ptr(),
            from.as_ptr(),
            null(),
            REPLACEFILE_IGNORE_MERGE_ERRORS | REPLACEFILE_IGNORE_ACL_ERRORS,
            null(),
            null(),
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Opens `path` (a file or a dir) for reading without following a reparse point at its end.
pub fn sys_open_nofollow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// The owner and DACL of the open `file` as SDDL.
pub fn sys_file_sddl(file: &File) -> io::Result<String> {
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut descriptor = null_mut();
    // SAFETY: a valid handle; the descriptor is LocalAlloc'ed and freed by `Local`; the other outputs are optional.
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            info,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &raw mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let descriptor = acl::Local(descriptor);
    let (mut text, mut len) = (null_mut(), 0u32);
    // SAFETY: a valid descriptor; `text` gets a LocalAlloc'ed string of `len` units with its NUL.
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.0,
            SDDL_REVISION_1,
            info,
            &raw mut text,
            &raw mut len,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let _free = acl::Local(text.cast());
    // SAFETY: the call wrote `len` units, the last one the NUL.
    let units = unsafe { std::slice::from_raw_parts(text, (len as usize).saturating_sub(1)) };
    Ok(OsString::from_wide(units).to_string_lossy().into_owned())
}

/// Whether the open `file` belongs to this user and no one else may use it: no reparse point, one name for a file,
/// owned by this user, and a DACL that allows no one else ([`super::owner_only_sddl`]).
pub fn sys_owner_only(file: &File) -> io::Result<bool> {
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid; the call fills it.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid handle and a writable struct.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let dir = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || (!dir && info.nNumberOfLinks != 1) {
        return Ok(false);
    }
    Ok(super::owner_only_sddl(&sys_file_sddl(file)?, &acl::current_user_sid()?))
}
