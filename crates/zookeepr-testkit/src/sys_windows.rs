//! The kit's Windows syscalls (testing/E2E.md §2.2, §2.9, §2.13): the process table (Toolhelp), a process's
//! identity (pid + creation time), image path and command line, termination, `AF_UNIX` socket files, and the
//! named-pipe servers behind `BlockHandle` and `Hold`; for the perf rows (`tests/perf_m1`), per-process counters,
//! a bare ConPTY host, the top-level windows and loaded modules of a process; the processes holding a path open.
//! Test-only; nothing here decides anything.
#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows_sys::Win32::Foundation::{FILETIME, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};

pub(crate) fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Takes ownership of a handle a Win32 call returned; `None` for the null or invalid handle.
pub(crate) fn owned(handle: HANDLE) -> Option<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: a valid handle just returned to this process and owned by nobody else; closed once by the owner.
    Some(unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub(crate) fn raw(handle: &OwnedHandle) -> HANDLE {
    std::os::windows::io::AsRawHandle::as_raw_handle(handle)
}

mod console;
mod files;
mod job;
mod pipe;
mod window;

pub use console::{console, ctrl_event, wait_signal};
pub use files::{is_socket, pids_using};
pub use job::{app_job, assign_current, breakaway_ok_job, in_job, kill_on_close_job, pid_in_job};
pub use pipe::{pipe_accept, pipe_inbound, pipe_instance};
pub use window::foreground_pid;

// ---- perf counters (tests/perf_m1) --------------------------------------------------------------------------------

/// One process of a `SystemProcessInformation` snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcCounters {
    pub pid: u32,
    pub ppid: u32,
    /// The image name (`zookeepr.exe`); empty for the idle process.
    pub name: String,
    /// Private committed bytes: `PrivateUsage` of `PROCESS_MEMORY_COUNTERS_EX` (Herdr's metric, D25a).
    pub private_bytes: u64,
    pub working_set: u64,
    /// User plus kernel time of every thread, in 100 ns units.
    pub cpu_100ns: u64,
    /// Context switches summed over every live thread (each one a switch onto the CPU, what ETW's CSwitch counts).
    pub switches: u64,
    /// Each live thread's id and context switches; they sum to `switches`.
    pub threads: Vec<(u32, u64)>,
}

const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
/// `SYSTEM_PROCESS_INFORMATION` and `SYSTEM_THREAD_INFORMATION` on x64: sizes and the offsets read here.
const PROC_SIZE: usize = 256;
const THREAD_SIZE: usize = 80;

/// Every process with its counters, from one `NtQuerySystemInformation(SystemProcessInformation)` snapshot.
pub fn process_counters() -> Vec<ProcCounters> {
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let mut need = 0u32;
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // SAFETY: `buf` is writable for `len` bytes (the heap aligns it to 16, beyond the 8 the records need) and
        // `need` is a writable word.
        let status =
            unsafe { NtQuerySystemInformation(SystemProcessInformation, buf.as_mut_ptr().cast(), len, &raw mut need) };
        match status {
            STATUS_INFO_LENGTH_MISMATCH => buf = vec![0u8; (need as usize).max(buf.len()) * 2],
            s if s < 0 => return Vec::new(),
            _ => break,
        }
    }
    let base = buf.as_ptr() as usize;
    parse_processes(&buf, base)
}

/// The records of a `SystemProcessInformation` buffer that lives at address `base` (image names point into it).
fn parse_processes(buf: &[u8], base: usize) -> Vec<ProcCounters> {
    let bytes = |at: usize, n: usize| buf.get(at..at + n).unwrap_or(&[]);
    let u32_at = |at: usize| u32::from_le_bytes(bytes(at, 4).try_into().unwrap_or_default());
    let u64_at = |at: usize| u64::from_le_bytes(bytes(at, 8).try_into().unwrap_or_default());
    let mut out = Vec::new();
    let mut links = Vec::new();
    let mut at = 0;
    while at + PROC_SIZE <= buf.len() {
        let threads = u32_at(at + 4) as usize;
        let name_len = usize::from(u16::from_le_bytes(bytes(at + 56, 2).try_into().unwrap_or_default()));
        let name_at = usize::try_from(u64_at(at + 64)).unwrap_or(0);
        let name = match name_at.checked_sub(base) {
            Some(off) if name_len > 0 => {
                let units: Vec<u16> = bytes(off, name_len)
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            _ => String::new(),
        };
        // Per thread: `ClientId.UniqueThread` at +48, `ContextSwitches` at +64.
        let thread_list: Vec<(u32, u64)> = (0..threads)
            .map(|t| at + PROC_SIZE + t * THREAD_SIZE)
            .map(|th| (u64_at(th + 48) as u32, u64::from(u32_at(th + 64))))
            .collect();
        let (pid, ppid) = (u64_at(at + 80) as u32, u64_at(at + 88) as u32);
        // `CreateTime` is at +32.
        links.push((pid, ppid, Some(u64_at(at + 32))));
        out.push(ProcCounters {
            pid,
            ppid,
            name,
            working_set: u64_at(at + 144),
            // PagefileUsage: the process's private commit, what `PrivateUsage` reports.
            private_bytes: u64_at(at + 184),
            cpu_100ns: u64_at(at + 40) + u64_at(at + 48),
            switches: thread_list.iter().map(|t| t.1).sum(),
            threads: thread_list,
        });
        match u32_at(at) as usize {
            0 => break,
            next => at += next,
        }
    }
    let parents = crate::procs::true_parents(links);
    for process in &mut out {
        process.ppid = parents.get(&process.pid).copied().unwrap_or(0);
    }
    out
}

type CreatePc = unsafe extern "system" fn(
    windows_sys::Win32::System::Console::COORD,
    HANDLE,
    HANDLE,
    u32,
    *mut windows_sys::Win32::System::Console::HPCON,
) -> windows_sys::core::HRESULT;
type ClosePc = unsafe extern "system" fn(windows_sys::Win32::System::Console::HPCON);

/// A pseudoconsole, closed on drop.
struct PseudoConsole {
    hpc: windows_sys::Win32::System::Console::HPCON,
    close: ClosePc,
}

impl Drop for PseudoConsole {
    fn drop(&mut self) {
        // SAFETY: a pseudoconsole this value created, closed once.
        unsafe { (self.close)(self.hpc) };
    }
}

fn anon_pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: two writable handle slots; default security, default buffer size.
    if unsafe { windows_sys::Win32::System::Pipes::CreatePipe(&raw mut read, &raw mut write, null(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        owned(read).ok_or_else(io::Error::last_os_error)?,
        owned(write).ok_or_else(io::Error::last_os_error)?,
    ))
}

/// Runs `command_line` on a bare pseudoconsole of `cols`×`rows`: the bundle's `conpty_dir\conpty.dll` (with its
/// `x64\OpenConsole.exe`), else kernel32's inbox ConPTY. This process drains the output pipe in 64 KiB reads and
/// parses nothing. `go` runs once the child exists. Returns the time from `go`'s return to the output's EOF (the
/// child exited, then the pseudoconsole was closed) and the bytes drained.
pub fn conpty_drain(
    conpty_dir: Option<&Path>,
    command_line: &str,
    cols: i16,
    rows: i16,
    go: impl FnOnce(),
) -> io::Result<(Duration, u64)> {
    use std::io::Read;
    use windows_sys::Win32::System::Console::{COORD, HPCON};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
        InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
        STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
    };

    let module = match conpty_dir {
        // SAFETY: a NUL-terminated absolute path; the search flags keep conpty.dll's imports to its dir and System32.
        Some(dir) => unsafe {
            LoadLibraryExW(
                wide(dir.join("conpty.dll").as_os_str()).as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        },
        // SAFETY: a NUL-terminated name; kernel32 is loaded in every process.
        None => unsafe { GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr()) },
    };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    let export = |name: &std::ffi::CStr| {
        // SAFETY: a loaded module that stays loaded; a NUL-terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .ok_or_else(|| io::Error::other(format!("no {name:?} export")))
    };
    let (create, close) = (export(c"CreatePseudoConsole")?, export(c"ClosePseudoConsole")?);
    // SAFETY: these exports have exactly these signatures (consoleapi.h), in conpty.dll as in kernel32.
    let (create, close) = unsafe {
        (
            std::mem::transmute::<unsafe extern "system" fn() -> isize, CreatePc>(create),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, ClosePc>(close),
        )
    };

    let (in_read, in_write) = anon_pipe()?;
    let (out_read, out_write) = anon_pipe()?;
    let mut hpc: HPCON = 0;
    // SAFETY: two valid pipe ends (the host duplicates them) and a writable console slot.
    let hr = unsafe {
        create(
            COORD { X: cols, Y: rows },
            raw(&in_read),
            raw(&out_write),
            0,
            &raw mut hpc,
        )
    };
    if hr < 0 {
        return Err(io::Error::other(format!("CreatePseudoConsole: {hr:#x}")));
    }
    let console = PseudoConsole { hpc, close };
    drop((in_read, out_write));

    let mut size = 0usize;
    // SAFETY: a size query: no list is written.
    unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &raw mut size) };
    let mut storage = vec![0u64; size.div_ceil(8)];
    let list = storage.as_mut_ptr().cast::<std::ffi::c_void>();
    // SAFETY: `storage` holds `size` 8-aligned bytes and outlives every use of `list`; the attribute's value is
    // the console handle itself, as ConPTY requires.
    let ready = unsafe {
        InitializeProcThreadAttributeList(list, 1, 0, &raw mut size) != 0
            && UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console.hpc as *const std::ffi::c_void,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ) != 0
    };
    if !ready {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: all-zero STARTUPINFOEXW and PROCESS_INFORMATION are valid; null std handles give the child the
    // console's, never this process's.
    let (mut startup, mut info): (STARTUPINFOEXW, PROCESS_INFORMATION) = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = list;
    let mut line = wide(OsStr::new(command_line));
    // SAFETY: `line` is NUL-terminated and writable; no handle is inherited; the attribute list is initialised.
    let created = unsafe {
        CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT,
            null(),
            null(),
            &raw const startup.StartupInfo,
            &raw mut info,
        )
    };
    // SAFETY: the list was initialised above and is not used again.
    unsafe { DeleteProcThreadAttributeList(list) };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    let (process, _thread) = (owned(info.hProcess), owned(info.hThread));
    let process = process.ok_or_else(|| io::Error::other("CreateProcessW returned no process handle"))?;
    let reader = std::thread::spawn(move || {
        let mut out = File::from(out_read);
        let mut buf = vec![0u8; 64 << 10];
        let mut drained = 0u64;
        while let Ok(n @ 1..) = out.read(&mut buf) {
            drained += n as u64;
        }
        (drained, Instant::now())
    });
    go();
    let start = Instant::now();
    // SAFETY: a process handle with SYNCHRONIZE access.
    unsafe { WaitForSingleObject(raw(&process), INFINITE) };
    // The host flushes and exits; its end of the output pipe closes after the last bytes.
    drop(console);
    let (drained, end) = reader
        .join()
        .map_err(|_| io::Error::other("the ConPTY reader panicked"))?;
    drop(in_write);
    Ok((end.saturating_duration_since(start), drained))
}

/// The visible top-level windows of `pid` whose window class is `class` (a console the process is attached to
/// reports its pseudo window as the process's too).
pub fn top_windows(pid: u32, class: &str) -> Vec<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
    };
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> i32 {
        // SAFETY: `found` is the `&mut (u32, Vec<HWND>)` below, alive for the whole EnumWindows call.
        let found = unsafe { &mut *(found as *mut (u32, Vec<HWND>)) };
        let mut owner = 0u32;
        // SAFETY: a window handle EnumWindows passed in and a writable pid word.
        unsafe { GetWindowThreadProcessId(hwnd, &raw mut owner) };
        // SAFETY: as above.
        if owner == found.0 && unsafe { IsWindowVisible(hwnd) } != 0 {
            found.1.push(hwnd);
        }
        1
    }
    let mut found: (u32, Vec<HWND>) = (pid, Vec::new());
    // SAFETY: `each` only touches `found`, which outlives the call.
    unsafe { EnumWindows(Some(each), (&raw mut found) as LPARAM) };
    found
        .1
        .into_iter()
        .filter(|&hwnd| {
            let mut name = [0u16; 256];
            // SAFETY: a window handle and a writable buffer of the given length.
            let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
            String::from_utf16_lossy(&name[..usize::try_from(len).unwrap_or(0)]) == class
        })
        .collect()
}

/// Posts `WM_CLOSE` to every visible top-level window of `pid` with window class `class` (its close button);
/// returns how many took it.
pub fn close_windows(pid: u32, class: &str) -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    top_windows(pid, class)
        .into_iter()
        // SAFETY: a window handle of `pid`; posting WM_CLOSE with no parameters.
        .filter(|&hwnd| unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0)
        .count()
}

/// The file names of the modules loaded in `pid` (lower case; a Toolhelp module snapshot).
pub fn modules(pid: u32) -> Vec<String> {
    module_ranges(pid).iter().map(|m| file_name(&m.2)).collect()
}

/// The full paths of the modules loaded in `pid`, as `GetModuleFileNameW` names them.
pub fn module_paths(pid: u32) -> Vec<PathBuf> {
    module_ranges(pid).into_iter().map(|m| m.2).collect()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// The modules loaded in `pid`: `(base, end, path)`.
fn module_ranges(pid: u32) -> Vec<(usize, usize, PathBuf)> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    };
    // SAFETY: a module snapshot of `pid`; the handle is owned below.
    let Some(snap) = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // SAFETY: an all-zero MODULEENTRY32W is valid; `dwSize` is set before use.
    let mut entry: MODULEENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
    // SAFETY: a valid snapshot handle and a writable entry whose `dwSize` is set.
    let mut ok = unsafe { Module32FirstW(raw(&snap), &raw mut entry) };
    while ok != 0 {
        let end = entry
            .szExePath
            .iter()
            .position(|&u| u == 0)
            .unwrap_or(entry.szExePath.len());
        let base = entry.modBaseAddr as usize;
        out.push((
            base,
            base + entry.modBaseSize as usize,
            PathBuf::from(OsString::from_wide(&entry.szExePath[..end])),
        ));
        // SAFETY: as above.
        ok = unsafe { Module32NextW(raw(&snap), &raw mut entry) };
    }
    out
}

/// The module (lower-case file name) holding each thread's Win32 start address, for threads `tids` of `pid`;
/// `None` when the thread is gone or its start address lies in no module.
pub fn thread_start_modules(pid: u32, tids: &[u32]) -> Vec<Option<String>> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationThread, ThreadQuerySetWin32StartAddress};
    use windows_sys::Win32::System::Threading::{OpenThread, THREAD_QUERY_INFORMATION};
    let ranges = module_ranges(pid);
    tids.iter()
        .map(|&tid| {
            // SAFETY: opens a thread for querying; a null handle (gone, no access) gives `None`.
            let thread = owned(unsafe { OpenThread(THREAD_QUERY_INFORMATION, 0, tid) })?;
            let mut start = 0usize;
            // SAFETY: `start` is a writable pointer-sized slot, the size this information class returns.
            let status = unsafe {
                NtQueryInformationThread(
                    raw(&thread),
                    ThreadQuerySetWin32StartAddress,
                    (&raw mut start).cast(),
                    size_of::<usize>() as u32,
                    null_mut(),
                )
            };
            if status < 0 {
                return None;
            }
            ranges
                .iter()
                .find(|(base, end, _)| (*base..*end).contains(&start))
                .map(|m| file_name(&m.2))
        })
        .collect()
}

/// Whether this process has no console window (`GetConsoleWindow() == NULL`): what `CREATE_NO_WINDOW` gives a
/// console program (`git-shim`).
pub fn console_window_null() -> bool {
    // SAFETY: no arguments; returns this process's console window handle or null.
    unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() }.is_null()
}

/// Whether this process's stdin is the `NUL` device: a character device that is not a console.
pub fn stdin_is_null() -> bool {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, GetFileType};
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE};
    // SAFETY: the standard input handle of this process (not owned; never closed here).
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut mode = 0;
    // SAFETY: a handle of this process and a writable mode word.
    unsafe { GetFileType(handle) == FILE_TYPE_CHAR && GetConsoleMode(handle, &raw mut mode) == 0 }
}

/// This process's parent pid, from the process table, while that parent runs.
pub fn parent_pid() -> Option<u32> {
    let me = std::process::id();
    let (_, parent) = processes().into_iter().find(|&(pid, _)| pid == me)?;
    let table = [(me, parent), (parent, 0)].map(|(pid, ppid)| (pid, ppid, start_time(pid)));
    crate::procs::true_parents(table)
        .remove(&me)
        .filter(|&parent| parent != 0)
}

/// `(pid, parent pid)` of every process (a Toolhelp snapshot), for [`crate::procs::true_parents`].
pub(crate) fn processes() -> Vec<(u32, u32)> {
    // SAFETY: a process snapshot of the whole system; the handle is owned below.
    let Some(snap) = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    // SAFETY: a valid snapshot handle and a writable entry whose `dwSize` is set.
    let mut ok = unsafe { Process32FirstW(raw(&snap), &raw mut entry) };
    while ok != 0 {
        out.push((entry.th32ProcessID, entry.th32ParentProcessID));
        // SAFETY: as above.
        ok = unsafe { Process32NextW(raw(&snap), &raw mut entry) };
    }
    out
}

fn open(pid: u32, access: u32) -> Option<OwnedHandle> {
    // SAFETY: OpenProcess takes plain values; the handle is owned by the result.
    owned(unsafe { OpenProcess(access, 0, pid) })
}

fn creation(process: &OwnedHandle) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: a process handle with query access and four writable FILETIMEs.
    let ok = unsafe {
        GetProcessTimes(
            raw(process),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    (ok != 0).then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// The creation time of `pid` (100 ns since 1601), while some process has that pid.
pub fn start_time(pid: u32) -> Option<u64> {
    creation(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?)
}

/// Whether `pid` is still the process created at `start` and has not exited.
pub fn alive(pid: u32, start: u64) -> bool {
    let Some(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE) else {
        return false;
    };
    // SAFETY: a process handle with SYNCHRONIZE access; a zero timeout only polls.
    creation(&process) == Some(start) && unsafe { WaitForSingleObject(raw(&process), 0) } == WAIT_TIMEOUT
}

/// `TerminateProcess(pid, 1)` if `pid` is still the process created at `start`; returns whether it was sent.
pub fn terminate(pid: u32, start: u64) -> bool {
    let Some(process) = open(
        pid,
        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,
    ) else {
        return false;
    };
    // SAFETY: a process handle with SYNCHRONIZE access; a zero timeout only polls.
    let running = unsafe { WaitForSingleObject(raw(&process), 0) } == WAIT_TIMEOUT;
    // SAFETY: a process handle with PROCESS_TERMINATE access, checked to be the process created at `start`.
    creation(&process) == Some(start) && running && unsafe { TerminateProcess(raw(&process), 1) } != 0
}

/// The full Win32 path of `pid`'s executable.
pub fn image_path(pid: u32) -> Option<PathBuf> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = vec![0u16; 32 * 1024];
    let mut len = buf.len() as u32;
    // SAFETY: a process handle with query access; `buf` holds `len` writable units.
    let ok = unsafe { QueryFullProcessImageNameW(raw(&process), PROCESS_NAME_WIN32, buf.as_mut_ptr(), &raw mut len) };
    (ok != 0).then(|| PathBuf::from(OsString::from_wide(&buf[..len as usize])))
}

/// `pid`'s command line (`ProcessCommandLineInformation`, Windows 8.1+).
pub fn command_line(pid: u32) -> Option<String> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut len = 0u32;
    // SAFETY: a size query (no buffer); the call reports the needed length.
    unsafe {
        NtQueryInformationProcess(
            raw(&process),
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &raw mut len,
        )
    };
    if (len as usize) < size_of::<UNICODE_STRING>() {
        return None;
    }
    // 8-aligned, as the UNICODE_STRING at its start needs.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` holds `len` writable, 8-aligned bytes.
    let status = unsafe {
        NtQueryInformationProcess(
            raw(&process),
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            len,
            &raw mut len,
        )
    };
    if status < 0 {
        return None;
    }
    // SAFETY: on success the buffer starts with a UNICODE_STRING.
    let text = unsafe { &*buf.as_ptr().cast::<UNICODE_STRING>() };
    let units = usize::from(text.Length) / 2;
    if text.Buffer.is_null() || units == 0 {
        return Some(String::new());
    }
    let end = buf.as_ptr_range().end.cast::<u16>();
    // SAFETY: the string's buffer points into `buf` (after the header); checked to end inside it.
    if unsafe { text.Buffer.add(units) }.cast_const() > end {
        return None;
    }
    // SAFETY: `units` UTF-16 units inside `buf`, which outlives the slice.
    let slice = unsafe { std::slice::from_raw_parts(text.Buffer, units) };
    Some(String::from_utf16_lossy(slice))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn own_process_identity_and_command_line() {
        let me = std::process::id();
        let start = start_time(me).unwrap();
        assert!(alive(me, start));
        assert!(!alive(me, start + 1));
        assert!(
            !terminate(me, start + 1),
            "a different creation time is never terminated"
        );
        assert_eq!(image_path(me).unwrap(), std::env::current_exe().unwrap());
        let line = command_line(me).unwrap();
        assert!(line.contains("zookeepr_testkit"), "{line}");
        assert!(processes().iter().any(|&(pid, _)| pid == me));
    }

    #[test]
    fn a_child_is_seen_terminated_and_gone() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let start = start_time(pid).unwrap();
        assert!(processes().contains(&(pid, std::process::id())));
        assert!(terminate(pid, start));
        child.wait().unwrap();
        assert!(!alive(pid, start));
        assert!(!terminate(pid, start));
    }

    #[test]
    fn a_working_directory_holder_is_named() {
        let dir = std::env::temp_dir().join(format!("zk-sys-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "pause"])
            .current_dir(&dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // `CreateProcess` returns before the child's loader opens its working directory; `pause` prompts only
        // after, so its first output byte says the directory is held.
        let mut prompt = child.stdout.take().unwrap();
        assert_ne!(prompt.read(&mut [0; 64]).unwrap(), 0, "cmd.exe exited before pausing");
        let holders = pids_using(&dir).unwrap();
        let refused = std::fs::remove_dir(&dir).unwrap_err().raw_os_error();
        drop(child.stdin.take());
        child.wait().unwrap();
        assert_eq!((holders, refused), (vec![child.id()], Some(32)));
        assert_eq!(pids_using(&dir).unwrap(), Vec::<u32>::new());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn pipe_instances_release_readers() {
        let name = format!(r"\\.\pipe\zk-sys-test-{}", std::process::id());
        let mut server = pipe_instance(&name).unwrap();
        let reader_name = name;
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            File::open(reader_name).unwrap().read_to_string(&mut text).unwrap();
            text
        });
        pipe_accept(&server).unwrap();
        server.write_all(b"go").unwrap();
        drop(server);
        assert_eq!(reader.join().unwrap(), "go");
    }

    #[test]
    fn process_counters_name_this_process_and_its_memory() {
        let me = std::process::id();
        let all = process_counters();
        let mine = all.iter().find(|p| p.pid == me).expect("this process in the snapshot");
        let exe = std::env::current_exe().unwrap();
        assert_eq!(mine.name, exe.file_name().unwrap().to_string_lossy());
        assert_eq!(Some(mine.ppid), parent_pid());
        // A 64 MiB touched heap block shows up in private commit (the offsets read the right fields).
        let before = mine.private_bytes;
        let block = std::hint::black_box(vec![1u8; 64 << 20]);
        let after = process_counters().into_iter().find(|p| p.pid == me).unwrap();
        assert!(
            after.private_bytes >= before + (60 << 20),
            "{before} → {}",
            after.private_bytes
        );
        assert!(
            after.working_set >= 64 << 20 && after.switches > 0 && after.cpu_100ns > 0,
            "{after:?}"
        );
        drop(block);
    }

    /// A thread this test starts is found by id in the snapshot, and its start address resolves to this test
    /// binary; the per-thread counts sum to the process total.
    #[test]
    fn threads_are_counted_and_attributed_to_their_start_module() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            // SAFETY: no arguments; returns this thread's id.
            tx.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() })
                .unwrap();
            let _ = stop_rx.recv();
        });
        let tid = rx.recv().unwrap();
        let me = std::process::id();
        let mine = process_counters().into_iter().find(|p| p.pid == me).unwrap();
        assert!(
            mine.threads.iter().any(|t| t.0 == tid),
            "{tid} not in {:?}",
            mine.threads
        );
        assert_eq!(mine.threads.iter().map(|t| t.1).sum::<u64>(), mine.switches);
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_string_lossy().to_lowercase();
        // Rust threads start in the std thread trampoline, which is linked into this binary.
        assert_eq!(thread_start_modules(me, &[tid]), [Some(name)]);
        stop_tx.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_bare_inbox_conpty_is_drained_to_eof() {
        let (took, drained) = conpty_drain(None, "cmd.exe /d /c echo zk-bare-conpty", 80, 25, || {}).unwrap();
        assert!(drained >= "zk-bare-conpty".len() as u64, "{drained} bytes");
        assert!(took < Duration::from_secs(20), "{took:?}");
    }

    #[test]
    fn socket_files_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("zk-sock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("file"), "x").unwrap();
        drop(uds_windows::UnixListener::bind(dir.join("s.sock")).unwrap());
        assert_eq!(is_socket(&dir.join("s.sock")), Some(true), "a stale socket file");
        assert_eq!(is_socket(&dir.join("file")), Some(false));
        assert_eq!(is_socket(&dir), Some(false));
        assert_eq!(is_socket(&dir.join("nothing")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
