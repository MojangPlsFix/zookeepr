//! The processes of one program run outside a terminal (`crate::exec::tree`): a kill-on-close Job Object, nested in the
//! daemon's own one. The program starts suspended and runs only once it is in the job, as the app's `win_job.rs` does
//! it, so nothing it starts can escape.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
};

pub struct ProcessTree(HANDLE);

/// A tree's job ends with this process, whatever ends it, so nothing of it is ever left running.
pub const OUTLIVES: bool = false;

/// Not needed here ([`OUTLIVES`]).
pub fn sys_gated(_argv: &[String]) -> Option<Vec<String>> {
    None
}

/// See [`sys_gated`].
pub fn sys_session_runs(_leader: (u32, u64)) -> bool {
    false
}

/// See [`sys_gated`].
pub fn sys_end_session(_leader: (u32, u64)) -> bool {
    true
}

/// Starts `command` without a window in a job of its own: its tree. One that cannot be put there never runs.
pub fn sys_spawn_tree(command: &mut Command) -> io::Result<(Child, ProcessTree)> {
    let (mut child, tree) = suspended(command)?;
    if let Err(err) = resume(child.id()) {
        tree.end();
        let _ = child.wait();
        return Err(err);
    }
    Ok((child, tree))
}

/// `command`'s process in its job, its first instruction still to come.
fn suspended(command: &mut Command) -> io::Result<(Child, ProcessTree)> {
    let tree = new_job()?;
    let mut child = command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn()?;
    // SAFETY: the job handle is open and `child` keeps its process handle open for the call.
    if unsafe { AssignProcessToJobObject(tree.0, child.as_raw_handle() as HANDLE) } == 0 {
        let err = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(err);
    }
    Ok((child, tree))
}

/// Lets the suspended new process `pid` run: its only thread (std does not hand out that handle).
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: plain call; the snapshot handle is owned below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid new handle owned only here.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: an all-zero THREADENTRY32 is valid once its size is set.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    // SAFETY: `entry` is writable with its size set.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more && entry.th32OwnerProcessID != pid {
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    if !more {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no thread of process {pid}"),
        ));
    }
    // SAFETY: plain call; a non-null result is a new handle owned below.
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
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

/// An empty kill-on-close job.
fn new_job() -> io::Result<ProcessTree> {
    // SAFETY: no name and default security; a non-null result is a new handle, closed by `ProcessTree`'s drop.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    let tree = ProcessTree(job);
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is valid (no limits).
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: `limits` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the given size and the job handle is open.
    let set = unsafe {
        SetInformationJobObject(
            tree.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(tree)
}

impl ProcessTree {
    /// Whether the program itself ended.
    pub fn exited(&self, child: &mut Child) -> io::Result<bool> {
        Ok(child.try_wait()?.is_some())
    }

    /// Ends every process of the job.
    pub fn end(&self) {
        // SAFETY: the job handle is open.
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's own and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Whether `file` is this user's to replace: it lies under one of the user's own folders `own` (both canonical).
pub fn sys_is_own(file: &Path, own: &[PathBuf]) -> bool {
    own.iter().any(|root| file.starts_with(root))
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::JobObjects::IsProcessInJob;

    use super::*;

    fn cmd(script: &str) -> Command {
        let mut command = Command::new("cmd");
        command.args(["/d", "/c", script]).stdin(Stdio::null());
        command.stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    fn holds(tree: &ProcessTree, process: HANDLE) -> bool {
        let mut result = 0;
        // SAFETY: open handles and a writable BOOL.
        assert_ne!(unsafe { IsProcessInJob(process, tree.0, &raw mut result) }, 0);
        result != 0
    }

    /// An updater's first child must not start before the updater is in the job, or it would outlive the update.
    #[test]
    fn a_program_runs_only_once_it_is_in_its_job() {
        let (mut child, tree) = suspended(&mut cmd("exit 7")).unwrap();
        assert!(holds(&tree, child.as_raw_handle() as HANDLE));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!tree.exited(&mut child).unwrap(), "it ran before it was let go");
        resume(child.id()).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(7));
    }

    /// What a launcher that exits at once left behind ends with the tree.
    #[test]
    fn what_a_program_started_ends_with_its_tree() {
        let mut launcher = cmd("start /b ping -n 60 127.0.0.1 & exit 0");
        let (mut child, tree) = sys_spawn_tree(launcher.stdout(Stdio::piped())).unwrap();
        let mut pipe = child.stdout.take().unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(0));
        let ended = Instant::now();
        tree.end();
        // `ping` holds the pipe until it ends.
        std::io::copy(&mut pipe, &mut std::io::sink()).unwrap();
        assert!(ended.elapsed() < Duration::from_secs(30), "it ran on");
    }
}
