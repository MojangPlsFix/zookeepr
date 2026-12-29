//! The user and system environment as a new logon gets it, for [`super::refreshed_env`].
//!
//! Derived from herdr-core crates/herdr-core/src/platform/windows_env.rs, Apache-2.0; modified.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::OwnedHandle;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::System::Environment::{
    CreateEnvironmentBlock, DestroyEnvironmentBlock, ExpandEnvironmentStringsForUserW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::GetUserProfileDirectoryW;

use super::super::win_plan;
use super::{check, owned, raw, wide};

/// The user and system variables as a new logon gets them (`CreateEnvironmentBlock` reads the registry and joins
/// the system and user `PATH`), with a `PATH` that still holds `%VAR%` references expanded.
pub(super) fn user_env() -> io::Result<Vec<(OsString, OsString)>> {
    let mut token = null_mut();
    // SAFETY: `token` is writable; on success the handle is new and owned only here.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &raw mut token) })?;
    // SAFETY: as above.
    let token = unsafe { owned(token) };
    let mut block: *mut c_void = null_mut();
    // SAFETY: `block` is writable; on success it points at a double-NUL-terminated UTF-16 block freed below.
    check(unsafe { CreateEnvironmentBlock(&raw mut block, raw(&token), 0) })?;
    let mut env = Vec::new();
    let mut at = block.cast::<u16>().cast_const();
    // SAFETY: the block is a sequence of NUL-terminated entries ending with an empty one; every read stays inside.
    unsafe {
        while *at != 0 {
            let len = (0..).take_while(|&i| *at.add(i) != 0).count();
            let entry = std::slice::from_raw_parts(at, len);
            // `=C:`-style names start with `=`: split at the first `=` after the first unit.
            if let Some(eq) = entry.iter().skip(1).position(|&unit| unit == u16::from(b'=')) {
                let (name, value) = (&entry[..=eq], &entry[eq + 2..]);
                env.push((OsString::from_wide(name), OsString::from_wide(value)));
            }
            at = at.add(len + 1);
        }
        DestroyEnvironmentBlock(block);
    }
    for (name, value) in &mut env {
        if name.eq_ignore_ascii_case("PATH") && value.encode_wide().any(|unit| unit == u16::from(b'%')) {
            // userenv can leave references to late-added variables such as ProgramFiles in PATH.
            *value = expand(value, &token)?;
        }
    }
    Ok(env)
}

/// The profile folder of this process's user (`GetUserProfileDirectoryW`), whatever `USERPROFILE` says.
pub fn profile_dir() -> io::Result<OsString> {
    let mut token = null_mut();
    // SAFETY: `token` is writable; on success the handle is new and owned only here.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
    // SAFETY: as above.
    let token = unsafe { owned(token) };
    let mut len = 0u32;
    // SAFETY: a null buffer with a zero size only asks for the size, which `len` receives.
    let sized = unsafe { GetUserProfileDirectoryW(raw(&token), null_mut(), &raw mut len) };
    if sized != 0 || len == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut dir = vec![0u16; len as usize];
    // SAFETY: `dir` is writable for `len` units.
    check(unsafe { GetUserProfileDirectoryW(raw(&token), dir.as_mut_ptr(), &raw mut len) })?;
    let end = dir.iter().position(|&unit| unit == 0).unwrap_or(dir.len());
    Ok(OsString::from_wide(&dir[..end]))
}

fn expand(value: &OsStr, token: &OwnedHandle) -> io::Result<OsString> {
    let source = wide(value);
    let mut expanded = vec![0u16; 32 * 1024];
    // SAFETY: `source` is NUL-terminated and `expanded` writable for its length.
    check(unsafe {
        ExpandEnvironmentStringsForUserW(
            raw(token),
            source.as_ptr(),
            expanded.as_mut_ptr(),
            expanded.len() as u32,
        )
    })?;
    let len = expanded.iter().position(|&unit| unit == 0).unwrap_or(expanded.len());
    Ok(OsString::from_wide(&expanded[..len]))
}

/// `%SystemRoot%\System32`, from the system rather than the environment.
pub(super) fn system_dir() -> io::Result<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is writable for its whole length.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
}

pub(super) fn env_block(env: &[(OsString, OsString)]) -> io::Result<Vec<u16>> {
    let pairs: Vec<(Vec<u16>, Vec<u16>)> = env
        .iter()
        .map(|(name, value)| (name.encode_wide().collect(), value.encode_wide().collect()))
        .collect();
    win_plan::env_block(&pairs)
}
