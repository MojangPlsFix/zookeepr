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
use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW,
    FindNextChangeNotification, GetFileInformationByHandle, REPLACEFILE_IGNORE_ACL_ERRORS,
    REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
};
use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};

use super::windows::acl;

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Wakes its waiter whenever a name in a directory is created, removed or renamed, or the directory itself goes: a
/// change notification handle, nothing done until then.
pub struct DirWatch(HANDLE);

// SAFETY: the handle is a process-wide kernel object that any thread may wait on; it is closed once, by `Drop`.
unsafe impl Send for DirWatch {}
// SAFETY: as above.
unsafe impl Sync for DirWatch {}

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
    /// Nothing: Windows has handles enough, and the wait ends with the next change.
    pub fn stop(&self) {}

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

/// Creates the directory `dir` with a protected DACL for this user alone, which its files inherit, from its first
/// moment: no other process sees it with its parent's ACL. `AlreadyExists` when something is there.
pub fn sys_create_private_dir(dir: &Path) -> io::Result<()> {
    let sddl = super::owner_only_descriptor(&acl::current_user_sid()?, true, super::sys_is_elevated()?);
    let descriptor = acl::descriptor(&sddl)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // SAFETY: the name is NUL-terminated; `attributes` and the descriptor it points to outlive the call.
    if unsafe { CreateDirectoryW(wide(dir).as_ptr(), &raw const attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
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

/// Opens the file `path` leads to for reading; the caller looks at what it got (a FIFO or a device is no file of a
/// folder here).
pub fn sys_open_listed(path: &Path) -> io::Result<File> {
    File::open(path)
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
    descriptor_sddl(&acl::Local(descriptor), info)
}

/// The `info` parts of `descriptor` as SDDL.
fn descriptor_sddl(descriptor: &acl::Local, info: u32) -> io::Result<String> {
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
    // SAFETY: the call wrote `len` units. They may run past the string's NUL (seen on GitHub's runners), so the
    // string ends at the first NUL.
    let units = unsafe { std::slice::from_raw_parts(text, len as usize) };
    let units = &units[..units.iter().position(|&u| u == 0).unwrap_or(units.len())];
    Ok(OsString::from_wide(units).to_string_lossy().into_owned())
}

/// `sid` (`S-1-…`) as SDDL writes it: an alias for a well-known SID (`SY`, `BA`, `LA` for this machine's built-in
/// Administrator, the user of GitHub's Windows runners), else unchanged.
fn sddl_sid(sid: &str) -> io::Result<String> {
    let owner = acl::descriptor(&format!("O:{sid}"))?;
    let sddl = descriptor_sddl(&owner, OWNER_SECURITY_INFORMATION)?;
    sddl.strip_prefix("O:")
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(format!("unexpected owner SDDL {sddl}")))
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
    Ok(super::owner_only_sddl(
        &sys_file_sddl(file)?,
        &sddl_sid(&acl::current_user_sid()?)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sids_compare_as_sddl_writes_them() {
        assert_eq!(sddl_sid("S-1-5-18").unwrap(), "SY");
        assert_eq!(sddl_sid("S-1-5-32-544").unwrap(), "BA");
        assert_eq!(sddl_sid("S-1-5-21-1-2-3-1001").unwrap(), "S-1-5-21-1-2-3-1001");
        let tmp = std::env::temp_dir().join(format!("zk-sddl-sid-{}", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let file = sys_create_private(&tmp).unwrap();
        drop(file);
        let file = sys_open_nofollow(&tmp).unwrap();
        let user = sddl_sid(&acl::current_user_sid().unwrap()).unwrap();
        let sddl = sys_file_sddl(&file).unwrap();
        let private = sys_owner_only(&file).unwrap();
        drop(file);
        let _ = fs::remove_file(&tmp);
        assert!(sddl.starts_with(&format!("O:{user}D:")), "{sddl} owned by {user}");
        assert!(!sddl.contains('\0'));
        assert!(private, "{sddl}");
    }

    /// A private dir's files (the resume launch files) pass the owner check, elevated or not: an elevated token
    /// would give them to Administrators without the owner [`acl::set_owner_only`] sets for it.
    #[test]
    fn a_private_dirs_new_file_is_this_users_alone() {
        let dir = std::env::temp_dir().join(format!("zk-private-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        sys_private_dir(&dir).unwrap();
        let path = dir.join("launch");
        drop(sys_create_private(&path).unwrap());
        let file = sys_open_nofollow(&path).unwrap();
        let (private, sddl) = (sys_owner_only(&file).unwrap(), sys_file_sddl(&file).unwrap());
        drop(file);
        let dir_private = sys_owner_only(&sys_open_nofollow(&dir).unwrap()).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(private, "{sddl}");
        assert!(dir_private);
    }
}
