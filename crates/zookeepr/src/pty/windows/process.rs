//! Process facts for OSC 7577 owner validation (`crate::resume::program`): a process's identity (pid and creation
//! time), parent and user SID, and the user this daemon resumes as (none when elevated).
//!
//! Derived from herdr-core crates/herdr-core/src/platform/windows_resume.rs, Apache-2.0; modified.

use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, FILETIME, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::foreground::{basic_info, open, read_process};
use super::{owned, raw};
use crate::pty::Foreground;
use crate::resume::program::{Identity, Proc};

/// The SID string of the user `process` runs as.
fn account(process: HANDLE) -> Option<String> {
    let mut token = null_mut();
    // SAFETY: `token` receives a new handle, owned below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return None;
    }
    // SAFETY: as above.
    let token = unsafe { owned(token) };
    let mut n = 0u32;
    // SAFETY: a size query: no buffer, `n` receives the size needed.
    unsafe { GetTokenInformation(raw(&token), TokenUser, null_mut(), 0, &raw mut n) };
    if n < size_of::<TOKEN_USER>() as u32 {
        return None;
    }
    let mut user = vec![0usize; (n as usize).div_ceil(size_of::<usize>())];
    // SAFETY: `user` is writable for `n` bytes and aligned for TOKEN_USER.
    if unsafe { GetTokenInformation(raw(&token), TokenUser, user.as_mut_ptr().cast(), n, &raw mut n) } == 0 {
        return None;
    }
    let mut sid = null_mut();
    // SAFETY: `user` holds a TOKEN_USER the call above filled; `sid` receives a LocalAlloc'd string.
    if unsafe { ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &raw mut sid) } == 0 {
        return None;
    }
    // SAFETY: `sid` is a NUL-terminated UTF-16 string until it is freed below.
    let len = (0..).take_while(|&i| unsafe { *sid.add(i) } != 0).count();
    // SAFETY: `len` units were just read.
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sid, len) });
    // SAFETY: allocated by ConvertSidToStringSidW, freed once.
    unsafe { LocalFree(sid.cast()) };
    Some(text)
}

/// The user this daemon accepts reports as: its own SID, `None` when it runs elevated (no report is accepted then).
pub fn sys_resume_user() -> Option<String> {
    // The daemon's one elevation rule; a token that cannot be read counts as elevated.
    if crate::ipc::daemon::elevation().unwrap_or(true) {
        return None;
    }
    // SAFETY: the pseudo handle of this process, never closed.
    account(unsafe { GetCurrentProcess() })
}

/// What the system says about `pid`.
pub fn sys_process(pid: u32) -> Proc {
    let handle = match open(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(handle) => handle,
        Err(err) if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => return Proc::Gone,
        Err(_) => return Proc::Unknown,
    };
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: four writable FILETIMEs.
    if unsafe { GetProcessTimes(raw(&handle), created, exited, kernel, user) } == 0 {
        return Proc::Unknown;
    }
    // A handle someone still holds keeps an exited process openable: it has an exit time.
    if exited.dwLowDateTime != 0 || exited.dwHighDateTime != 0 {
        return Proc::Gone;
    }
    let Ok(basic) = basic_info(&handle) else {
        return Proc::Unknown;
    };
    let Some(user) = account(raw(&handle)) else {
        return Proc::Unknown;
    };
    Proc::Alive {
        identity: Identity {
            pid,
            start: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
        },
        parent: u32::try_from(basic.InheritedFromUniqueProcessId).unwrap_or(0),
        user,
    }
}

/// What process `pid` runs, from its PEB.
pub fn sys_process_command(pid: u32) -> Option<Foreground> {
    read_process(pid).ok()
}

/// `pid`'s working directory, from its PEB.
pub fn sys_process_cwd(pid: u32) -> Option<String> {
    read_process(pid)
        .ok()
        .map(|front| front.cwd.to_string_lossy().into_owned())
        .filter(|cwd| !cwd.is_empty())
}

/// `pid` and its start time while it runs, for the duplicate guard: a holder that lives on gives a program it was told to
/// end `KILL_GRACE` before its job ends it.
pub fn sys_pid_start(pid: u32) -> Option<(u32, u64)> {
    match sys_process(pid) {
        Proc::Alive { identity, .. } => Some((identity.pid, identity.start)),
        Proc::Gone | Proc::Unknown => None,
    }
}
