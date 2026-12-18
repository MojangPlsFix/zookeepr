//! The seams between the store's decisions and the outside world: filesystem, clock and process id.

use std::io;
use std::path::Path;
use std::sync::Arc;

/// A named step of the publication procedure at which a fault can be injected (`store.<name>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultPoint {
    /// The temp file is written and fsynced.
    AfterTmp,
    /// The `.bak` copy is in place (or there was nothing to copy).
    AfterBak,
    /// Immediately before the publishing rename.
    MidReplace,
    /// The new content is published; the parent directory is not yet fsynced.
    BeforeDirSync,
}

impl FaultPoint {
    pub const ALL: [FaultPoint; 4] = [
        FaultPoint::AfterTmp,
        FaultPoint::AfterBak,
        FaultPoint::MidReplace,
        FaultPoint::BeforeDirSync,
    ];

    /// The `ZOOKEEPR_TEST_FAULT` spelling.
    pub const fn name(self) -> &'static str {
        match self {
            FaultPoint::AfterTmp => "store.after_tmp",
            FaultPoint::AfterBak => "store.after_bak",
            FaultPoint::MidReplace => "store.mid_replace",
            FaultPoint::BeforeDirSync => "store.before_dirsync",
        }
    }
}

/// The filesystem operations the store performs. Thin: all decisions are made by the callers.
pub trait Fs: Send + Sync {
    /// The file's bytes, or `None` when it does not exist.
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;
    /// `create_new` + write all + `fsync`. Fails with `AlreadyExists` if `path` exists.
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Atomic rename that replaces an existing destination (used for the `.bak` itself); on Windows retried while
    /// another process's handle blocks it.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Rename that fails with `AlreadyExists` instead of replacing an existing destination.
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// The publishing step: the same rename as [`Fs::rename`], separate so tests can model it non-atomic.
    fn replace(&self, tmp: &Path, file: &Path) -> io::Result<()>;
    /// `fsync` of a directory (a no-op where the platform has no such call).
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Fault-injection seam; the default never fails.
    fn checkpoint(&self, _point: FaultPoint) -> io::Result<()> {
        Ok(())
    }
}

pub trait Clock: Send + Sync {
    /// Monotonic milliseconds (debounce).
    fn mono_ms(&self) -> u64;
    /// Wall-clock seconds since the Unix epoch (quarantine names).
    fn unix_secs(&self) -> u64;
}

/// Everything a store operation needs from the outside.
#[derive(Clone)]
pub struct Env {
    pub fs: Arc<dyn Fs>,
    pub clock: Arc<dyn Clock>,
    /// Used only in temp file names (`<file>.tmp.<pid>`).
    pub pid: u32,
}
