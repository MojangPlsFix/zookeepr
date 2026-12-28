//! Windows: the start of a core or a PTY holder for a caller. An administrator's login over SSH always has all his rights,
//! without a question; what it starts gives them up (DECISIONS "Windows PCs as servers: like Herdr, but never with
//! administrator rights").
#![allow(unsafe_code)]

use std::io;
use std::ptr::null;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::{
    ACL, CheckTokenMembership, CreateRestrictedToken, GetLengthSid, GetSecurityDescriptorDacl,
    GetSecurityDescriptorOwner, LUA_TOKEN, PSID, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL,
    TOKEN_OWNER, TOKEN_QUERY, TokenDefaultDacl, TokenIntegrityLevel, TokenOwner,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use zookeepr_proto::layout::{Env, Platform};

use super::windows::{Owned, acl, spawn_detached, sys_is_elevated, wide};
use crate::ipc::launch::detach::from_ssh;
use crate::ipc::launch::{DaemonCommand, SpawnError};

/// Starts `cmd` detached from this process ([`super::sys_spawn_daemon`]); Windows has no user services to give it to. For
/// a `caller` that comes over SSH with administrator rights it runs without them, whatever `ZOOKEEPR_ALLOW_ELEVATED`
/// says, or not at all.
pub fn sys_start_detached(_unit: &str, caller: &Env, cmd: &DaemonCommand) -> Result<(), SpawnError> {
    // One that cannot tell gives up what it may have.
    if !from_ssh(Platform::Windows, caller) || !sys_is_elevated().unwrap_or(true) {
        return spawn_detached(cmd, None);
    }
    let token = plain_token()
        .map_err(|err| io::Error::new(err.kind(), format!("cannot give up the administrator rights: {err}")))?;
    spawn_detached(cmd, Some(&token))
}

/// Whether a login over the network started this process: its token is in the group NETWORK, also a filtered one. One that
/// cannot be asked counts as the desktop's.
pub fn sys_from_network() -> bool {
    /// `NT AUTHORITY\\NETWORK`.
    const NETWORK: &str = "S-1-5-2";
    let mut network: PSID = std::ptr::null_mut();
    // SAFETY: the text is NUL-terminated; `network` gets a LocalAlloc'ed SID that `Local` frees.
    if unsafe { ConvertStringSidToSidW(wide(std::ffi::OsStr::new(NETWORK)).as_ptr(), &raw mut network) } == 0 {
        return false;
    }
    let _free = acl::Local(network);
    let mut member = 0;
    // SAFETY: no token stands for this thread's own; a valid SID and a writable BOOL.
    let asked = unsafe { CheckTokenMembership(std::ptr::null_mut(), network, &raw mut member) };
    asked != 0 && member != 0
}

/// [`sys_start_detached`] starts no services.
pub fn sys_service_busy(_unit_prefix: &str, _caller: &Env) -> io::Result<bool> {
    Ok(false)
}

/// `SE_GROUP_INTEGRITY` (winnt.h).
const SE_GROUP_INTEGRITY: u32 = 0x20;
/// The integrity level of a program that is not elevated.
const MEDIUM: &str = "S-1-16-8192";

/// This process's token without administrator rights, as UAC makes one for the desktop: the Administrators group only
/// denies, the privileges are gone, and the integrity level is medium. What it creates belongs to the user and is open to
/// him: an administrator's token gives it to the group that this one may not use, and then its own children are denied to it.
fn plain_token() -> io::Result<Owned> {
    let access = TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT;
    let mut own: HANDLE = std::ptr::null_mut();
    // SAFETY: `own` is writable; the pseudo handle needs no close, the token is closed by `Owned`.
    if unsafe { OpenProcessToken(GetCurrentProcess(), access, &raw mut own) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let own = Owned(own);
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: a valid token with TOKEN_DUPLICATE, no lists (counts of 0 with null pointers), a writable result.
    let made = unsafe { CreateRestrictedToken(own.0, LUA_TOKEN, 0, null(), 0, null(), 0, null(), &raw mut token) };
    if made == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Owned(token);

    let mut medium: PSID = std::ptr::null_mut();
    let text = wide(std::ffi::OsStr::new(MEDIUM));
    // SAFETY: `text` is NUL-terminated; `medium` gets a LocalAlloc'ed SID that `Local` frees.
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut medium) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _free = acl::Local(medium);
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: medium,
            Attributes: SE_GROUP_INTEGRITY,
        },
    };
    // SAFETY: a valid SID.
    let label_len = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + unsafe { GetLengthSid(medium) };
    set(&token, TokenIntegrityLevel, &label, label_len)?;

    let user = acl::current_user_sid()?;
    let descriptor = acl::descriptor(&format!("O:{user}D:(A;;GA;;;{user})(A;;GA;;;SY)"))?;
    let (mut present, mut defaulted) = (0, 0);
    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    // SAFETY: a valid descriptor; both pointers point into it, and it lives until the end of this function.
    let read = unsafe {
        GetSecurityDescriptorOwner(descriptor.0, &raw mut owner, &raw mut defaulted) != 0
            && GetSecurityDescriptorDacl(descriptor.0, &raw mut present, &raw mut dacl, &raw mut defaulted) != 0
    };
    if !read {
        return Err(io::Error::last_os_error());
    }
    let owner = TOKEN_OWNER { Owner: owner };
    set(&token, TokenOwner, &owner, size_of::<TOKEN_OWNER>() as u32)?;
    let dacl = TOKEN_DEFAULT_DACL { DefaultDacl: dacl };
    set(&token, TokenDefaultDacl, &dacl, size_of::<TOKEN_DEFAULT_DACL>() as u32)?;
    Ok(token)
}

/// Sets the `class` of `token` to `value`, whose length is `len` with what it points to, as each class counts it.
fn set<T>(token: &Owned, class: TOKEN_INFORMATION_CLASS, value: &T, len: u32) -> io::Result<()> {
    // SAFETY: a valid token with TOKEN_ADJUST_DEFAULT; `value` is the struct of `class`, and what it points to is valid.
    if unsafe { SetTokenInformation(token.0, class, std::ptr::from_ref(value).cast(), len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
