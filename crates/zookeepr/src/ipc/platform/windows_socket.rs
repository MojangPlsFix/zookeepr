//! Windows: one connected `AF_UNIX` socket, whose readers always learn that the connection is over.
#![allow(unsafe_code)]

use std::cell::OnceCell;
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use uds_windows::UnixStream;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, HANDLE};
use windows_sys::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::CreateEventW;

/// One connected socket. Its clones share the one Winsock handle (no `WSADuplicateSocket`), so [`Stream::shut_down`] can
/// cancel what a reader or writer thread is blocked in on it.
#[derive(Debug, Clone)]
pub struct Stream(Arc<Socket>);

#[derive(Debug)]
struct Socket {
    stream: UnixStream,
    /// This side shut it down.
    over: AtomicBool,
}

/// Asks the socket driver to wait for an event of a socket, as `WSAPoll` does (and libuv and mio).
const IOCTL_AFD_POLL: u32 = 0x0001_2024;
/// Input, the peer's shutdown, its close, and the local close.
const AFD_EVENTS: u32 = 0x01 | 0x08 | 0x10 | 0x20;

#[repr(C)]
struct AfdPoll {
    timeout: i64,
    count: u32,
    exclusive: u32,
    handle: HANDLE,
    events: u32,
    status: i32,
}

impl Stream {
    pub(super) fn new(stream: UnixStream) -> Stream {
        Stream(Arc::new(Socket {
            stream,
            over: AtomicBool::new(false),
        }))
    }

    /// Two connected ends, as `std`'s has them on Unix.
    #[cfg(test)]
    pub fn pair() -> io::Result<(Stream, Stream)> {
        UnixStream::pair().map(|(a, b)| (Stream::new(a), Stream::new(b)))
    }

    /// Shuts both directions down, then cancels whatever is pending on the socket: unlike Linux, Winsock's `shutdown` does
    /// not wake a thread blocked in a read on it, which then waited for the peer to hang up (a 2 s drain with idle
    /// clients). The cancelled call fails, which the reader and writer treat as the end.
    pub(super) fn shut_down(&self) -> io::Result<()> {
        self.0.over.store(true, Ordering::SeqCst);
        let shut = self.0.stream.shutdown(std::net::Shutdown::Both);
        // SAFETY: the socket handle is open while `self` lives; a NULL OVERLAPPED cancels all its pending I/O, from any
        // thread. Nothing pending (ERROR_NOT_FOUND) is fine.
        unsafe { CancelIoEx(self.handle(), std::ptr::null()) };
        shut
    }

    fn handle(&self) -> HANDLE {
        self.0.stream.as_raw_socket() as HANDLE
    }

    /// Waits until a `recv` returns at once: there is input, or the connection is over. A `recv` that waits by itself can
    /// miss the end: when the peer shuts down or closes just as it begins to wait, Windows sometimes never completes it,
    /// though the socket knows (`WSAPoll` says hung up, a second `recv` returns 0). Measured on a busy Windows 11: 1 of 100
    /// shutdowns, 1 of 1,000 closes. `WSAPoll` misses none, but nothing wakes it when this side shuts down.
    fn await_input(&self) -> io::Result<()> {
        let mut poll = AfdPoll {
            timeout: i64::MAX,
            count: 1,
            exclusive: 0,
            handle: self.handle(),
            events: AFD_EVENTS,
            status: 0,
        };
        let mut op = OVERLAPPED {
            hEvent: done_event()?,
            ..OVERLAPPED::default()
        };
        let size = size_of::<AfdPoll>() as u32;
        let entry = (&raw mut poll).cast();
        // SAFETY: `poll` and `op` live until the wait below is over.
        let started = unsafe {
            DeviceIoControl(
                self.handle(),
                IOCTL_AFD_POLL,
                entry,
                size,
                entry,
                size,
                std::ptr::null_mut(),
                &raw mut op,
            )
        };
        if started == 0 && io::Error::last_os_error().raw_os_error() != Some(ERROR_IO_PENDING.cast_signed()) {
            // It cannot be asked: `recv` waits by itself.
            return Ok(());
        }
        // A shutdown of this side from before the wait began had nothing to cancel.
        if self.0.over.load(Ordering::SeqCst) {
            // SAFETY: cancels this wait alone, if it is still under way.
            unsafe { CancelIoEx(self.handle(), &raw const op) };
        }
        let mut bytes = 0;
        // SAFETY: `op` was started above on this handle; returns once it is over. How it ended, `recv` says.
        unsafe { GetOverlappedResult(self.handle(), &raw const op, &raw mut bytes, 1) };
        Ok(())
    }
}

/// This thread's event, which says that its wait is over.
struct Done(HANDLE);

impl Drop for Done {
    fn drop(&mut self) {
        // SAFETY: closed only here, and no wait of this thread is under way any more.
        unsafe { CloseHandle(self.0) };
    }
}

fn done_event() -> io::Result<HANDLE> {
    thread_local! {
        static DONE: OnceCell<Done> = const { OnceCell::new() };
    }
    DONE.with(|done| {
        if let Some(event) = done.get() {
            return Ok(event.0);
        }
        // SAFETY: unnamed, reset by hand, with no security attributes.
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(done.get_or_init(|| Done(event)).0)
    })
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.await_input()?;
        (&self.0.stream).read(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.0.stream).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.0.stream).flush()
    }
}
