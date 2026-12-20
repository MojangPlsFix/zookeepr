//! Windows: the core socket is `AF_UNIX` through `uds_windows` (D45, S6, docs/spikes/e-uds.md) with user-only
//! DACLs on the run dir and the socket (AC-SEC-04/05); the boot facts and the detached spawn of the lifecycle.
#![allow(unsafe_code)]

use std::io::{self, Read, Write};
use std::os::windows::io::AsRawSocket;
use std::path::Path;
use std::sync::Arc;

use windows_sys::Win32::System::IO::CancelIoEx;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_MORE_DATA, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
    SetHandleInformation,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FindClose, FindFirstFileW, MOVEFILE_WRITE_THROUGH, MoveFileExW, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, IsProcessInJob, JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, OpenJobObjectW, QueryInformationJobObject,
};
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

pub use uds_windows::UnixListener as Listener;

/// One connected socket. Its clones share the one Winsock handle (no `WSADuplicateSocket`), so
/// [`sys_shutdown`] can cancel the `recv`/`send` a reader or writer thread is blocked in on it.
#[derive(Debug, Clone)]
pub struct Stream(Arc<uds_windows::UnixStream>);

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

/// Windows has no uid: every caller is "the same user" here, and the user check is the ACL (see
/// [`sys_bind_owner_only`] and [`sys_peer_uid`]).
pub fn sys_euid() -> u32 {
    0
}

/// Binds and listens at `path` (`AF_UNIX` through `uds_windows`, D45). First the run dir gets a protected DACL with
/// one Allow ACE, full control for this process's user SID (no inherited ACEs, no SYSTEM, Administrators or Users);
/// after the bind the socket file gets the same as its own protected DACL. Another user's `connect` is then refused
/// by Windows with `WSAEACCES` (AC-SEC-04/05, S6). The path length (≤ 106 bytes) was checked by the layout.
pub fn sys_bind_owner_only(path: &Path) -> io::Result<Listener> {
    let sid = acl::current_user_sid()?;
    if let Some(dir) = path.parent() {
        acl::set_owner_only(dir, &sid, true)?;
    }
    let listener = Listener::bind(path).map_err(wsa)?;
    acl::set_owner_only(path, &sid, false)?;
    Ok(listener)
}

pub fn sys_accept(listener: &Listener) -> io::Result<Stream> {
    listener
        .accept()
        .map(|(stream, _)| Stream(Arc::new(stream)))
        .map_err(wsa)
}

/// Connects to `path`. A missing or stale socket file is `ConnectionRefused` (10061), never `NotFound` (S6).
pub fn sys_connect(path: &Path) -> io::Result<Stream> {
    uds_windows::UnixStream::connect(path)
        .map(|stream| Stream(Arc::new(stream)))
        .map_err(wsa)
}

/// Another handle on the same socket (shared, so a shutdown reaches every thread using it).
pub fn sys_try_clone(stream: &Stream) -> io::Result<Stream> {
    Ok(stream.clone())
}

/// Shuts both directions down, then cancels whatever `recv`/`send` is pending on the socket: unlike Linux,
/// Winsock's `shutdown` does not wake a thread blocked in `recv` on it, which then waited for the peer to hang up
/// (a 2 s drain with idle clients). The cancelled call fails, which the reader and writer treat as the end.
pub fn sys_shutdown(stream: &Stream) -> io::Result<()> {
    let shut = stream.0.shutdown(std::net::Shutdown::Both);
    // SAFETY: the socket handle is open while `stream` lives; a NULL OVERLAPPED cancels all its pending I/O, from
    // any thread. Nothing pending (ERROR_NOT_FOUND) is fine.
    unsafe { CancelIoEx(stream.0.as_raw_socket() as HANDLE, std::ptr::null()) };
    shut
}

/// The Winsock codes S6 measured, as the `ErrorKind`s the launcher and server match on: 10061 → `ConnectionRefused`
/// ("not running"), 10048 → `AddrInUse` (a stale socket file under a bind).
fn wsa(error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(WSAECONNREFUSED) => io::Error::new(io::ErrorKind::ConnectionRefused, error),
        Some(WSAEADDRINUSE) => io::Error::new(io::ErrorKind::AddrInUse, error),
        _ => error,
    }
}

const WSAECONNREFUSED: i32 = 10061;
const WSAEADDRINUSE: i32 = 10048;
/// The reparse tag of an `AF_UNIX` socket file.
const IO_REPARSE_TAG_AF_UNIX: u32 = 0x8000_0023;

/// What is at `path`, without following it: an `AF_UNIX` socket is a reparse point with the AF_UNIX tag.
pub fn sys_path_kind(path: &Path) -> io::Result<PathKind> {
    let mut data: WIN32_FIND_DATAW = WIN32_FIND_DATAW::default();
    // SAFETY: the name is NUL-terminated and `data` writable; the search handle is closed below.
    let find = unsafe { FindFirstFileW(wide(path.as_os_str()).as_ptr(), &raw mut data) };
    if find == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        return match error.kind() {
            io::ErrorKind::NotFound => Ok(PathKind::Missing),
            _ => Err(error),
        };
    }
    // SAFETY: `find` is a valid search handle, closed once.
    unsafe { FindClose(find) };
    let reparse = data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    Ok(if reparse && data.dwReserved0 == IO_REPARSE_TAG_AF_UNIX {
        PathKind::Socket
    } else {
        PathKind::Other
    })
}

/// Whether this process's token is elevated (`TokenElevation`): an Administrator running with full rights.
pub fn sys_is_elevated() -> io::Result<bool> {
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid out pointer; the pseudo handle needs no close.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    // SAFETY: `info` is a `TOKEN_ELEVATION` of the size passed; `token` is a valid open token, closed once.
    let ok = unsafe {
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut info).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let err = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 { Err(err) } else { Ok(()) }
    };
    ok.map(|()| info.TokenIsElevated != 0)
}

/// The "peer uid" Windows can give: ours. `AF_UNIX` on Windows has no `SO_PEERCRED`; the owner check is the
/// socket's and the run dir's user-only DACL (see [`sys_bind_owner_only`]), which Windows enforces at `connect`, so
/// every accepted peer runs as this user (or as an administrator, who can change any DACL anyway).
pub fn sys_peer_uid(_stream: &Stream) -> io::Result<u32> {
    Ok(sys_euid())
}

/// User-only DACLs (S6, `spikes/s6-uds/src/acl.rs`): built from SDDL with the user's SID, applied protected.
pub(super) mod acl {
    use std::ffi::{OsStr, OsString, c_void};
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
        SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    use super::{Owned, wide};

    /// Frees a `LocalAlloc`ed pointer on drop.
    pub(in super::super) struct Local(pub(in super::super) *mut c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a Win32 call that allocates with LocalAlloc, freed once.
            unsafe { LocalFree(self.0) };
        }
    }

    /// `S-1-5-21-…` of this process's token user.
    pub(in super::super) fn current_user_sid() -> io::Result<String> {
        let mut token: HANDLE = null_mut();
        // SAFETY: `token` is writable; the handle is closed by `Owned`.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Owned(token);
        let mut len = 0u32;
        // SAFETY: a size query.
        unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &raw mut len) };
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buf` holds `len` bytes, 8-aligned.
        if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &raw mut len) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call filled a TOKEN_USER at the start of `buf`, which stays alive below.
        let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
        let mut text: *mut u16 = null_mut();
        // SAFETY: the SID points into `buf`; `text` gets a LocalAlloc'ed NUL-terminated string.
        if unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _free = Local(text.cast());
        // SAFETY: `text` is NUL-terminated.
        let len = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
        // SAFETY: `len` units are readable.
        let units = unsafe { std::slice::from_raw_parts(text, len) };
        Ok(OsString::from_wide(units).to_string_lossy().into_owned())
    }

    /// The security descriptor SDDL `sddl` describes.
    pub(in super::super) fn descriptor(sddl: &str) -> io::Result<Local> {
        let sddl = wide(OsStr::new(sddl));
        let mut descriptor = null_mut();
        // SAFETY: `sddl` is NUL-terminated; the descriptor is LocalAlloc'ed and freed by `Local`.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Local(descriptor))
    }

    /// Makes `sid` the owner of `path` and replaces its DACL with a protected one holding one Allow ACE: full
    /// control for `sid` (inherited by files and subdirectories when `dir`). The owner is set because an elevated
    /// token gives what it creates to its default owner, Administrators, not to its user; the owner check
    /// ([`super::super::owner_only_sddl`]) wants the user, so an elevated and a plain process of one user accept
    /// each other's files.
    pub(in super::super) fn set_owner_only(path: &Path, sid: &str, dir: bool) -> io::Result<()> {
        let inherit = if dir { "OICI" } else { "" };
        let descriptor = descriptor(&format!("O:{sid}D:P(A;{inherit};FA;;;{sid})"))?;
        let (mut present, mut defaulted) = (0, 0);
        let mut dacl: *mut ACL = null_mut();
        // SAFETY: a valid descriptor; the DACL pointer points into it.
        if unsafe { GetSecurityDescriptorDacl(descriptor.0, &raw mut present, &raw mut dacl, &raw mut defaulted) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut owner: PSID = null_mut();
        // SAFETY: a valid descriptor; the owner pointer points into it.
        if unsafe { GetSecurityDescriptorOwner(descriptor.0, &raw mut owner, &raw mut defaulted) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut name = wide(path.as_os_str());
        // SAFETY: `name` is NUL-terminated; `owner` and `dacl` are valid while `descriptor` lives. A token may always
        // make its own user the owner.
        let result = unsafe {
            SetNamedSecurityInfoW(
                name.as_mut_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                null_mut(),
                dacl,
                null(),
            )
        };
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result as i32));
        }
        Ok(())
    }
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

/// Renames `from` to `to` unless `to` exists (`AlreadyExists` then): `MoveFileExW` without
/// `MOVEFILE_REPLACE_EXISTING`, so no second name of the file ever exists.
pub fn sys_rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: both are NUL-terminated UTF-16 strings that outlive the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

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
    let mut block = Vec::new();
    for (k, v) in win::merge_env(std::env::vars_os(), overrides) {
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

/// The limit flags of this process's immediate job; `None` when it is in no job or they cannot be read.
pub fn sys_job_limits() -> Option<u32> {
    if !in_job(current_process()).ok()? {
        return None;
    }
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is a valid plain-data value.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is writable for the size passed; a null job handle names the caller's job.
    let ok = unsafe {
        QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(info.BasicLimitInformation.LimitFlags)
}

/// The process ids of this process's immediate job (`QueryInformationJobObject(NULL, …)` names the innermost
/// one of a nested hierarchy); `None` when it is in no job.
fn launcher_job_pids() -> io::Result<Option<Vec<usize>>> {
    if !in_job(current_process())? {
        return Ok(None);
    }
    // JOBOBJECT_BASIC_PROCESS_ID_LIST: two u32 counts (one usize slot on 64-bit), then the ids.
    let header = std::mem::size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() - std::mem::size_of::<usize>();
    let header_slots = header.div_ceil(std::mem::size_of::<usize>());
    let mut capacity = 64usize;
    loop {
        let mut buf = vec![0usize; header_slots + capacity];
        let list: *mut JOBOBJECT_BASIC_PROCESS_ID_LIST = buf.as_mut_ptr().cast();
        // SAFETY: `buf` is writable for the size passed and aligned for the struct (usize alignment); a null job
        // handle names the caller's job.
        let ok = unsafe {
            QueryInformationJobObject(
                std::ptr::null_mut(),
                JobObjectBasicProcessIdList,
                list.cast(),
                u32::try_from(std::mem::size_of_val(buf.as_slice())).unwrap_or(u32::MAX),
                std::ptr::null_mut(),
            )
        };
        // SAFETY: the counts are in the header the call wrote (or left zeroed on failure).
        let (assigned, listed) = unsafe {
            (
                (*list).NumberOfAssignedProcesses as usize,
                (*list).NumberOfProcessIdsInList as usize,
            )
        };
        if ok != 0 && listed >= assigned {
            return Ok(Some(buf[header_slots..header_slots + listed].to_vec()));
        }
        let err = io::Error::last_os_error();
        if ok == 0 && err.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
            return Err(err);
        }
        capacity = capacity.max(assigned) * 2;
    }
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
    let accepted = match launcher_job_pids() {
        Ok(pids) => win::accept_child(pids.as_deref(), pi.dwProcessId),
        Err(err) => {
            // SAFETY: the suspended child never ran; terminating it through our own handle is always allowed.
            unsafe { TerminateProcess(process.0, 1) };
            return Err(err.into());
        }
    };
    if !accepted {
        // SAFETY: as above.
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

/// The daemon's own Job Object (D10): `core serve` joins it at start, so every process it starts from then on is a
/// member: ConPTY's `OpenConsole.exe` hosts and the programs on them (each terminal's job nests inside it), and
/// the exec runner's children such as git. `KILL_ON_JOB_CLOSE`: the daemon's exit or crash closes the only handle
/// and ends all of them. `BREAKAWAY_OK`: what must outlive the daemon (the WSL keeper, a successor core) is started
/// with `CREATE_BREAKAWAY_FROM_JOB` by [`sys_spawn_daemon`] and leaves it.
pub struct OwnJob(Owned);

/// Creates the daemon's job and puts this process into it (nested under any job it is already in).
pub fn sys_own_job() -> io::Result<OwnJob> {
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, SetInformationJobObject,
    };
    // SAFETY: no name and default security; a non-null result is a new handle closed by `Owned`.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = Owned(job);
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid (no limits).
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    // SAFETY: `limits` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given size.
    let set = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both handles are valid.
    if unsafe { AssignProcessToJobObject(job.0, current_process()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(OwnJob(job))
}

impl OwnJob {
    /// Waits until no process but this one is left in the job, or `deadline` passes; returns how many others
    /// still run (0 when all ended). Polled in 10 ms steps: it runs once, at the end of an orderly stop.
    pub fn wait_children(&self, deadline: std::time::Instant) -> u32 {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation,
        };
        loop {
            // SAFETY: an all-zero accounting record is a valid out-parameter.
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is writable for the size passed and the job handle is open.
            let ok = unsafe {
                QueryInformationJobObject(
                    (self.0).0,
                    JobObjectBasicAccountingInformation,
                    (&raw mut info).cast(),
                    std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            };
            let others = if ok == 0 {
                0
            } else {
                info.ActiveProcesses.saturating_sub(1)
            };
            if others == 0 || std::time::Instant::now() >= deadline {
                return others;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// `JOB_OBJECT_ASSIGN_PROCESS` (winnt.h): the only right joining needs.
const JOB_OBJECT_ASSIGN_PROCESS: u32 = 0x0001;

/// Puts this process into the existing named Job Object `name` (the `ZOOKEEPR_TEST_JOB` hook, E2E.md §2.13): the
/// testkit's kill-on-close job, so closing it ends the daemon and every terminal job nested under it. Called at
/// the start of `core serve`, after the launcher's breakaway and membership check.
pub fn sys_join_job(name: &str) -> io::Result<()> {
    // SAFETY: the name is NUL-terminated; a non-null result is a new handle closed by `Owned`.
    let job = unsafe { OpenJobObjectW(JOB_OBJECT_ASSIGN_PROCESS, 0, wide(OsStr::new(name)).as_ptr()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = Owned(job);
    // SAFETY: both handles are valid; membership outlives the handle (the job lives while its creator holds it).
    if unsafe { AssignProcessToJobObject(job.0, current_process()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Windows needs no list: a directory whose executable runs cannot be renamed, so the collector skips it.
pub fn sys_running_exes() -> Vec<std::path::PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_env_block_carries_the_session_essentials() {
        // The block an autostarted daemon gets: this process's environment plus the instance overrides.
        let block = env_block(&[("ZOOKEEPR_HOME".to_owned(), r"C:\h".to_owned())]);
        assert!(block.ends_with(&[0, 0]), "double-NUL terminated");
        let text = String::from_utf16_lossy(&block);
        let get = |key: &str| {
            text.split('\0')
                .filter_map(|kv| kv.split_once('='))
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value.to_owned())
        };
        for key in ["SystemRoot", "PATH", "USERPROFILE", "TEMP"] {
            let value = get(key).unwrap_or_default();
            assert!(!value.is_empty(), "{key} is missing from the daemon's environment");
            assert_eq!(Some(value), std::env::var(key).ok(), "{key}");
        }
        assert_eq!(get("ZOOKEEPR_HOME").as_deref(), Some(r"C:\h"));
    }
}
