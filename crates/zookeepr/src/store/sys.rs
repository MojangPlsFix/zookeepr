//! Thin syscall wrappers: the real `Fs` and `Clock`. No decisions are made here.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(feature = "test-hooks")]
use super::io::FaultPoint;
use super::io::{Clock, Env, Fs};

/// The production filesystem. With the `test-hooks` feature, `ZOOKEEPR_TEST_FAULT=store.<point>` makes the
/// matching checkpoint fail with an injected error.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl Fs for RealFs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        // `hard_link` fails with `AlreadyExists` instead of replacing, on every platform.
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }

    #[cfg(not(windows))]
    fn replace(&self, tmp: &Path, file: &Path) -> io::Result<()> {
        fs::rename(tmp, file)
    }

    #[cfg(windows)]
    fn replace(&self, tmp: &Path, file: &Path) -> io::Result<()> {
        super::replace::replace(&win::RealWin32, tmp, file).map_err(|code| io::Error::from_raw_os_error(code as i32))
    }

    #[cfg(not(windows))]
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        fs::File::open(dir)?.sync_all()
    }

    #[cfg(windows)]
    fn sync_dir(&self, _dir: &Path) -> io::Result<()> {
        // Windows has no directory fsync; `ReplaceFileW` / `MOVEFILE_WRITE_THROUGH` flush the rename.
        Ok(())
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    #[cfg(feature = "test-hooks")]
    fn checkpoint(&self, point: FaultPoint) -> io::Result<()> {
        match std::env::var("ZOOKEEPR_TEST_FAULT") {
            Ok(wanted) if wanted == point.name() => Err(io::Error::other(format!("injected fault {}", point.name()))),
            _ => Ok(()),
        }
    }
}

/// Wall and monotonic time from the OS.
#[derive(Debug)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self { start: Instant::now() }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn mono_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn unix_secs(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }
}

impl Env {
    /// The production environment: real filesystem, real clocks, this process's pid.
    pub fn system() -> Self {
        Self {
            fs: Arc::new(RealFs),
            clock: Arc::new(SystemClock::new()),
            pid: std::process::id(),
        }
    }
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null;

    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, ReplaceFileW};

    use crate::store::replace::Win32;

    /// NUL-terminated UTF-16 for the `*W` calls.
    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    fn last_error() -> u32 {
        std::io::Error::last_os_error().raw_os_error().map_or(0, |c| c as u32)
    }

    pub struct RealWin32;

    impl Win32 for RealWin32 {
        fn exists(&self, path: &Path) -> bool {
            path.exists()
        }

        #[allow(unsafe_code)]
        fn replace_file(&self, file: &Path, tmp: &Path, flags: u32) -> Result<(), u32> {
            let (file, tmp) = (wide(file), wide(tmp));
            // SAFETY: both pointers are NUL-terminated UTF-16 buffers that live until the call returns; the
            // backup name, the reserved `lpExclude` and `lpReserved` arguments are documented as nullable.
            let ok = unsafe { ReplaceFileW(file.as_ptr(), tmp.as_ptr(), null(), flags, null(), null()) };
            if ok != 0 { Ok(()) } else { Err(last_error()) }
        }

        #[allow(unsafe_code)]
        fn move_file_ex(&self, tmp: &Path, file: &Path, flags: u32) -> Result<(), u32> {
            let (tmp, file) = (wide(tmp), wide(file));
            // SAFETY: both pointers are NUL-terminated UTF-16 buffers that live until the call returns.
            let ok = unsafe { MoveFileExW(tmp.as_ptr(), file.as_ptr(), flags) };
            if ok != 0 { Ok(()) } else { Err(last_error()) }
        }
    }
}
