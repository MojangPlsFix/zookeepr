//! Windows: the `AF_UNIX` server with its owner-only DACL (AC-SEC-04/05) is not implemented yet, so binding fails
//! with `Unsupported` and `core serve` exits 1 with that reason. No socket value can exist: each type wraps an
//! uninhabited field, so every method taking one is unreachable by construction. The lifecycle syscalls (boot
//! facts, detached spawn) are real.
#![allow(unsafe_code)]

use std::io::{self, Read, Write};
use std::path::Path;

use super::PathKind;
use crate::core::boot::{BootFacts, filetime_to_unix_ms, windows_boot_id};

#[derive(Debug)]
enum Never {}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "the core socket server is not implemented on Windows yet",
    )
}

#[derive(Debug)]
pub struct Listener {
    never: Never,
}

#[derive(Debug)]
pub struct Stream {
    never: Never,
}

impl Read for Stream {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        match self.never {}
    }
}

impl Write for Stream {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        match self.never {}
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.never {}
    }
}

pub fn sys_euid() -> u32 {
    0
}

pub fn sys_bind_owner_only(_path: &Path) -> io::Result<Listener> {
    Err(unsupported())
}

pub fn sys_accept(listener: &Listener) -> io::Result<Stream> {
    match listener.never {}
}

pub fn sys_connect(_path: &Path) -> io::Result<Stream> {
    Err(unsupported())
}

pub fn sys_try_clone(stream: &Stream) -> io::Result<Stream> {
    match stream.never {}
}

pub fn sys_shutdown(stream: &Stream) -> io::Result<()> {
    match stream.never {}
}

pub fn sys_path_kind(path: &Path) -> io::Result<PathKind> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(PathKind::Other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(PathKind::Missing),
        Err(err) => Err(err),
    }
}

pub fn sys_peer_uid(stream: &Stream) -> io::Result<u32> {
    match stream.never {}
}

/// `SYSTEM_TIMEOFDAY_INFORMATION` (ntdll, `SystemTimeOfDayInformation`); not in `windows-sys`.
#[repr(C)]
#[derive(Default)]
struct TimeOfDay {
    boot_time: i64,
    current_time: i64,
    time_zone_bias: i64,
    time_zone_id: u32,
    reserved: u32,
    boot_time_bias: u64,
    sleep_time_bias: u64,
}

/// The registry `BootId` counter (`…\Memory Management\PrefetchParameters`), incremented once per boot.
fn boot_counter() -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let key = wide(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters");
    let value = wide("BootId");
    let mut data: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    // SAFETY: both names are NUL-terminated UTF-16 buffers that outlive the call; `data` is a writable DWORD
    // and `len` holds its size, as `RRF_RT_REG_DWORD` requires.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &raw mut len,
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

/// The kernel-recorded boot time (FILETIME ticks), read once; never derived from `GetTickCount64`.
fn boot_filetime() -> Option<i64> {
    use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemTimeOfDayInformation};
    let mut info = TimeOfDay::default();
    let mut returned = 0u32;
    // SAFETY: `info` is a writable buffer of the size passed, laid out as SYSTEM_TIMEOFDAY_INFORMATION.
    let status = unsafe {
        NtQuerySystemInformation(
            SystemTimeOfDayInformation,
            (&raw mut info).cast(),
            std::mem::size_of::<TimeOfDay>() as u32,
            &raw mut returned,
        )
    };
    (status >= 0).then_some(info.boot_time)
}

/// The current boot: the registry boot counter as the identity, the kernel boot time for crash-window pruning.
pub fn sys_boot_facts() -> BootFacts {
    BootFacts {
        id: boot_counter().map(windows_boot_id),
        time_ms: boot_filetime().and_then(filetime_to_unix_ms),
    }
}

/// Windows has no SIGTERM; a detached daemon gets no console control events. Nothing to watch.
pub fn sys_on_terminate(_on_term: impl Fn() + Send + 'static) -> io::Result<()> {
    Ok(())
}

/// Starts `cmd` with no console (`DETACHED_PROCESS`).
pub fn sys_spawn_detached(cmd: &mut std::process::Command) -> io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::DETACHED_PROCESS;
    cmd.creation_flags(DETACHED_PROCESS).spawn()
}
