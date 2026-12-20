#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
    SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{Owned, wide};

/// Frees a `LocalAlloc`ed pointer on drop.
pub(in super::super) struct Local(pub(in super::super) *mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the pointer came from a Win32 call that allocates with LocalAlloc, freed once.
        unsafe { LocalFree(self.0) };
    }
}

/// `S-1-5-21-…` of this process's token user.
pub(in super::super) fn current_user_sid() -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `token` is writable; the handle is closed by `Owned`.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Owned(token);
    let mut len = 0u32;
    // SAFETY: a size query.
    unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &raw mut len) };
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` holds `len` bytes, 8-aligned.
    if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &raw mut len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call filled a TOKEN_USER at the start of `buf`, which stays alive below.
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let mut text: *mut u16 = null_mut();
    // SAFETY: the SID points into `buf`; `text` gets a LocalAlloc'ed NUL-terminated string.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _free = Local(text.cast());
    // SAFETY: `text` is NUL-terminated.
    let len = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
    // SAFETY: `len` units are readable.
    let units = unsafe { std::slice::from_raw_parts(text, len) };
    Ok(OsString::from_wide(units).to_string_lossy().into_owned())
}

/// The security descriptor SDDL `sddl` describes.
pub(in super::super) fn descriptor(sddl: &str) -> io::Result<Local> {
    let sddl = wide(OsStr::new(sddl));
    let mut descriptor = null_mut();
    // SAFETY: `sddl` is NUL-terminated; the descriptor is LocalAlloc'ed and freed by `Local`.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(Local(descriptor))
}

/// Makes `sid` the owner of `path` and replaces its DACL with a protected one holding one Allow ACE: full
/// control for `sid` (inherited by files and subdirectories when `dir`). The owner is set because an elevated
/// token gives what it creates to its default owner, Administrators, not to its user; the owner check
/// ([`super::super::owner_only_sddl`]) wants the user, so an elevated and a plain process of one user accept
/// each other's files.
pub(in super::super) fn set_owner_only(path: &Path, sid: &str, dir: bool) -> io::Result<()> {
    let inherit = if dir { "OICI" } else { "" };
    let descriptor = descriptor(&format!("O:{sid}D:P(A;{inherit};FA;;;{sid})"))?;
    let (mut present, mut defaulted) = (0, 0);
    let mut dacl: *mut ACL = null_mut();
    // SAFETY: a valid descriptor; the DACL pointer points into it.
    if unsafe { GetSecurityDescriptorDacl(descriptor.0, &raw mut present, &raw mut dacl, &raw mut defaulted) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut owner: PSID = null_mut();
    // SAFETY: a valid descriptor; the owner pointer points into it.
    if unsafe { GetSecurityDescriptorOwner(descriptor.0, &raw mut owner, &raw mut defaulted) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut name = wide(path.as_os_str());
    // SAFETY: `name` is NUL-terminated; `owner` and `dacl` are valid while `descriptor` lives. A token may always
    // make its own user the owner.
    let result = unsafe {
        SetNamedSecurityInfoW(
            name.as_mut_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            owner,
            null_mut(),
            dacl,
            null(),
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    Ok(())
}
