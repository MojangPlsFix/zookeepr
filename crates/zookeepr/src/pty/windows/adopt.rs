//! Keeps what a packaged app starts in its terminal's job. The desktop app runtime starts a packaged app's
//! children (those of pwsh from the Store) outside every job, even one that forbids breakaway, so neither a tab
//! close nor the daemon's end would reach them. A warden thread puts them back ([`win_plan::strays`]) every
//! [`ADOPT_EVERY`], and a kill does once more before it closes the console. The warden looks after the terminals
//! whose program is packaged and runs only while one of them lives ([`win_plan::Warden`]); a packaged program a
//! plain shell starts gets the kill's pass only.

use std::mem::size_of;
use std::os::windows::io::OwnedHandle;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, GetLastError};
use windows_sys::Win32::Storage::Packaging::Appx::GetPackageFullName;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, JobObjectBasicProcessIdList, OpenJobObjectW, QueryInformationJobObject,
};
use windows_sys::Win32::System::Threading::{PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

use super::foreground::{created, open, proc_info, processes};
use super::{Shared, THREAD_STACK, raw, win_plan};

/// How long a packaged app's child may run outside its terminal's job: a daemon that dies within it leaves the
/// child behind.
const ADOPT_EVERY: Duration = Duration::from_millis(250);

/// `JOB_OBJECT_QUERY` (winnt.h).
const JOB_OBJECT_QUERY: u32 = 0x4;

/// Most processes of a job looked at.
const JOB_MEMBERS: usize = 64;

static WARDEN: Mutex<win_plan::Warden<Weak<Shared>>> = Mutex::new(win_plan::Warden::new());

fn warden() -> MutexGuard<'static, win_plan::Warden<Weak<Shared>>> {
    WARDEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks after `shared`'s job until the terminal is gone, if its program is packaged.
pub(super) fn watch(shared: &Arc<Shared>) {
    let packaged = is_packaged(shared.pid);
    let mut warden = warden();
    if !warden.watch(Arc::downgrade(shared), packaged) {
        return;
    }
    if let Err(error) = thread::Builder::new()
        .name("pty-adopt".into())
        .stack_size(THREAD_STACK)
        .spawn(rounds)
    {
        tracing::warn!(%error, "no thread to keep packaged apps' children in their terminals' jobs");
        // Nothing runs: the next packaged terminal tries again.
        let _ = warden.round(|_| None::<()>);
    }
}

/// The warden thread, until no packaged terminal is left.
fn rounds() {
    loop {
        thread::sleep(ADOPT_EVERY);
        let Some(live) = warden().round(Weak::upgrade) else {
            return;
        };
        let mut all = None;
        for shared in &live {
            adopt(shared, &mut all);
        }
    }
}

/// Puts the strays of `shared`'s job into it. `all` is the process snapshot, taken on first need and shared by
/// the jobs of one round.
pub(super) fn adopt(shared: &Shared, all: &mut Option<Vec<(u32, u32)>>) {
    let started = |pid| proc_info(pid).map(|info| info.started);
    let members = members(&shared.job);
    let mut adopted = shared.adopted.lock().unwrap_or_else(PoisonError::into_inner);
    win_plan::keep_adopted(&mut adopted, &members, started);
    let mut roots: Vec<(u32, u64)> = members
        .iter()
        .filter(|&&pid| is_packaged(pid))
        .filter_map(|&pid| started(pid).map(|at| (pid, at)))
        .collect();
    roots.extend_from_slice(&adopted);
    if roots.is_empty() {
        return;
    }
    let all = all.get_or_insert_with(processes);
    for (pid, at) in win_plan::strays(&roots, &members, all, started) {
        // The start time is checked on the handle that joins the job: a pid reused since cannot slip in.
        let joined = open(
            pid,
            PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
        )
        .and_then(|process| {
            if created(&process) != Some(at) {
                return Err(std::io::Error::other("the pid was reused"));
            }
            // SAFETY: both handles are open.
            super::check(unsafe { AssignProcessToJobObject(raw(&shared.job), raw(&process)) })
        });
        match joined {
            Ok(()) => adopted.push((pid, at)),
            Err(error) => tracing::debug!(pid, %error, "a packaged app's child stays outside its terminal's job"),
        }
    }
}

/// The pids in the job of the terminal whose program is `pid`, started at `started`; none for a terminal of a holder that
/// gave it no name (alpha 5).
pub(super) fn job_members(pid: u32, started: u64) -> Vec<u32> {
    let name = super::job_name(pid, started);
    // SAFETY: a NUL-terminated name; a non-null result is a new handle owned only here.
    let job = unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, name.as_ptr()) };
    if job.is_null() {
        return Vec::new();
    }
    // SAFETY: as above.
    members(&unsafe { super::owned(job) })
}

/// The pids in `job`, as far as the first [`JOB_MEMBERS`] go.
fn members(job: &OwnedHandle) -> Vec<u32> {
    #[repr(C)]
    struct Ids {
        assigned: u32,
        listed: u32,
        ids: [usize; JOB_MEMBERS],
    }
    let mut list = Ids {
        assigned: 0,
        listed: 0,
        ids: [0; JOB_MEMBERS],
    };
    // SAFETY: `list` is a JOBOBJECT_BASIC_PROCESS_ID_LIST with room for JOB_MEMBERS ids, of the given size.
    let ok = unsafe {
        QueryInformationJobObject(
            raw(job),
            JobObjectBasicProcessIdList,
            (&raw mut list).cast(),
            size_of::<Ids>() as u32,
            null_mut(),
        )
    };
    // SAFETY: reading this thread's last error.
    if ok == 0 && unsafe { GetLastError() } != ERROR_MORE_DATA {
        return Vec::new();
    }
    let listed = (list.listed as usize).min(JOB_MEMBERS);
    list.ids[..listed]
        .iter()
        .filter_map(|&pid| u32::try_from(pid).ok())
        .collect()
}

/// Whether `pid` runs with a package identity (an MSIX app).
fn is_packaged(pid: u32) -> bool {
    let Ok(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return false;
    };
    let mut len = 0u32;
    // SAFETY: a length query: no buffer is written. A process without a package gives APPMODEL_ERROR_NO_PACKAGE.
    unsafe { GetPackageFullName(raw(&process), &raw mut len, null_mut()) == ERROR_INSUFFICIENT_BUFFER }
}
