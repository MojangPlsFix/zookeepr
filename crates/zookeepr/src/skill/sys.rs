//! IO shell of the skill stub: reads, writes and deletes `SKILL.md` in the daemon's own skill roots as
//! [`super::step`] decides. Runs on a client worker thread.
//!
//! Each skill root is opened once, without following a link, and every file operation of the request goes
//! through that [`PinnedDir`] handle: a root replaced by a symlink after the check is never written through.
//!
//! Nothing it did not prove zookeepr's is ever overwritten or deleted, whatever changes between its read and its
//! write: a missing file is published with a rename that fails when a file appeared meanwhile; an existing one is
//! read again exactly as it is replaced or deleted. An update exchanges the new stub with it in one step (Linux;
//! readers always find a file), then reads what it displaced and swaps back if that was not a managed stub. On
//! Windows, which has no exchange, the file is held open so nobody can write to it from the read that proves it a
//! managed stub until the new stub is renamed over it, and only while the name still resolves to that file, so the
//! name never stops resolving to a whole file. Elsewhere without an exchange, and for a delete, the file is moved
//! aside to a name of its own, read there, and then deleted or moved back. A symlink is never followed: it is not
//! a regular file, so it is never zookeepr's.
//!
//! Scratch names are claimed without replacing anything: a name something already has is passed over, and only
//! files this request created are ever removed.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::SkillRoots;
use zookeepr_proto::skill::{SkillRow, SkillState, SkillStatus};

use super::{FILE, Failure, Op, Outcome, READ_LIMIT, Step, classify, managed, reply, root, settle, step, stub};
use crate::ipc::platform::PinnedDir;

/// Makes this process's temp file names unique.
static SEQ: AtomicU64 = AtomicU64::new(0);

/// Fresh scratch names tried before a request gives up on finding a free one.
const SCRATCH_TRIES: usize = 16;

/// Held for a whole request: two requests never hold the same skill root open at once (on Windows the second open
/// of a root a first still holds is refused).
static REQUEST: Mutex<()> = Mutex::new(());

/// Performs `op` on the skill roots of this process's instance layout.
pub fn perform(op: Op) -> Result<SkillStatus, ErrorBody> {
    let layout =
        crate::layout::resolve_current().map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
    run(op, &layout.skills)
}

/// Performs `op` on `roots`: every target is processed, then the first failure, if any, is the answer.
pub fn run(op: Op, roots: &SkillRoots) -> Result<SkillStatus, ErrorBody> {
    let _one_at_a_time = REQUEST.lock().unwrap_or_else(PoisonError::into_inner);
    let current = stub();
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for &target in op.targets() {
        let dir = root(roots, target);
        let path = dir.join(FILE).to_string_lossy().into_owned();
        let (state, failure) = process(op, PinnedDir::open(dir), dir, &path, &current);
        if let Some(failure) = failure {
            tracing::warn!(?failure, "skill {target:?}");
            failures.push(failure);
        }
        rows.push(SkillRow { target, path, state });
    }
    reply(rows, &failures)
}

/// One target: `opened` is its skill root `dir` opened by [`PinnedDir::open`]; the state read through it and the
/// step taken on it (through it too) settle into the row's state and failure.
fn process(
    op: Op,
    opened: io::Result<Option<PinnedDir>>,
    dir: &std::path::Path,
    path: &str,
    current: &str,
) -> (SkillState, Option<Failure>) {
    let (held, read) = match opened {
        Ok(Some(held)) => {
            let read = held.read(FILE, READ_LIMIT);
            (Some(held), read)
        }
        Ok(None) => (None, Ok(None)),
        Err(err) => (None, Err(err)),
    };
    let before = classify(&read, current);
    let step = step(op, before);
    let done = match step {
        Step::Write if before == SkillState::NotInstalled => held
            .map_or_else(|| PinnedDir::create(dir), Ok)
            .and_then(|held| publish(&held, current.as_bytes())),
        Step::Write => held.map_or(Ok(Outcome::Changed), |held| swap(&held, current.as_bytes(), current)),
        Step::Delete => held.map_or(Ok(Outcome::Changed), |held| delete(held, current)),
        Step::Keep | Step::Conflict => Ok(Outcome::Done),
    };
    settle(step, before, done, path)
}

/// A fresh name in the skill root for this process: `.SKILL.md.<what>-<pid>-<seq>`.
fn scratch(what: &str) -> String {
    format!(
        ".{FILE}.{what}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// The first of `names` that `claim` (an exclusive create or a no-replace rename to it) succeeds on. A name that
/// already exists (`AlreadyExists`) is passed over, never replaced or removed; any other error ends the search.
fn claim(names: impl IntoIterator<Item = String>, mut claim: impl FnMut(&str) -> io::Result<()>) -> io::Result<String> {
    let mut taken = io::Error::new(io::ErrorKind::AlreadyExists, "no free scratch name");
    for name in names {
        match claim(&name) {
            Ok(()) => return Ok(name),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => taken = err,
            Err(err) => return Err(err),
        }
    }
    Err(taken)
}

/// [`SCRATCH_TRIES`] fresh scratch names for `what`.
fn scratches(what: &str) -> impl Iterator<Item = String> {
    (0..SCRATCH_TRIES).map(move |_| scratch(what))
}

/// A synced temp file in `dir` holding `bytes`; none is left behind on failure.
fn staged(dir: &PinnedDir, bytes: &[u8]) -> io::Result<String> {
    claim(scratches("tmp"), |tmp| dir.create_new_synced(tmp, bytes))
}

/// Renames `tmp` to `SKILL.md` unless a file (or a symlink) appeared there: then `Changed`. `tmp` is gone after.
fn place(dir: &PinnedDir, tmp: &str) -> io::Result<Outcome> {
    let Err(err) = dir.rename_noreplace(tmp, FILE) else {
        return Ok(Outcome::Done);
    };
    let _ = dir.remove_file(tmp);
    if err.kind() == io::ErrorKind::AlreadyExists {
        Ok(Outcome::Changed)
    } else {
        Err(err)
    }
}

/// Writes `bytes` as the missing `SKILL.md` in `dir`, so a reader sees no file or the whole one; a file that
/// appeared since the read is left as is.
fn publish(dir: &PinnedDir, bytes: &[u8]) -> io::Result<Outcome> {
    place(dir, &staged(dir, bytes)?)
}

/// Whether the file at the scratch name `held` (which no other process uses) is a stub zookeepr wrote.
fn ours(dir: &PinnedDir, held: &str, current: &str) -> bool {
    managed(classify(&dir.read(held, READ_LIMIT), current))
}

/// `SKILL.md` moved aside in `dir` (`None`: it is gone), and whether the file moved is a stub zookeepr wrote: no
/// other process names it any more, so what is read there is exactly what a delete would remove.
fn take(dir: &PinnedDir, current: &str) -> io::Result<Option<(String, bool)>> {
    let taken = match claim(scratches("old"), |taken| dir.rename_noreplace(FILE, taken)) {
        Ok(taken) => taken,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let ours = ours(dir, &taken, current);
    Ok(Some((taken, ours)))
}

/// Moves the file `take` set aside back to `SKILL.md`. If a new `SKILL.md` appeared meanwhile, both are kept: the
/// moved one stays at its scratch name, which the error names.
fn put_back(dir: &PinnedDir, taken: &str) -> io::Result<()> {
    dir.rename_noreplace(taken, FILE).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "{} changed twice; the earlier file is kept at {}",
                dir.named(FILE).display(),
                dir.named(taken).display()
            ),
        )
    })
}

/// Replaces the stub `SKILL.md` in `dir` with `bytes` if it is still a stub zookeepr wrote; a file edited, deleted
/// or created since the read is left as found.
fn swap(dir: &PinnedDir, bytes: &[u8], current: &str) -> io::Result<Outcome> {
    let tmp = staged(dir, bytes)?;
    match dir.exchange(&tmp, FILE) {
        Ok(()) => exchanged(dir, &tmp, bytes, current),
        #[cfg(windows)]
        Err(err) if err.kind() == io::ErrorKind::Unsupported => overwritten(dir, &tmp, current),
        #[cfg(not(windows))]
        Err(err) if err.kind() == io::ErrorKind::Unsupported => moved(dir, &tmp, current),
        Err(err) => {
            let _ = dir.remove_file(&tmp);
            // Gone since the read: deleted by someone else, and not recreated.
            if err.kind() == io::ErrorKind::NotFound {
                Ok(Outcome::Changed)
            } else {
                Err(err)
            }
        }
    }
}

/// After the exchange: `tmp` holds exactly the file `SKILL.md` held. Deleted if it was a managed stub; otherwise it
/// is swapped back, and the new stub it then holds again is deleted.
fn exchanged(dir: &PinnedDir, tmp: &str, bytes: &[u8], current: &str) -> io::Result<Outcome> {
    if ours(dir, tmp, current) {
        dir.remove_file(tmp)?;
        return Ok(Outcome::Done);
    }
    dir.exchange(tmp, FILE)?;
    // Only the new stub goes: anything else at `tmp` (a third version written meanwhile) stays, named in the error.
    if dir
        .read(tmp, READ_LIMIT)
        .is_ok_and(|held| held.as_deref() == Some(bytes))
    {
        dir.remove_file(tmp)?;
        Ok(Outcome::Changed)
    } else {
        Err(io::Error::other(format!(
            "{} changed twice; the other file is kept at {}",
            dir.named(FILE).display(),
            dir.named(tmp).display()
        )))
    }
}

/// [`swap`] on Windows: `SKILL.md` is held, proven a managed stub through the hold and replaced by `tmp` while it
/// is still the held file. `tmp` is gone after, and nothing else of that name is removed.
#[cfg(windows)]
fn overwritten(dir: &PinnedDir, tmp: &str, current: &str) -> io::Result<Outcome> {
    let done = match dir.hold(FILE) {
        Ok(Some(held)) if managed(classify(&held.read(READ_LIMIT).map(Some), current)) => dir
            .replace_held(&held, tmp, FILE)
            .map(|replaced| if replaced { Outcome::Done } else { Outcome::Changed }),
        Ok(_) => Ok(Outcome::Changed),
        Err(err) => Err(err),
    };
    if !matches!(done, Ok(Outcome::Done)) {
        let _ = dir.remove_file(tmp);
    }
    done
}

/// [`swap`] without an exchange elsewhere: `SKILL.md` is moved aside, proven a managed stub and replaced by `tmp`,
/// or moved back. `tmp` is gone after, and nothing else of that name is removed.
#[cfg(any(not(windows), test))]
fn moved(dir: &PinnedDir, tmp: &str, current: &str) -> io::Result<Outcome> {
    let (taken, ours) = match take(dir, current) {
        Ok(Some(taken)) => taken,
        gone => {
            let _ = dir.remove_file(tmp);
            return gone.map(|_| Outcome::Changed);
        }
    };
    if !ours {
        let _ = dir.remove_file(tmp);
        return put_back(dir, &taken).map(|()| Outcome::Changed);
    }
    // The stale stub goes whether the new one landed or a file appeared in its place meanwhile; `place` disposes
    // of `tmp` either way.
    match place(dir, tmp) {
        Ok(outcome) => dir.remove_file(&taken).map(|()| outcome),
        Err(err) => put_back(dir, &taken).and(Err(err)),
    }
}

/// Deletes the stub `SKILL.md` if it is still a stub zookeepr wrote, then `dir` only if nothing else is in it
/// (an empty-only removal); a file edited or deleted since the read is left as found.
fn delete(dir: PinnedDir, current: &str) -> io::Result<Outcome> {
    match take(&dir, current)? {
        Some((taken, true)) => {
            dir.remove_file(&taken)?;
            let _ = dir.remove_dir();
            Ok(Outcome::Done)
        }
        Some((taken, false)) => put_back(&dir, &taken).map(|()| Outcome::Changed),
        None => Ok(Outcome::Changed),
    }
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
