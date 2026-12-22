//! Named test jobs (the `ZOOKEEPR_TEST_JOB` hook, E2E.md §2.13): create one, and check a process's membership.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::io;
use std::mem::size_of;
use std::os::windows::io::OwnedHandle;
use std::ptr::null;

use super::{owned, raw, wide};

/// A new kill-on-close Job Object named `name`: closing the handle ends everything in it.
pub fn kill_on_close_job(name: &str) -> io::Result<OwnedHandle> {
    use windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    job(Some(name), JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
}

/// A new unnamed Job Object that allows breakaway, the one nextest runs each test in. A process started with
/// `CREATE_BREAKAWAY_FROM_JOB` from inside it leaves it and every enclosing job up to the first that forbids
/// breakaway, so a test run outside nextest joins one (with [`assign_current`]) to start persistent cores the way it
/// does under nextest, also below a launcher job without breakaway (a CI runner step's).
pub fn breakaway_ok_job() -> io::Result<OwnedHandle> {
    use windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    job(None, JOB_OBJECT_LIMIT_BREAKAWAY_OK)
}

/// A new unnamed Job Object that kills its members on close and allows breakaway: the job `zookeepr-app` puts its
/// bridges in, for a test that plays the launcher (AC-CORE-30).
pub fn app_job() -> io::Result<OwnedHandle> {
    use windows_sys::Win32::System::JobObjects::{JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};
    job(None, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK)
}

/// A new Job Object, named `name` when given, with the limit flags `flags`.
fn job(name: Option<&str>, flags: u32) -> io::Result<OwnedHandle> {
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    let name = name.map(|n| wide(OsStr::new(n)));
    // SAFETY: a NUL-terminated name or null (unnamed), and default security.
    let job = owned(unsafe { CreateJobObjectW(null(), name.as_ref().map_or(null(), |n| n.as_ptr())) })
        .ok_or_else(io::Error::last_os_error)?;
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid (no limits).
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: `limits` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given size.
    let set = unsafe {
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

/// Whether `process` (a process handle, e.g. a `std::process::Child`) is in `job`.
pub fn in_job(process: &impl std::os::windows::io::AsRawHandle, job: &OwnedHandle) -> io::Result<bool> {
    use windows_sys::Win32::System::JobObjects::IsProcessInJob;
    let mut member = 0;
    // SAFETY: valid process and job handles and a writable BOOL.
    if unsafe { IsProcessInJob(process.as_raw_handle(), raw(job), &raw mut member) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(member != 0)
}

/// Puts the calling process in `job`; the processes it starts from then on are born in it (E2E-13 f: an outer
/// launcher job above the app). With `KILL_ON_JOB_CLOSE` the job ends with this process.
pub fn assign_current(job: &OwnedHandle) -> io::Result<()> {
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a valid job handle and the current-process pseudo handle.
    if unsafe { AssignProcessToJobObject(raw(job), GetCurrentProcess()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Whether process `pid` is in `job`; `None` when it cannot be opened (gone).
pub fn pid_in_job(pid: u32, job: &OwnedHandle) -> Option<bool> {
    use windows_sys::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
    let process = super::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    in_job(&process, job).ok()
}
