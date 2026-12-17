//! IO shell of the skill stub: reads, writes and deletes `SKILL.md` in the daemon's own skill roots as
//! [`super::step`] decides. Runs on a client worker thread.
//!
//! Nothing it did not prove zookeepr's is ever overwritten or deleted, whatever changes between its read and its
//! write: a missing file is published with a rename that fails when a file appeared meanwhile; an existing one is
//! read again exactly as it is replaced or deleted. An update exchanges the new stub with it in one step (Linux;
//! readers always find a file), then reads what it displaced and swaps back if that was not a managed stub; where
//! there is no exchange, and for a delete, the file is moved aside to a name of its own, read there, and then
//! deleted or moved back. A symlink is never followed: it is not a regular file, so it is never zookeepr's.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::SkillRoots;
use zookeepr_proto::skill::{SkillRow, SkillState, SkillStatus};

use super::{FILE, Op, Outcome, READ_LIMIT, Step, classify, managed, reply, root, settle, step, stub};
use crate::ipc::platform::sys_exchange;
use crate::store::{Fs, RealFs};

/// Makes this process's temp file names unique.
static SEQ: AtomicU64 = AtomicU64::new(0);

/// Performs `op` on the skill roots of this process's instance layout.
pub fn perform(op: Op) -> Result<SkillStatus, ErrorBody> {
    let layout =
        crate::layout::resolve_current().map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
    run(op, &layout.skills)
}

/// Performs `op` on `roots`: every target is processed, then the first failure, if any, is the answer.
pub fn run(op: Op, roots: &SkillRoots) -> Result<SkillStatus, ErrorBody> {
    let current = stub();
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for &target in op.targets() {
        let dir = root(roots, target);
        let file = dir.join(FILE);
        let path = file.to_string_lossy().into_owned();
        let before = classify(&read(dir, &file), &current);
        let step = step(op, before);
        let done = match step {
            Step::Write if before == SkillState::NotInstalled => publish(dir, &file, current.as_bytes()),
            Step::Write => swap(dir, &file, current.as_bytes(), &current),
            Step::Delete => delete(dir, &file, &current),
            Step::Keep | Step::Conflict => Ok(Outcome::Done),
        };
        let (state, failure) = settle(step, before, done, &path);
        if let Some(failure) = failure {
            tracing::warn!(?failure, "skill {target:?}");
            failures.push(failure);
        }
        rows.push(SkillRow { target, path, state });
    }
    reply(rows, &failures)
}

/// The bytes of `file` in the skill root `dir` (`Ok(None)`: no such file). A root or a file that is a symlink, or
/// anything but a directory and a regular file, and a file over [`READ_LIMIT`], are errors: never zookeepr's.
pub fn read(dir: &Path, file: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(dir) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
        Ok(meta) if !meta.is_dir() => return Err(io::Error::other("the skill root is not a directory")),
        Ok(_) => {}
    }
    match fs::symlink_metadata(file) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
        Ok(_) => regular(file).map(Some),
    }
}

/// The bytes of the regular file `file`, at most [`READ_LIMIT`] of them.
fn regular(file: &Path) -> io::Result<Vec<u8>> {
    if !fs::symlink_metadata(file)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    File::open(file)?.take(READ_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > READ_LIMIT {
        return Err(io::Error::other("too long for a zookeepr stub"));
    }
    Ok(bytes)
}

/// A fresh name in `dir` for this process: `.SKILL.md.<what>-<pid>-<seq>`.
fn scratch(dir: &Path, what: &str) -> PathBuf {
    dir.join(format!(
        ".{FILE}.{what}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

/// A synced temp file in `dir` holding `bytes`; none is left behind on failure.
fn staged(dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let tmp = scratch(dir, "tmp");
    RealFs.create_new_synced(&tmp, bytes).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(tmp)
}

/// Renames `tmp` to `file` unless a file (or a symlink) appeared there: then `Changed`. `tmp` is gone after.
fn place(tmp: &Path, file: &Path) -> io::Result<Outcome> {
    let Err(err) = RealFs.rename_noreplace(tmp, file) else {
        return Ok(Outcome::Done);
    };
    let _ = fs::remove_file(tmp);
    if err.kind() == io::ErrorKind::AlreadyExists {
        Ok(Outcome::Changed)
    } else {
        Err(err)
    }
}

/// Writes `bytes` as the missing `file` in `dir` (created when missing), so a reader sees no file or the whole
/// one; a file that appeared since the read is left as is.
fn publish(dir: &Path, file: &Path, bytes: &[u8]) -> io::Result<Outcome> {
    fs::create_dir_all(dir)?;
    place(&staged(dir, bytes)?, file)
}

/// Whether the file at the scratch name `held` (which no other process uses) is a stub zookeepr wrote.
fn ours(held: &Path, current: &str) -> bool {
    managed(classify(&regular(held).map(Some), current))
}

/// `file` moved aside in `dir` (`None`: it is gone), and whether the file moved is a stub zookeepr wrote: no other
/// process names it any more, so what is read there is exactly what a delete would remove.
fn take(dir: &Path, file: &Path, current: &str) -> io::Result<Option<(PathBuf, bool)>> {
    let taken = scratch(dir, "old");
    match RealFs.rename(file, &taken) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    }
    let ours = ours(&taken, current);
    Ok(Some((taken, ours)))
}

/// Moves the file `take` set aside back to `file`. If a new `file` appeared meanwhile, both are kept: the moved one
/// stays at its scratch name, which the error names.
fn put_back(taken: &Path, file: &Path) -> io::Result<()> {
    RealFs.rename_noreplace(taken, file).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "{} changed twice; the earlier file is kept at {}",
                file.display(),
                taken.display()
            ),
        )
    })
}

/// Replaces the stub `file` in `dir` with `bytes` if it is still a stub zookeepr wrote; a file edited, deleted or
/// created since the read is left as found.
fn swap(dir: &Path, file: &Path, bytes: &[u8], current: &str) -> io::Result<Outcome> {
    let tmp = staged(dir, bytes)?;
    match sys_exchange(&tmp, file) {
        Ok(()) => exchanged(&tmp, file, bytes, current),
        Err(err) if err.kind() == io::ErrorKind::Unsupported => moved(dir, &tmp, file, current),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            // Gone since the read: deleted by someone else, and not recreated.
            if err.kind() == io::ErrorKind::NotFound {
                Ok(Outcome::Changed)
            } else {
                Err(err)
            }
        }
    }
}

/// After the exchange: `tmp` holds exactly the file `file` held. Deleted if it was a managed stub; otherwise it is
/// swapped back, and the new stub it then holds again is deleted.
fn exchanged(tmp: &Path, file: &Path, bytes: &[u8], current: &str) -> io::Result<Outcome> {
    if ours(tmp, current) {
        fs::remove_file(tmp)?;
        return Ok(Outcome::Done);
    }
    sys_exchange(tmp, file)?;
    // Only the new stub goes: anything else at `tmp` (a third version written meanwhile) stays, named in the error.
    if regular(tmp).is_ok_and(|held| held == bytes) {
        fs::remove_file(tmp)?;
        Ok(Outcome::Changed)
    } else {
        Err(io::Error::other(format!(
            "{} changed twice; the other file is kept at {}",
            file.display(),
            tmp.display()
        )))
    }
}

/// [`swap`] without an exchange: `file` is moved aside, proven a managed stub and replaced, or moved back.
fn moved(dir: &Path, tmp: &Path, file: &Path, current: &str) -> io::Result<Outcome> {
    let swapped = match take(dir, file, current) {
        // The stale stub goes whether the new one landed or a file appeared in its place meanwhile.
        Ok(Some((taken, true))) => match place(tmp, file) {
            Ok(outcome) => fs::remove_file(&taken).map(|()| outcome),
            Err(err) => put_back(&taken, file).and(Err(err)),
        },
        Ok(Some((taken, false))) => put_back(&taken, file).map(|()| Outcome::Changed),
        Ok(None) => Ok(Outcome::Changed),
        Err(err) => Err(err),
    };
    let _ = fs::remove_file(tmp);
    swapped
}

/// Deletes the stub `file` if it is still a stub zookeepr wrote, then `dir` only if nothing else is in it
/// (`remove_dir` refuses a non-empty one); a file edited or deleted since the read is left as found.
fn delete(dir: &Path, file: &Path, current: &str) -> io::Result<Outcome> {
    match take(dir, file, current)? {
        Some((taken, true)) => {
            fs::remove_file(&taken)?;
            let _ = fs::remove_dir(dir);
            Ok(Outcome::Done)
        }
        Some((taken, false)) => put_back(&taken, file).map(|()| Outcome::Changed),
        None => Ok(Outcome::Changed),
    }
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
