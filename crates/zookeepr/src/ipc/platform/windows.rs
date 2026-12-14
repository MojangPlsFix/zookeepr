//! Windows: the `AF_UNIX` server with its owner-only DACL (AC-SEC-04/05) is not implemented yet, so binding fails
//! with `Unsupported` and `core serve` exits 1 with that reason. No socket value can exist: each type wraps an
//! uninhabited field, so every method taking one is unreachable by construction. The lifecycle syscalls (boot
//! facts, detached spawn) are real.
#![allow(unsafe_code)]

use std::io::{self, Read, Write};
use std::path::Path;

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation,
};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    TerminateProcess, UpdateProcThreadAttribute,
};
use windows_sys::core::BOOL;

use super::PathKind;
use crate::core::boot::{BootFacts, filetime_to_unix_ms, windows_boot_id};
use crate::ipc::launch::detach::win;
use crate::ipc::launch::{DaemonCommand, SpawnError};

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

// The pure flag values of `launch::detach::win` are the SDK's.
const _: () = {
    use windows_sys::Win32::System::Threading as t;
    assert!(win::CREATE_SUSPENDED == t::CREATE_SUSPENDED);
    assert!(win::DETACHED_PROCESS == t::DETACHED_PROCESS);
    assert!(win::CREATE_NEW_PROCESS_GROUP == t::CREATE_NEW_PROCESS_GROUP);
    assert!(win::CREATE_BREAKAWAY_FROM_JOB == t::CREATE_BREAKAWAY_FROM_JOB);
    assert!(win::CREATE_NO_WINDOW == t::CREATE_NO_WINDOW);
};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

/// A process or thread handle closed on drop.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from `CreateProcessW` and is closed exactly once, here.
        unsafe { CloseHandle(self.0) };
    }
}

/// The inherited environment with `overrides` applied, as a double-NUL-terminated UTF-16 block sorted by
/// case-insensitive name (names compare case-insensitively on Windows; each keeps its spelling).
fn env_block(overrides: &[(String, String)]) -> Vec<u16> {
    let mut vars: std::collections::BTreeMap<String, (OsString, OsString)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.to_str()?.to_uppercase(), (k, v))))
        .collect();
    for (k, v) in overrides {
        vars.insert(k.to_uppercase(), (OsString::from(k), OsString::from(v)));
    }
    let mut block = Vec::new();
    for (k, v) in vars.values() {
        block.extend(k.encode_wide());
        block.push(u16::from(b'='));
        block.extend(v.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// `IsProcessInJob(process, NULL)`: whether the process is in any job.
fn in_job(process: HANDLE) -> io::Result<bool> {
    let mut result: BOOL = 0;
    // SAFETY: `process` is a valid process handle and `result` a writable BOOL.
    if unsafe { IsProcessInJob(process, std::ptr::null_mut(), &raw mut result) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result != 0)
}

/// Marks `file`'s handle inheritable for the child's stdio; the handle list limits what is actually inherited.
fn inheritable(file: &std::fs::File) -> io::Result<HANDLE> {
    let handle = file.as_raw_handle() as HANDLE;
    // SAFETY: `handle` is owned by `file`, which outlives the `CreateProcessW` call.
    if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(handle)
}

/// Starts the daemon with `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB | CREATE_SUSPENDED` (D10, PLAN
/// §Detaching per OS), inheriting exactly {NUL, log} through `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`, in no new
/// process group. Before resuming it, its job membership is checked: a daemon left in the caller's (kill) job is
/// terminated and the start fails with `breakaway_denied`, as does a job that forbids breakaway.
pub fn sys_spawn_daemon(cmd: &DaemonCommand) -> Result<(), SpawnError> {
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&cmd.log)?;
    let nul = std::fs::OpenOptions::new().read(true).write(true).open("NUL")?;
    let log_handle = inheritable(&log)?;
    let nul_handle = inheritable(&nul)?;
    let handles = [nul_handle, log_handle];

    let mut size = 0usize;
    // SAFETY: the documented size query: a null list and a writable size.
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &raw mut size) };
    let mut attrs = vec![0u8; size];
    let list: LPPROC_THREAD_ATTRIBUTE_LIST = attrs.as_mut_ptr().cast();
    // SAFETY: `list` points to `size` writable bytes, as the query asked for.
    if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &raw mut size) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let result = spawn_with(cmd, list, &handles);
    // SAFETY: `list` was initialized above and is deleted once, after its last use.
    unsafe { DeleteProcThreadAttributeList(list) };
    result
}

fn spawn_with(
    cmd: &DaemonCommand,
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    handles: &[HANDLE; 2],
) -> Result<(), SpawnError> {
    // SAFETY: `handles` outlives the attribute list's use by `CreateProcessW`; the size is the array's.
    let ok = unsafe {
        UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            handles.as_ptr().cast(),
            std::mem::size_of_val(handles),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut info = STARTUPINFOEXW::default();
    info.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    info.StartupInfo.hStdInput = handles[0];
    info.StartupInfo.hStdOutput = handles[1];
    info.StartupInfo.hStdError = handles[1];
    info.lpAttributeList = list;

    let args: Vec<&str> = cmd.args.iter().map(String::as_str).collect();
    let mut line = wide(OsStr::new(&win::command_line(&cmd.bin.to_string_lossy(), &args)));
    let app = wide(cmd.bin.as_os_str());
    let cwd = wide(cmd.cwd.as_os_str());
    let env = env_block(&cmd.env);
    let flags = win::DAEMON_FLAGS | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT;
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: every string is NUL-terminated and outlives the call (`line` is writable, as required); the
    // environment block is double-NUL-terminated UTF-16; `info` is a complete STARTUPINFOEXW whose attribute
    // list holds two valid inheritable handles.
    let created = unsafe {
        CreateProcessW(
            app.as_ptr(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            flags,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            (&raw const info).cast(),
            &raw mut pi,
        )
    };
    if created == 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) && in_job(current_process()).unwrap_or(false) {
            return Err(SpawnError::BreakawayDenied(format!(
                "cannot start a persistent core from inside this launcher's job ({err}); start zookeepr from the Start menu"
            )));
        }
        return Err(err.into());
    }
    let process = Owned(pi.hProcess);
    let thread = Owned(pi.hThread);
    let accepted = win::accept_child(in_job(current_process())?, in_job(process.0)?);
    if !accepted {
        // SAFETY: the suspended child never ran; terminating it through our own handle is always allowed.
        unsafe { TerminateProcess(process.0, 1) };
        return Err(SpawnError::BreakawayDenied(
            "the core stayed in the caller's job; it is never left running there".to_owned(),
        ));
    }
    // SAFETY: `thread` is the suspended primary thread of the child we created.
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        let err = io::Error::last_os_error();
        // SAFETY: as above.
        unsafe { TerminateProcess(process.0, 1) };
        return Err(err.into());
    }
    Ok(())
}

fn current_process() -> HANDLE {
    // SAFETY: returns the pseudo handle of this process; no preconditions.
    unsafe { GetCurrentProcess() }
}

/// Windows reports a stale socket file as `ConnectionRefused` and refuses to `bind` over it (`AddrInUse`,
/// 10048; S6): the launcher deletes it after a failed connect, holding `spawn.lock` with `core.lock` free.
pub fn sys_unlink_stale_socket(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Windows needs no list: a directory whose executable runs cannot be renamed, so the collector skips it.
pub fn sys_running_exes() -> Vec<std::path::PathBuf> {
    Vec::new()
}
