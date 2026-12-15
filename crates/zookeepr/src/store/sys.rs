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
        rename_over(from, to)
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        // `hard_link` fails with `AlreadyExists` instead of replacing, on every platform.
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }

    fn replace(&self, tmp: &Path, file: &Path) -> io::Result<()> {
        rename_over(tmp, file)
    }

    #[cfg(not(windows))]
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        fs::File::open(dir)?.sync_all()
    }

    #[cfg(windows)]
    fn sync_dir(&self, _dir: &Path) -> io::Result<()> {
        // Windows has no directory fsync; NTFS journals the rename.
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

/// `rename(2)`.
#[cfg(not(windows))]
fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// A superseding rename, retried while another process's handle blocks it (`zookeepr_proto::atomic`).
#[cfg(windows)]
fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    zookeepr_proto::atomic::rename_retrying(|| fs::rename(from, to), std::thread::sleep)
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
