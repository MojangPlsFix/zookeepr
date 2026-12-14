//! Windows helpers shared by `s5-win` and `s5-gui`: process snapshot, job membership, job limits, windows,
//! spawn-into-job (the app's `win_job::spawn_in`), and the zookeepr frame header.
#![allow(dead_code)]

use std::io::{self, Read, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenProcess, OpenThread, PROCESS_QUERY_LIMITED_INFORMATION,
    ResumeThread, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

pub const APP_JOB_LIMITS: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub exe: String,
}

pub fn snapshot() -> Vec<Proc> {
    let mut out = Vec::new();
    // SAFETY: plain call; the handle is owned below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return out;
    }
    // SAFETY: a valid new handle.
    let snap = unsafe { OwnedHandle::from_raw_handle(snap) };
    // SAFETY: zeroed entry with its size set.
    let mut e: PROCESSENTRY32W = unsafe { zeroed() };
    e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: valid snapshot and entry.
    let mut more = unsafe { Process32FirstW(snap.as_raw_handle(), &raw mut e) } != 0;
    while more {
        let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
        out.push(Proc {
            pid: e.th32ProcessID,
            ppid: e.th32ParentProcessID,
            exe: String::from_utf16_lossy(&e.szExeFile[..len]),
        });
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.as_raw_handle(), &raw mut e) } != 0;
    }
    out
}

pub fn name_of(procs: &[Proc], pid: u32) -> String {
    procs.iter().find(|p| p.pid == pid).map_or_else(|| "<gone>".to_owned(), |p| p.exe.clone())
}

/// `pid (exe) <- ppid (exe) <- …`, up to `depth` levels.
pub fn chain(procs: &[Proc], pid: u32, depth: usize) -> String {
    let mut out = Vec::new();
    let mut cur = pid;
    for _ in 0..depth {
        let Some(p) = procs.iter().find(|p| p.pid == cur) else {
            out.push(format!("{cur} (<gone>)"));
            break;
        };
        out.push(format!("{} ({})", p.pid, p.exe));
        if p.ppid == 0 || p.ppid == cur {
            break;
        }
        cur = p.ppid;
    }
    out.join(" <- ")
}

fn open(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: plain call; a non-null result is a new handle.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// `IsProcessInJob(pid, job)`; `job = None` asks "in any job".
pub fn in_job(pid: u32, job: Option<&OwnedHandle>) -> io::Result<bool> {
    let p = open(pid)?;
    let mut r = 0;
    let j: HANDLE = job.map_or(null_mut(), |j| j.as_raw_handle());
    // SAFETY: valid handles and a writable BOOL.
    if unsafe { IsProcessInJob(p.as_raw_handle(), j, &raw mut r) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(r != 0)
}

pub fn yn(r: io::Result<bool>) -> String {
    match r {
        Ok(true) => "yes".to_owned(),
        Ok(false) => "no".to_owned(),
        Err(e) => format!("err({e})"),
    }
}

/// The limit flags of `job`, or of the caller's own job with `None`.
pub fn job_limits(job: Option<&OwnedHandle>) -> io::Result<u32> {
    // SAFETY: zeroed out-param of the given size.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    let j: HANDLE = job.map_or(null_mut(), |j| j.as_raw_handle());
    // SAFETY: a valid (or null = own) job handle and a writable struct.
    let ok = unsafe {
        QueryInformationJobObject(
            j,
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.BasicLimitInformation.LimitFlags)
}

pub fn decode_limits(flags: u32) -> String {
    const NAMES: [(u32, &str); 8] = [
        (0x0000_2000, "KILL_ON_JOB_CLOSE"),
        (0x0000_0800, "BREAKAWAY_OK"),
        (0x0000_1000, "SILENT_BREAKAWAY_OK"),
        (0x0000_0400, "DIE_ON_UNHANDLED_EXCEPTION"),
        (0x0000_0008, "ACTIVE_PROCESS"),
        (0x0000_0100, "PROCESS_MEMORY"),
        (0x0000_0200, "JOB_MEMORY"),
        (0x0000_0004, "PRIORITY_CLASS"),
    ];
    let mut names: Vec<&str> = NAMES.iter().filter(|(b, _)| flags & b != 0).map(|(_, n)| *n).collect();
    if names.is_empty() {
        names.push("none");
    }
    format!("0x{flags:08x} [{}]", names.join("|"))
}

/// Process ids in `job`.
pub fn job_members(job: &OwnedHandle) -> io::Result<Vec<u32>> {
    // JOBOBJECT_BASIC_PROCESS_ID_LIST with room for 256 ids.
    let mut buf = vec![0usize; 2 + 256];
    // SAFETY: a valid job handle and a writable buffer of the given size.
    let ok = unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicProcessIdList,
            buf.as_mut_ptr().cast(),
            (buf.len() * size_of::<usize>()) as u32,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the buffer starts with a JOBOBJECT_BASIC_PROCESS_ID_LIST header.
    let head = unsafe { &*(buf.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>()) };
    let n = head.NumberOfProcessIdsInList as usize;
    Ok(buf[2..2 + n].iter().map(|&p| p as u32).collect())
}

pub fn app_job() -> io::Result<OwnedHandle> {
    job_with(APP_JOB_LIMITS)
}

/// A new job with `flags` as its limits.
pub fn job_with(flags: u32) -> io::Result<OwnedHandle> {
    // SAFETY: unnamed, default security.
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new handle owned here.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    // SAFETY: zeroed limits are valid.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    limits.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: valid struct of the given size.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

/// The app's `win_job::spawn_in`: no window, suspended, into `job`, resumed.
pub fn spawn_in(job: &OwnedHandle, command: &mut Command) -> io::Result<Child> {
    let mut child = command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn()?;
    // SAFETY: valid handles; the child has not run.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        let e = io::Error::last_os_error();
        let _ = child.kill();
        return Err(e);
    }
    resume(child.id())?;
    Ok(child)
}

fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: plain call.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: new handle.
    let snap = unsafe { OwnedHandle::from_raw_handle(snap) };
    // SAFETY: zeroed with size.
    let mut e: THREADENTRY32 = unsafe { zeroed() };
    e.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: valid.
    let mut more = unsafe { Thread32First(snap.as_raw_handle(), &raw mut e) } != 0;
    while more {
        if e.th32OwnerProcessID == pid {
            // SAFETY: plain call.
            let t = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, e.th32ThreadID) };
            if t.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: new handle.
            let t = unsafe { OwnedHandle::from_raw_handle(t) };
            // SAFETY: valid thread handle.
            if unsafe { ResumeThread(t.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            return Ok(());
        }
        // SAFETY: valid.
        more = unsafe { Thread32Next(snap.as_raw_handle(), &raw mut e) } != 0;
    }
    Err(io::Error::other(format!("no thread of {pid}")))
}

/// Top-level windows of `pids`: (hwnd, pid, class, visible).
pub fn windows_of(pids: &[u32]) -> Vec<(isize, u32, String, bool)> {
    struct Ctx<'a> {
        pids: &'a [u32],
        out: Vec<(isize, u32, String, bool)>,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> i32 {
        // SAFETY: `l` is the `Ctx` passed below, alive for the whole enumeration.
        let ctx = unsafe { &mut *(l as *mut Ctx<'_>) };
        let mut pid = 0;
        // SAFETY: valid window handle from the enumeration.
        unsafe { GetWindowThreadProcessId(h, &raw mut pid) };
        if ctx.pids.contains(&pid) {
            let mut class = [0u16; 128];
            // SAFETY: writable buffer of the given length.
            let n = unsafe { GetClassNameW(h, class.as_mut_ptr(), class.len() as i32) };
            // SAFETY: valid window.
            let vis = unsafe { IsWindowVisible(h) } != 0;
            ctx.out.push((h as isize, pid, String::from_utf16_lossy(&class[..n.max(0) as usize]), vis));
        }
        1
    }
    let mut ctx = Ctx { pids, out: Vec::new() };
    // SAFETY: the callback only touches `ctx`, which outlives the call.
    unsafe { EnumWindows(Some(cb), (&raw mut ctx) as LPARAM) };
    ctx.out
}

pub fn close_window(hwnd: isize) -> bool {
    // SAFETY: posting WM_CLOSE to a window handle is harmless if it is gone.
    unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0 as WPARAM, 0) != 0 }
}

/// `pid` plus its direct children: a console window is reported for the console host or for its first client.
pub fn console_family(procs: &[Proc], pid: u32) -> Vec<u32> {
    let mut v = vec![pid];
    v.extend(procs.iter().filter(|p| p.ppid == pid).map(|p| p.pid));
    v
}

// ---- frames -------------------------------------------------------------------------------------------------

pub fn write_msg(w: &mut impl Write, json: &str) -> io::Result<()> {
    let mut head = [0u8; 9];
    head[4] = 0; // kind MSG
    head[5..9].copy_from_slice(&(json.len() as u32).to_le_bytes());
    w.write_all(&head)?;
    w.write_all(json.as_bytes())?;
    w.flush()
}

/// One frame: (stream, kind, payload).
pub fn read_frame(r: &mut impl Read) -> io::Result<(u32, u8, Vec<u8>)> {
    let mut head = [0u8; 9];
    r.read_exact(&mut head)?;
    let stream = u32::from_le_bytes(head[0..4].try_into().unwrap_or_default());
    let len = u32::from_le_bytes(head[5..9].try_into().unwrap_or_default()) as usize;
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok((stream, head[4], body))
}

pub const HELLO: &str = r#"{"hello":{"proto":1,"client":"app","build":"0.1.0+s5spike"}}"#;
