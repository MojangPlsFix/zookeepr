//! Test-only recording filesystem with fault and crash injection, and a manual clock.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::io::{Clock, Env, FaultPoint, Fs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    /// The checkpoint returns an error; the process lives on and cleans up.
    Error,
    /// The process dies at the checkpoint: every later operation fails, nothing is cleaned up.
    Crash,
}

#[derive(Default)]
struct Inner {
    files: BTreeMap<PathBuf, Vec<u8>>,
    log: Vec<String>,
    /// Mutating operations performed so far.
    ops: usize,
    /// The operation with this index dies (the process crashes before it takes effect).
    crash_at_op: Option<usize>,
    /// The operation with this index fails with an I/O error and has no effect.
    err_at_op: Option<usize>,
    dead: bool,
    fault: Option<(FaultPoint, FaultKind)>,
    /// Model a replace that is not atomic: the destination is removed, then the temp is moved in (what a Windows
    /// reader sees while a filesystem filter stalls the rename).
    non_atomic_replace: bool,
}

#[derive(Default)]
pub struct MemFs {
    inner: Mutex<Inner>,
}

fn name(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

impl Inner {
    /// Accounts for one mutating operation, honouring crash and error injection.
    fn begin(&mut self, desc: String) -> io::Result<()> {
        if self.dead {
            return Err(io::Error::other("process is dead"));
        }
        if self.crash_at_op == Some(self.ops) {
            self.dead = true;
            return Err(io::Error::other("crash"));
        }
        if self.err_at_op == Some(self.ops) {
            self.ops += 1;
            return Err(io::Error::other("injected io error"));
        }
        self.ops += 1;
        self.log.push(desc);
        Ok(())
    }
}

impl MemFs {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn put(&self, path: &Path, bytes: &[u8]) {
        self.lock().files.insert(path.to_owned(), bytes.to_vec());
    }

    pub fn get(&self, path: &Path) -> Option<Vec<u8>> {
        self.lock().files.get(path).cloned()
    }

    pub fn exists(&self, path: &Path) -> bool {
        self.lock().files.contains_key(path)
    }

    pub fn names(&self) -> Vec<String> {
        self.lock().files.keys().map(|p| name(p)).collect()
    }

    pub fn has_tmp(&self) -> bool {
        self.names().iter().any(|n| n.contains(".tmp."))
    }

    pub fn log(&self) -> Vec<String> {
        self.lock().log.clone()
    }

    pub fn clear_log(&self) {
        self.lock().log.clear();
    }

    pub fn ops(&self) -> usize {
        self.lock().ops
    }

    pub fn crash_at_op(&self, n: usize) {
        self.lock().crash_at_op = Some(n);
    }

    pub fn err_at_op(&self, n: usize) {
        self.lock().err_at_op = Some(n);
    }

    pub fn fault_at(&self, point: FaultPoint, kind: FaultKind) {
        self.lock().fault = Some((point, kind));
    }

    pub fn non_atomic_replace(&self) {
        self.lock().non_atomic_replace = true;
    }

    /// The machine comes back: durable files stay, the process state is gone, injection is disarmed.
    pub fn reboot(&self) {
        let mut g = self.lock();
        g.dead = false;
        g.crash_at_op = None;
        g.err_at_op = None;
        g.fault = None;
        g.log.clear();
    }
}

impl Fs for MemFs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        let g = self.lock();
        if g.dead {
            return Err(io::Error::other("process is dead"));
        }
        Ok(g.files.get(path).cloned())
    }

    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut g = self.lock();
        if g.files.contains_key(path) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        g.begin(format!("create_new {}", name(path)))?;
        g.log.push(format!("write {}", name(path)));
        g.files.insert(path.to_owned(), bytes.to_vec());
        g.log.push(format!("fsync {}", name(path)));
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut g = self.lock();
        g.begin(format!("rename {} {}", name(from), name(to)))?;
        let bytes = g
            .files
            .remove(from)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        g.files.insert(to.to_owned(), bytes);
        Ok(())
    }

    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut g = self.lock();
        if g.files.contains_key(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        g.begin(format!("rename_noreplace {} {}", name(from), name(to)))?;
        let bytes = g
            .files
            .remove(from)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        g.files.insert(to.to_owned(), bytes);
        Ok(())
    }

    fn replace(&self, tmp: &Path, file: &Path) -> io::Result<()> {
        let mut g = self.lock();
        if g.non_atomic_replace {
            g.begin(format!("unlink_for_replace {}", name(file)))?;
            g.files.remove(file);
        }
        g.begin(format!("rename {} {}", name(tmp), name(file)))?;
        let bytes = g
            .files
            .remove(tmp)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        g.files.insert(file.to_owned(), bytes);
        Ok(())
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        let mut g = self.lock();
        g.begin(format!("fsync_dir {}", name(dir)))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        let mut g = self.lock();
        g.begin(format!("remove {}", name(path)))?;
        g.files
            .remove(path)
            .map(|_| ())
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn checkpoint(&self, point: FaultPoint) -> io::Result<()> {
        let mut g = self.lock();
        if g.dead {
            return Err(io::Error::other("process is dead"));
        }
        match g.fault {
            Some((p, FaultKind::Error)) if p == point => Err(io::Error::other(format!("injected {}", point.name()))),
            Some((p, FaultKind::Crash)) if p == point => {
                g.dead = true;
                Err(io::Error::other("crash"))
            }
            _ => Ok(()),
        }
    }
}

/// A clock the test advances by hand.
#[derive(Default)]
pub struct ManualClock {
    mono: AtomicU64,
    unix: AtomicU64,
}

impl ManualClock {
    pub fn new(unix: u64) -> Arc<Self> {
        Arc::new(Self {
            mono: AtomicU64::new(0),
            unix: AtomicU64::new(unix),
        })
    }

    pub fn advance_ms(&self, ms: u64) {
        self.mono.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn mono_ms(&self) -> u64 {
        self.mono.load(Ordering::SeqCst)
    }

    fn unix_secs(&self) -> u64 {
        self.unix.load(Ordering::SeqCst)
    }
}

pub fn env(fs: &Arc<MemFs>, clock: &Arc<ManualClock>) -> Env {
    Env {
        fs: fs.clone(),
        clock: clock.clone(),
        pid: 77,
    }
}
