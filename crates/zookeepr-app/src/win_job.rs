//! Windows app-side job hygiene (M1.T13, D10, RA-F3).
//!
//! - The bridge job: one Job Object per app process, `KILL_ON_JOB_CLOSE | BREAKAWAY_OK`. It holds only the
//!   `zookeepr core connect` bridges and disposable helpers the app starts, so they die with the app (its handle
//!   closes when the process ends, however it ends). Persistent children (the daemon, the WSL keeper) are started
//!   by `zookeepr::ipc` with `CREATE_BREAKAWAY_FROM_JOB`, which `BREAKAWAY_OK` allows (M1.D5).
//! - [`no_window`]: the one place every non-PTY child gets `CREATE_NO_WINDOW`, so no console window flashes up.
//!   Never combined with `DETACHED_PROCESS`, which makes Windows ignore it.
//!
//! [`spawn`] starts a child suspended, puts it in the bridge job and only then lets it run, so nothing it starts
//! can escape the job by racing the assignment.
#![allow(unsafe_code)]

use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::sync::LazyLock;

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenProcess, OpenProcessToken, OpenThread,
    PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

/// The logon session this process runs in: a number that no two logons since the boot share.
pub fn logon_session() -> io::Result<u64> {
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

/// Whether Windows shuts down or logs the user out.
pub fn session_ends() -> bool {
    // SAFETY: takes a number and only reads.
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// The limits of the bridge job.
pub const BRIDGE_LIMITS: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;

/// Sets `CREATE_NO_WINDOW` (and nothing else) as `command`'s creation flags.
pub fn no_window(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW)
}

/// The app's bridge job, created on first use; open until the process ends.
static BRIDGE: LazyLock<Result<OwnedHandle, String>> =
    LazyLock::new(|| bridge_job().map_err(|error| format!("cannot create the bridge job: {error}")));

/// A new Job Object with [`BRIDGE_LIMITS`].
pub fn bridge_job() -> io::Result<OwnedHandle> {
    job(BRIDGE_LIMITS, 0)
}

/// A new Job Object whose processes have `memory` bytes each and end when it is closed.
pub fn limited_job(memory: usize) -> io::Result<OwnedHandle> {
    job(
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        memory,
    )
}

fn job(flags: u32, memory: usize) -> io::Result<OwnedHandle> {
    // SAFETY: no name and default security; a non-null result is a new handle owned only here.
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid (no limits).
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    limits.BasicLimitInformation.LimitFlags = flags;
    limits.ProcessMemoryLimit = memory;
    // SAFETY: `limits` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given size.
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

/// The limit flags of `job` (`QueryInformationJobObject`).
pub fn limits(job: &OwnedHandle) -> io::Result<u32> {
    // SAFETY: an all-zero struct is a valid out-parameter of the given size.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    // SAFETY: a valid job handle and a writable struct of the given size.
    let ok = unsafe {
        QueryInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.BasicLimitInformation.LimitFlags)
}

/// Whether process `pid` runs in `job`.
pub fn contains(job: &OwnedHandle, pid: u32) -> io::Result<bool> {
    // SAFETY: plain call; a non-null result is a new handle owned below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut result = 0;
    // SAFETY: valid handles and a writable BOOL.
    if unsafe { IsProcessInJob(process.as_raw_handle(), job.as_raw_handle(), &raw mut result) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result != 0)
}

/// The app's bridge job, created on first use.
pub fn bridge() -> io::Result<&'static OwnedHandle> {
    BRIDGE.as_ref().map_err(|error| io::Error::other(error.clone()))
}

/// Starts `command` with no window in the app's bridge job (a bridge or a disposable helper). Every `core connect`
/// bridge and the `app.activate` helper start here (`conn::Launch::start`).
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    spawn_in(bridge()?, command)
}

/// Starts `command` with no window, suspended; puts it in `job`; then resumes it. A child that cannot join is
/// killed and the start fails.
pub fn spawn_in(job: &OwnedHandle, command: &mut Command) -> io::Result<Child> {
    let mut child = command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn()?;
    // SAFETY: both handles are valid; the child has not run yet.
    let joined = if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        resume(child.id())
    };
    if let Err(error) = joined {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

/// Resumes the only thread of the suspended new process `pid` (std does not hand out its thread handle).
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: plain call; the snapshot handle is owned below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid new handle owned only here.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: an all-zero THREADENTRY32 is valid once its size is set.
    let mut entry: THREADENTRY32 = unsafe { zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `entry` is writable with its size set.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            return resume_thread(entry.th32ThreadID);
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("no thread of process {pid}"),
    ))
}

fn resume_thread(tid: u32) -> io::Result<()> {
    // SAFETY: plain call; a non-null result is a new handle owned below.
    let thread: HANDLE = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, tid) };
    if thread.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
    // SAFETY: a valid thread handle with THREAD_SUSPEND_RESUME access.
    if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    fn in_job(job: &OwnedHandle, child: &Child) -> bool {
        contains(job, child.id()).unwrap()
    }

    fn ping(seconds: u32) -> Command {
        let mut command = Command::new("ping");
        command
            .args(["-n", &seconds.to_string(), "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    #[test]
    fn the_logon_session_stays_the_same() {
        let id = logon_session().unwrap();
        assert_ne!(id, 0);
        assert_eq!(logon_session().unwrap(), id);
        assert!(!session_ends());
    }

    #[test]
    fn the_bridge_job_kills_on_close_and_allows_breakaway() {
        let job = bridge_job().unwrap();
        assert_eq!(limits(&job).unwrap(), BRIDGE_LIMITS);
    }

    #[test]
    fn a_child_runs_in_the_job_and_dies_when_it_closes() {
        let job = bridge_job().unwrap();
        let mut child = spawn_in(&job, &mut ping(60)).unwrap();
        assert!(in_job(&job, &child));
        assert!(child.try_wait().unwrap().is_none(), "resumed and running");
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the job's close did not kill the child");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_resumed_helper_finishes_with_its_exit_code() {
        let mut child = spawn(Command::new("cmd").args(["/c", "exit 7"]).stdout(Stdio::null())).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(7));
    }
}
