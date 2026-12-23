//! The processes of one program run outside a terminal (`crate::exec::tree`): a kill-on-close Job Object, nested in the
//! daemon's own one.
#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Child;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};

pub struct ProcessTree(HANDLE);

/// The tree of `child`, just started. What it starts from now on belongs to it; a program needs far longer than this
/// call to start its first child.
pub fn sys_process_tree(child: &Child) -> io::Result<ProcessTree> {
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
    // SAFETY: the job handle is open and `child` keeps its process handle open for the call.
    if set == 0 || unsafe { AssignProcessToJobObject(tree.0, child.as_raw_handle() as HANDLE) } == 0 {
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
