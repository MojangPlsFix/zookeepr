//! Windows: the login this process runs in, and when Windows ends it at a shutdown or a logout.
#![allow(unsafe_code)]

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken, SetProcessShutdownParameters};

use super::sys_boot_facts;

/// The boot and the logon session of this process; empty when Windows does not say. A shutdown with fast startup may
/// keep the boot, never the logon.
pub fn sys_session() -> String {
    match (sys_boot_facts().id, logon_session()) {
        (Some(boot), Ok(logon)) => format!("{boot} {logon:x}"),
        _ => String::new(),
    }
}

/// The logon session of this process: a number that no two logons since the boot share.
fn logon_session() -> io::Result<u64> {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo handle of this process is always valid, and `token` receives a handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above succeeded, so this is a new handle owned only here.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    // SAFETY: an all-zero TOKEN_STATISTICS is valid.
    let mut stats: TOKEN_STATISTICS = unsafe { zeroed() };
    let (size, mut written) = (size_of::<TOKEN_STATISTICS>() as u32, 0);
    // SAFETY: `stats` is a live TOKEN_STATISTICS of the given size, and `written` a live u32.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenStatistics,
            (&raw mut stats).cast(),
            size,
            &raw mut written,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let id = stats.AuthenticationId;
    Ok(u64::from(id.HighPart.cast_unsigned()) << 32 | u64::from(id.LowPart))
}

/// The level Windows gives a process that does not ask for another. At a shutdown or a logout it ends the processes
/// of the highest level first.
const USUAL_LEVEL: u32 = 0x280;
/// Windows shows no dialog about a process that takes its time (`SHUTDOWN_NORETRY`; not in `windows-sys`).
const NO_RETRY: u32 = 1;

/// Has Windows end this process before the ones of the usual level (`first`: the core, which then sees none of its
/// terminals end), or with them (its PTY holder, whatever it inherited).
pub fn sys_shutdown_order(first: bool) -> io::Result<()> {
    let level = USUAL_LEVEL + u32::from(first);
    // SAFETY: takes two numbers and changes only this process.
    if unsafe { SetProcessShutdownParameters(level, NO_RETRY) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Threading::GetProcessShutdownParameters;

    use super::*;

    #[test]
    fn a_login_has_one_name() {
        let session = sys_session();
        assert!(session.starts_with("win-boot-") && session.contains(' '), "{session}");
        assert_eq!(sys_session(), session);
    }

    #[test]
    fn the_core_ends_before_its_holder() {
        // AC-RESUME-42.
        let level = |first| {
            sys_shutdown_order(first).unwrap();
            let (mut level, mut flags) = (0, 0);
            // SAFETY: both are live numbers the call fills.
            assert_ne!(
                unsafe { GetProcessShutdownParameters(&raw mut level, &raw mut flags) },
                0
            );
            level
        };
        let core = level(true);
        assert!(core > level(false));
    }
}
