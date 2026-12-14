//! The publication procedure (D53, PLAN §Atomic writes), expressed over `Fs` so its order is unit-testable.

use std::fmt;
use std::io;
use std::path::Path;

use super::io::{Env, FaultPoint, Fs};
use super::load::quarantine;
use super::recover::{bak_path, tmp_path};
use super::schema::has_envelope;

/// Where a publication failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Writing or syncing the temp file.
    Temp,
    /// Producing `.bak`.
    Backup,
    /// The publishing rename / `ReplaceFileW`. On Windows a partial replacement can leave only `.bak` holding the
    /// old content; loading then recovers it.
    Replace,
    /// After the new content was published, fsyncing the parent directory failed.
    DirSync,
}

#[derive(Debug)]
pub struct PublishError {
    pub stage: Stage,
    pub source: io::Error,
}

impl PublishError {
    /// True when the new content was already published (the failure is only about durability).
    pub fn committed(&self) -> bool {
        self.stage == Stage::DirSync
    }
}

impl fmt::Display for PublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "state write failed at {:?}: {}", self.stage, self.source)
    }
}

impl std::error::Error for PublishError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn at(stage: Stage) -> impl Fn(io::Error) -> PublishError {
    move |source| PublishError { stage, source }
}

/// `create_new_synced`, replacing a stale leftover of the same name (a crashed run whose pid was reused).
fn write_fresh(fs: &dyn Fs, path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs.create_new_synced(path, bytes) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            fs.remove(path)?;
            fs.create_new_synced(path, bytes)
        }
        other => other,
    }
}

/// Copies the current `file` to `bak` through its own temp file; a current file that is not itself a usable state
/// file is quarantined instead, so it can never replace a good `.bak`.
fn backup(env: &Env, file: &Path, bak: &Path, bak_tmp: &Path) -> io::Result<()> {
    let fs = &*env.fs;
    let Some(current) = fs.read(file)? else { return Ok(()) };
    if !has_envelope(&current) {
        quarantine(env, file)?;
        return Ok(());
    }
    write_fresh(fs, bak_tmp, &current)?;
    fs.rename(bak_tmp, bak)
}

/// Everything up to and including the publishing step. A failure here is a failure before (or, on Windows, during)
/// the commit point, so the caller removes the temp files.
fn publish_before_commit(env: &Env, file: &Path, tmp: &Path, bak_tmp: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    let fs = &*env.fs;
    let bak = bak_path(file);
    write_fresh(fs, tmp, bytes).map_err(at(Stage::Temp))?;
    fs.checkpoint(FaultPoint::AfterTmp).map_err(at(Stage::Temp))?;
    backup(env, file, &bak, bak_tmp).map_err(at(Stage::Backup))?;
    fs.checkpoint(FaultPoint::AfterBak).map_err(at(Stage::Backup))?;
    fs.checkpoint(FaultPoint::MidReplace).map_err(at(Stage::Replace))?;
    fs.replace(tmp, file).map_err(at(Stage::Replace))
}

/// Atomically publishes `bytes` as the new content of `file`:
///
/// 1. `create_new(file.tmp.<pid>)`, write, fsync.
/// 2. Copy the current `file` to `file.bak` (own temp, fsync, rename). `file` itself is never removed or renamed away.
/// 3. Replace `file` with the temp (Unix `rename`, Windows `ReplaceFileW`), then fsync the parent directory.
///
/// On any failure before the commit the temp files are removed and `file` is untouched.
pub fn publish(env: &Env, file: &Path, bytes: &[u8]) -> Result<(), PublishError> {
    let fs = &*env.fs;
    let tmp = tmp_path(file, env.pid);
    let bak_tmp = tmp_path(&bak_path(file), env.pid);
    if let Err(e) = publish_before_commit(env, file, &tmp, &bak_tmp, bytes) {
        // Best effort: a missing temp is the normal case for whichever one this failure never reached.
        let _ = fs.remove(&tmp);
        let _ = fs.remove(&bak_tmp);
        return Err(e);
    }
    let dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs.checkpoint(FaultPoint::BeforeDirSync)
        .and_then(|()| fs.sync_dir(dir))
        .map_err(at(Stage::DirSync))
}
