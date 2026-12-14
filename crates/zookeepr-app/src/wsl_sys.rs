//! Windows IO behind WSL discovery (M1.W1): `Lxss` registry enumeration, WSL service probe and the
//! `wsl.exe` list calls. No decisions live here; see the pure code in `wsl.rs`.
//!
//! Registry and service-manager access uses `windows-sys` only. Nothing here boots a distro: the registry and
//! service reads spawn nothing, and the two `wsl.exe` calls only list.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_SZ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{Lxss, LxssKey, WslHost};

const LXSS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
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

fn wsl_exe() -> PathBuf {
    // Absolute System32 path so a PATH entry cannot substitute another `wsl.exe`.
    std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("wsl.exe"))
        .unwrap_or_else(|| PathBuf::from("wsl.exe"))
}

/// Runs `wsl.exe <args>` with `WSL_UTF8=1`, no window and a 5 s timeout. Returns (success, stdout).
fn run_wsl(args: &[&str]) -> Result<(bool, Vec<u8>), String> {
    let label = format!("wsl.exe {}", args.join(" "));
    let mut child = Command::new(wsl_exe())
        .args(args)
        .env("WSL_UTF8", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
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
