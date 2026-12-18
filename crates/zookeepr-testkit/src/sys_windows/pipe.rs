//! Named pipes for tests: an outbound byte pipe server and its accept.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::fs::File;
use std::io;

use windows_sys::Win32::Foundation::ERROR_PIPE_CONNECTED;
use windows_sys::Win32::Storage::FileSystem::{PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use super::{owned, wide};

/// A new listening instance of the outbound byte pipe `name` (`\\.\pipe\…`): clients open it for reading.
pub fn pipe_instance(name: &str) -> io::Result<File> {
    create(name, PIPE_ACCESS_OUTBOUND)
}

/// A new listening instance of the inbound byte pipe `name`: clients open it for writing (the fake harness's
/// control channel).
pub fn pipe_inbound(name: &str) -> io::Result<File> {
    create(name, PIPE_ACCESS_INBOUND)
}

fn create(name: &str, access: u32) -> io::Result<File> {
    // SAFETY: the name is NUL-terminated; default security; the handle is owned below.
    let handle = unsafe {
        CreateNamedPipeW(
            wide(OsStr::new(name)).as_ptr(),
            access,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            std::ptr::null(),
        )
    };
    owned(handle).map(File::from).ok_or_else(io::Error::last_os_error)
}

/// Blocks until a client opened the pipe instance `pipe` (or already had).
pub fn pipe_accept(pipe: &File) -> io::Result<()> {
    let handle = std::os::windows::io::AsRawHandle::as_raw_handle(pipe);
    // SAFETY: a pipe server handle, used synchronously (no OVERLAPPED).
    if unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) } != 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
        Ok(())
    } else {
        Err(err)
    }
}
