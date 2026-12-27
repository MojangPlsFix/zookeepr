//! Windows IO behind WSL discovery (M1.W1): `Lxss` registry enumeration and watch, WSL service probe and the
//! `wsl.exe` list calls. No decisions live here; see the pure code in `wsl.rs`.
//!
//! Registry and service-manager access uses `windows-sys` only. Nothing here boots a distro: the registry and
//! service reads spawn nothing, and the two `wsl.exe` calls only list.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET,
    REG_NOTIFY_CHANGE_NAME, REG_SZ, RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

use super::{Lxss, LxssKey, WslHost, registered};
use crate::vm::distro_list::Registered;

const LXSS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
/// Watched instead while there is no `Lxss` key (WSL was never used by this account).
const LXSS_PARENT: &str = r"Software\Microsoft\Windows\CurrentVersion";
/// An install or unregister writes several values: they are read once, this long after the first.
const SETTLE: Duration = Duration::from_millis(500);
/// Current (`WslService`) and legacy inbox (`LxssManager`) WSL service names.
const WSL_SERVICES: [&str; 2] = ["WslService", "LxssManager"];
/// Registry key names are at most 255 characters.
const MAX_KEY_NAME: usize = 256;
/// Upper bound for a string value we are willing to read.
const MAX_VALUE_BYTES: u32 = 64 * 1024;
const WSL_TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

/// The real Windows host.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemHost;

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// An open registry key, closed on drop.
struct RegKey(HKEY);

impl RegKey {
    fn open(parent: HKEY, subkey: &str) -> Result<Self, u32> {
        let name = wide(subkey);
        let mut handle: HKEY = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated and outlives the call; `handle` is a valid out pointer.
        let rc = unsafe { RegOpenKeyExW(parent, name.as_ptr(), 0, KEY_READ, &mut handle) };
        if rc == ERROR_SUCCESS { Ok(Self(handle)) } else { Err(rc) }
    }

    /// Raw value bytes and type, or `None` when missing, too large or unreadable.
    fn value(&self, name: &str) -> Option<(u32, Vec<u8>)> {
        let name = wide(name);
        let mut ty = 0u32;
        let mut size = 0u32;
        // SAFETY: querying size only: a null data pointer is allowed and `ty`/`size` are valid out pointers.
        let rc = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if rc != ERROR_SUCCESS || size > MAX_VALUE_BYTES {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        // SAFETY: `data` holds `size` writable bytes and `size` is passed as its capacity.
        let rc = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                data.as_mut_ptr(),
                &mut size,
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        data.truncate(size as usize);
        Some((ty, data))
    }

    fn string(&self, name: &str) -> Option<String> {
        let (ty, data) = self.value(name)?;
        if ty != REG_SZ {
            return None;
        }
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .take_while(|&u| u != 0)
            .collect();
        Some(OsString::from_wide(&units).to_string_lossy().into_owned())
    }

    fn dword(&self, name: &str) -> Option<u32> {
        let (ty, data) = self.value(name)?;
        if ty != REG_DWORD {
            return None;
        }
        Some(u32::from_le_bytes(data.try_into().ok()?))
    }

    /// Subkey names; `None` if enumeration fails part-way.
    fn subkey_names(&self) -> Option<Vec<String>> {
        let mut names = Vec::new();
        for index in 0u32.. {
            let mut buf = [0u16; MAX_KEY_NAME];
            let mut len = MAX_KEY_NAME as u32;
            // SAFETY: `buf` has `len` writable u16s; every optional pointer is null; `len` is a valid in/out.
            let rc = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    buf.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                return None;
            }
            names.push(OsString::from_wide(&buf[..len as usize]).to_string_lossy().into_owned());
        }
        Some(names)
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `RegOpenKeyExW` and is closed exactly once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// The build number of this Windows (`26100`).
pub fn windows_build() -> Option<String> {
    let key = RegKey::open(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    key.string("CurrentBuildNumber")
}

/// Runs `wsl.exe <args>` with `WSL_UTF8=1`, no window and a 5 s timeout. Returns (success, stdout).
fn run_wsl(args: &[&str]) -> Result<(bool, Vec<u8>), String> {
    let label = format!("wsl.exe {}", args.join(" "));
    // A disposable helper: no window, in the app's bridge job (M1.T13).
    let mut child = crate::win_job::spawn(
        Command::new(crate::wsl_deploy::wsl_exe())
            .args(args)
            .env("WSL_UTF8", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .map_err(|e| format!("{label}: spawn failed: {e}"))?;
    let mut stdout = child.stdout.take().ok_or_else(|| format!("{label}: no stdout"))?;
    // Drain on a thread so a full pipe cannot stall the child while we poll for the timeout.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + WSL_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().map_err(|_| format!("{label}: reader panicked"))?;
                return Ok((status.success(), out));
            }
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{label}: timed out after {}s", WSL_TIMEOUT.as_secs()));
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{label}: wait failed: {e}"));
            }
        }
    }
}

/// Calls `report` with [`registered`] now and again after every change of the registrations, on a thread of its
/// own for the life of the app. The thread blocks in the kernel between changes, so an idle app is never woken
/// (D15).
pub fn watch_app(report: impl Fn(Vec<Registered>) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("zk-wsl-watch".to_owned())
        .spawn(move || {
            let watching = watch_lxss(|| {
                if let Some(now) = registered(&SystemHost) {
                    report(now);
                }
            });
            if let Err(code) = watching {
                tracing::warn!("WSL registrations cannot be watched (error {code}): new distros show at next start");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("WSL registration watch thread: {e}");
    }
}

/// Runs `changed` once, then after every change under `Lxss`, the key's creation included. Blocks in between;
/// returns only when watching is impossible.
fn watch_lxss(mut changed: impl FnMut()) -> Result<(), u32> {
    // SAFETY: no security attributes and no name; an auto-reset event, not signaled. It lives as long as the watch.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    if event.is_null() {
        // SAFETY: reads this thread's last error, set by the failed call above.
        return Err(unsafe { GetLastError() });
    }
    loop {
        let lxss = RegKey::open(HKEY_CURRENT_USER, LXSS_KEY).ok();
        let below = i32::from(lxss.is_some());
        let key = match lxss {
            Some(key) => key,
            None => RegKey::open(HKEY_CURRENT_USER, LXSS_PARENT)?,
        };
        // Armed before the read, so a change during it is not lost.
        // SAFETY: `key` is an open key with notify access (`KEY_READ`), kept open until the wait returned; `event`
        // is a live event handle; asynchronous, so the call returns at once.
        let rc = unsafe {
            RegNotifyChangeKeyValue(
                key.0,
                below,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                event,
                1,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(rc);
        }
        // Created between the open and the watch of its parent: watch it instead.
        if below == 0 && RegKey::open(HKEY_CURRENT_USER, LXSS_KEY).is_ok() {
            continue;
        }
        changed();
        // SAFETY: `event` is a live handle of this thread.
        if unsafe { WaitForSingleObject(event, INFINITE) } != WAIT_OBJECT_0 {
            // SAFETY: as above, the wait's error.
            return Err(unsafe { GetLastError() });
        }
        std::thread::sleep(SETTLE);
    }
}

impl WslHost for SystemHost {
    fn read_lxss(&self) -> Option<Lxss> {
        let lxss = RegKey::open(HKEY_CURRENT_USER, LXSS_KEY).ok()?;
        let subkeys = lxss
            .subkey_names()?
            .into_iter()
            .map(|guid| {
                let sub = RegKey::open(lxss.0, &guid).ok();
                LxssKey {
                    name: sub.as_ref().and_then(|k| k.string("DistributionName")),
                    version: sub.as_ref().and_then(|k| k.dword("Version")),
                    state: sub.as_ref().and_then(|k| k.dword("State")),
                    run_oobe: sub.as_ref().and_then(|k| k.dword("RunOOBE")),
                    guid,
                }
            })
            .collect();
        Some(Lxss {
            default_guid: lxss.string("DefaultDistribution"),
            subkeys,
        })
    }

    fn service_present(&self) -> bool {
        // SAFETY: null machine and database names select the local active database.
        let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
        if scm.is_null() {
            return false;
        }
        let found = WSL_SERVICES.iter().any(|name| {
            let name = wide(name);
            // SAFETY: `scm` is a live service-manager handle and `name` is NUL-terminated.
            let service = unsafe { OpenServiceW(scm, name.as_ptr(), SERVICE_QUERY_STATUS) };
            if service.is_null() {
                return false;
            }
            // SAFETY: `service` was just opened and is closed once.
            unsafe { CloseServiceHandle(service) };
            true
        });
        // SAFETY: `scm` was opened above and is closed once.
        unsafe { CloseServiceHandle(scm) };
        found
    }

    fn list_quiet(&self) -> Result<Vec<u8>, String> {
        let (ok, out) = run_wsl(&["-l", "-q"])?;
        if ok {
            Ok(out)
        } else {
            Err("wsl.exe -l -q failed (no installed distributions?)".to_owned())
        }
    }

    fn list_running(&self) -> Result<Vec<u8>, String> {
        // `--running` with nothing running may exit non-zero with a message; the caller only matches names.
        run_wsl(&["-l", "--running", "-q"]).map(|(_, out)| out)
    }
}

#[cfg(test)]
mod tests {
    /// AC-CONFIG-19: this computer's own registry has the number the footer names Windows by.
    #[test]
    fn the_registry_has_the_build_of_windows() {
        let build = super::windows_build().and_then(|build| build.parse::<u32>().ok());
        assert!(build.is_some_and(|build| build > 10_000), "{build:?}");
    }
}
