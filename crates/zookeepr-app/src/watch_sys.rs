//! Tells when something in a folder changes (AC-CONFIG-04): inotify on Linux, change notifications on Windows. A
//! thread sleeps in the kernel until then, so an idle app is never woken (D15). What a change means is decided by its
//! receiver (`ui/config_watch.rs`, `vm::config::should_reload`).

#![cfg_attr(windows, allow(unsafe_code))]

use std::io;
use std::path::PathBuf;

/// Watches folders until it is dropped.
pub struct Watch(#[allow(dead_code)] sys::Watch);

impl Watch {
    /// Calls `changed`, on the watch's thread, after files in `dirs` were written, made, renamed or removed. A folder
    /// that cannot be watched is left out; an error when none can.
    pub fn start(dirs: &[PathBuf], changed: impl Fn() + Send + 'static) -> io::Result<Watch> {
        sys::Watch::start(dirs, changed).map(Watch)
    }
}

#[cfg(not(windows))]
mod sys {
    use std::io;
    use std::mem::MaybeUninit;
    use std::path::PathBuf;
    use std::sync::Arc;

    use rustix::fd::OwnedFd;
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags};

    /// Room for a burst of events; more of them are read in the next round.
    const BUFFER: usize = 4096;

    pub struct Watch {
        fd: Arc<OwnedFd>,
        watches: Vec<i32>,
    }

    impl Watch {
        pub fn start(dirs: &[PathBuf], changed: impl Fn() + Send + 'static) -> io::Result<Watch> {
            let fd = Arc::new(inotify::init(CreateFlags::CLOEXEC)?);
            let flags = WatchFlags::MODIFY
                | WatchFlags::CLOSE_WRITE
                | WatchFlags::CREATE
                | WatchFlags::DELETE
                | WatchFlags::MOVE
                | WatchFlags::ONLYDIR;
            let mut watches = Vec::new();
            let mut error = io::Error::from(io::ErrorKind::NotFound);
            for dir in dirs {
                match inotify::add_watch(&fd, dir, flags) {
                    // Two paths to one folder share a watch.
                    Ok(watch) if watches.contains(&watch) => {}
                    Ok(watch) => watches.push(watch),
                    Err(e) => error = e.into(),
                }
            }
            if watches.is_empty() {
                return Err(error);
            }
            let (events, mut live) = (fd.clone(), watches.len());
            std::thread::Builder::new().name("config-watch".into()).spawn(move || {
                let mut buffer = [MaybeUninit::uninit(); BUFFER];
                let mut reader = Reader::new(&*events, &mut buffer);
                // A removed folder, and the drop below, end their watch with `IGNORED`.
                while live > 0 {
                    match reader.next() {
                        Ok(event) if event.events().contains(ReadFlags::IGNORED) => live -= 1,
                        Ok(_) => {}
                        Err(rustix::io::Errno::INTR) => continue,
                        Err(e) => {
                            tracing::warn!("watching config.toml ended: {e}");
                            return;
                        }
                    }
                    if reader.is_buffer_empty() {
                        changed();
                    }
                }
            })?;
            Ok(Watch { fd, watches })
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            for watch in &self.watches {
                // Fails for a folder that is gone, whose watch ended with it.
                let _ = inotify::remove_watch(&self.fd, *watch);
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::io;
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use std::path::{Path, PathBuf};
    use std::ptr::null;
    use std::sync::Arc;

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};

    /// One wait takes 64 handles, the stop event among them.
    const MOST_FOLDERS: usize = 63;

    /// A folder's change notification.
    struct Notification(HANDLE);

    // SAFETY: the handle is a process-wide kernel object, used and closed only through its one owner.
    unsafe impl Send for Notification {}

    impl Notification {
        fn open(dir: &Path) -> io::Result<Notification> {
            let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
            // SAFETY: `wide` is a NUL-terminated path that outlives the call.
            let handle = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 0, filter) };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(Notification(handle))
        }

        /// Arms the next notification.
        fn again(&self) -> bool {
            // SAFETY: the handle is open until `self` drops.
            unsafe { FindNextChangeNotification(self.0) != 0 }
        }
    }

    impl Drop for Notification {
        fn drop(&mut self) {
            // SAFETY: the handle came from `FindFirstChangeNotificationW` and is closed once, here.
            unsafe { FindCloseChangeNotification(self.0) };
        }
    }

    pub struct Watch {
        stop: Arc<OwnedHandle>,
    }

    impl Watch {
        pub fn start(dirs: &[PathBuf], changed: impl Fn() + Send + 'static) -> io::Result<Watch> {
            let mut folders = Vec::new();
            let mut error = io::Error::from(io::ErrorKind::NotFound);
            // The rest are applied on a focus.
            for dir in dirs.iter().take(MOST_FOLDERS) {
                match Notification::open(dir) {
                    Ok(folder) => folders.push(folder),
                    Err(e) => error = e,
                }
            }
            if folders.is_empty() {
                return Err(error);
            }
            // SAFETY: default security, manual reset, not set, no name.
            let event = unsafe { CreateEventW(null(), 1, 0, null()) };
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a non-null result is a new handle owned only here.
            let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(event) });
            let stopped = stop.clone();
            std::thread::Builder::new().name("config-watch".into()).spawn(move || {
                let mut handles: Vec<HANDLE> = vec![stopped.as_raw_handle()];
                handles.extend(folders.iter().map(|f| f.0));
                loop {
                    // SAFETY: every handle in `handles` is open while `stopped` and `folders` live, and there are at
                    // most `MOST_FOLDERS` and one.
                    let woke = unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
                    // 0 is the stop event; anything past the folders is a failed wait.
                    let at = woke.wrapping_sub(WAIT_OBJECT_0) as usize;
                    let Some(folder) = at.checked_sub(1).and_then(|i| folders.get(i)) else {
                        return;
                    };
                    if !folder.again() {
                        return;
                    }
                    changed();
                }
            })?;
            Ok(Watch { stop })
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: the event is open while `self` holds it.
            unsafe { SetEvent(self.stop.as_raw_handle()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// A rename over a file, the way editors save, is told; the thread ends with the watch, which closes the channel.
    #[test]
    fn a_save_by_rename_is_told_and_the_thread_ends_with_the_watch() {
        let dir = std::env::temp_dir().join(format!("zk-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        let (tx, rx) = mpsc::channel();
        let gone = dir.join("missing");
        let watch = Watch::start(&[gone.clone(), dir.clone()], move || {
            // The test may have ended.
            let _ = tx.send(());
        })
        .expect("one folder is enough");
        std::fs::write(dir.join("new"), "a").expect("write");
        std::fs::rename(dir.join("new"), dir.join("config.toml")).expect("rename");
        rx.recv_timeout(Duration::from_secs(20)).expect("told");
        drop(watch);
        let ended = loop {
            match rx.recv_timeout(Duration::from_secs(20)) {
                Ok(()) => {}
                Err(e) => break e,
            }
        };
        assert_eq!(ended, mpsc::RecvTimeoutError::Disconnected);
        assert!(Watch::start(&[gone], || {}).is_err(), "nothing to watch");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
