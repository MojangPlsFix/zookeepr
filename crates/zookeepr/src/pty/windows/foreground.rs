//! The foreground program of a terminal: its program and the processes that program started, and the image,
//! command line and cwd of the one in front, read from its PEB.
//!
//! Derived from herdr-core crates/herdr-core/src/platform/windows_foreground.rs, Apache-2.0; modified.

use crate::pty::windows::owned;
use std::cell::OnceCell;
use std::ffi::c_void;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::OwnedHandle;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows_sys::Win32::Foundation::{FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW, STARTF_USESTDHANDLES,
};

use super::adopt::job_members;
use super::win_plan::ProcInfo;
use super::{Foreground, check, raw, win_plan};

/// The live processes of the machine, from one snapshot taken when first needed and shared by the terminals read
/// together.
#[derive(Default)]
pub struct Processes(OnceCell<Vec<(u32, u32)>>);

/// The terminal's program `root` and the live processes that name it as their parent, out of every process of `seen`:
/// not only its job's, since a packaged app's children (pwsh from the Store) start outside the job.
pub(super) fn family(root: u32, seen: &Processes) -> Vec<ProcInfo> {
    let Some(info) = proc_info(root) else {
        return Vec::new();
    };
    let mut procs = vec![info];
    procs.extend(
        seen.0
            .get_or_init(processes)
            .iter()
            .filter(|&&(pid, parent)| parent == root && pid != root)
            .filter_map(|&(pid, _)| proc_info(pid)),
    );
    mark_helpers(&mut procs);
    procs
}

/// [`family`], and what else is in the terminal's job.
pub(super) fn household(root: u32, seen: &Processes) -> Vec<ProcInfo> {
    let mut procs = family(root, seen);
    let Some(started) = procs.first().map(|shell| shell.started) else {
        return procs;
    };
    let known: Vec<u32> = procs.iter().map(|proc| proc.pid).collect();
    let members = job_members(root, started).into_iter();
    procs.extend(members.filter(|pid| !known.contains(pid)).filter_map(proc_info));
    mark_helpers(&mut procs);
    procs
}

/// The shell comes first in `procs`.
fn mark_helpers(procs: &mut [ProcInfo]) {
    let [root, others @ ..] = procs else { return };
    if others.is_empty() {
        return;
    }
    let Ok((_, shell)) = streams(root.pid) else { return };
    for other in others {
        other.helper = streams(other.pid).is_ok_and(|(given, own)| win_plan::is_helper(given, own, shell));
    }
}

/// How many snapshots [`processes`] took on this thread.
#[cfg(test)]
pub(crate) fn snapshots() -> usize {
    SNAPSHOTS.get()
}

#[cfg(test)]
thread_local! {
    static SNAPSHOTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Every live process as (pid, parent pid), from one snapshot; empty when no snapshot can be taken.
pub(super) fn processes() -> Vec<(u32, u32)> {
    #[cfg(test)]
    SNAPSHOTS.set(SNAPSHOTS.get() + 1);
    // SAFETY: a process snapshot; a valid result is a new handle owned below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    // SAFETY: as above.
    let snapshot = unsafe { owned(snapshot) };
    // SAFETY: an all-zero PROCESSENTRY32W is valid; `dwSize` is set before use.
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut all = Vec::new();
    // SAFETY: a valid snapshot handle and a writable entry whose `dwSize` is set.
    let mut more = unsafe { Process32FirstW(raw(&snapshot), &raw mut entry) };
    while more != 0 {
        all.push((entry.th32ProcessID, entry.th32ParentProcessID));
        // SAFETY: as for Process32FirstW.
        more = unsafe { Process32NextW(raw(&snapshot), &raw mut entry) };
    }
    all
}

/// An open process handle.
pub(super) fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: plain call; a non-null result is a new handle owned only here.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    Ok(unsafe { owned(handle) })
}

pub(super) fn basic_info(process: &OwnedHandle) -> io::Result<PROCESS_BASIC_INFORMATION> {
    // SAFETY: an all-zero PROCESS_BASIC_INFORMATION is a valid out-parameter.
    let mut basic: PROCESS_BASIC_INFORMATION = unsafe { zeroed() };
    // SAFETY: `basic` is writable for the given size.
    let status = unsafe {
        NtQueryInformationProcess(
            raw(process),
            ProcessBasicInformation,
            (&raw mut basic).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!(
            "NtQueryInformationProcess: NTSTATUS {status:#010x}"
        )));
    }
    Ok(basic)
}

fn image_path(process: &OwnedHandle) -> io::Result<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: `path` is writable for `len` units.
    check(unsafe { QueryFullProcessImageNameW(raw(process), PROCESS_NAME_WIN32, path.as_mut_ptr(), &raw mut len) })?;
    Ok(String::from_utf16_lossy(&path[..len as usize]))
}

/// When `process` (opened with at least `PROCESS_QUERY_LIMITED_INFORMATION`) was created, in FILETIME ticks.
pub(super) fn created(process: &OwnedHandle) -> Option<u64> {
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: four writable FILETIMEs.
    check(unsafe { GetProcessTimes(raw(process), created, exited, kernel, user) }).ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

pub(super) fn proc_info(pid: u32) -> Option<ProcInfo> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let basic = basic_info(&process).ok()?;
    let started = created(&process)?;
    let image = image_path(&process).ok()?;
    Some(ProcInfo {
        pid,
        parent: u32::try_from(basic.InheritedFromUniqueProcessId).unwrap_or(0),
        started,
        name: image.rsplit('\\').next().unwrap_or_default().to_owned(),
        helper: false,
    })
}

/// `UNICODE_STRING` on x64.
#[repr(C)]
#[derive(Clone, Copy)]
struct UnicodeString {
    length: u16,
    maximum: u16,
    buffer: usize,
}

/// Where the x64 PEB keeps `ProcessParameters`, and where those keep `StandardInput` (then output and error),
/// `CurrentDirectory.DosPath`, `CommandLine` and `WindowFlags` (winternl.h layouts).
const PEB_PARAMETERS: usize = 0x20;
const PARAMETERS_STREAMS: usize = 0x20;
const PARAMETERS_CWD: usize = 0x38;
const PARAMETERS_COMMAND_LINE: usize = 0x70;
const PARAMETERS_WINDOW_FLAGS: usize = 0xa4;

/// Reads a `T` from `address` in `process`.
fn read_remote<T: Copy>(process: &OwnedHandle, address: usize) -> io::Result<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut read = 0usize;
    // SAFETY: `value` is writable for size_of::<T>() bytes; the remote address is only read by the kernel.
    check(unsafe {
        ReadProcessMemory(
            raw(process),
            address as *const c_void,
            value.as_mut_ptr().cast(),
            size_of::<T>(),
            &raw mut read,
        )
    })?;
    if read != size_of::<T>() {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    // SAFETY: the kernel wrote all size_of::<T>() bytes; `T` is plain data (integers) here.
    Ok(unsafe { value.assume_init() })
}

fn read_remote_string(process: &OwnedHandle, string: UnicodeString) -> io::Result<Vec<u16>> {
    let mut units = vec![0u16; usize::from(string.length) / 2];
    if units.is_empty() {
        return Ok(units);
    }
    let mut read = 0usize;
    // SAFETY: `units` is writable for `length` bytes.
    check(unsafe {
        ReadProcessMemory(
            raw(process),
            string.buffer as *const c_void,
            units.as_mut_ptr().cast(),
            usize::from(string.length),
            &raw mut read,
        )
    })?;
    units.truncate(read / 2);
    Ok(units)
}

/// Whether `pid` was given its standard streams, and their handles in it. The handles are only compared: asking one what it
/// is waits for a read that is under way on it.
fn streams(pid: u32) -> io::Result<(bool, [usize; 3])> {
    let process = open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ)?;
    let peb = basic_info(&process)?.PebBaseAddress as usize;
    let parameters: usize = read_remote(&process, peb + PEB_PARAMETERS)?;
    let flags: u32 = read_remote(&process, parameters + PARAMETERS_WINDOW_FLAGS)?;
    let streams = read_remote(&process, parameters + PARAMETERS_STREAMS)?;
    Ok((flags & STARTF_USESTDHANDLES != 0, streams))
}

/// `pid`'s program name, command line and current directory, read from its process parameters.
pub(super) fn read_process(pid: u32) -> io::Result<Foreground> {
    let process = open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ)?;
    let image = image_path(&process)?;
    let peb = basic_info(&process)?.PebBaseAddress as usize;
    let parameters: usize = read_remote(&process, peb + PEB_PARAMETERS)?;
    let cwd = read_remote_string(&process, read_remote(&process, parameters + PARAMETERS_CWD)?)?;
    let line = read_remote_string(&process, read_remote(&process, parameters + PARAMETERS_COMMAND_LINE)?)?;
    let cwd = String::from_utf16_lossy(&cwd);
    Ok(Foreground {
        pid,
        comm: win_plan::program_name(&image).to_owned(),
        cmdline: win_plan::split(&line),
        cwd: PathBuf::from(win_plan::trim_cwd(&cwd)),
    })
}
