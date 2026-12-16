//! IO shell of the skill stub: reads, writes (temp file + rename) and deletes `SKILL.md` in the daemon's own skill
//! roots as [`super::step`] decides. Runs on a client worker thread.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::SkillRoots;
use zookeepr_proto::skill::{SkillRow, SkillStatus};

use super::{FILE, Op, Step, classify, reply, root, settle, step, stub};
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
        let before = classify(&RealFs.read(&file), &current);
        let step = step(op, before);
        let done = match step {
            Step::Write => write(dir, &file, current.as_bytes()),
            Step::Delete => delete(dir, &file),
            Step::Keep | Step::Conflict => Ok(()),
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

/// Replaces `file` with `bytes` through a synced temp file in `dir` (created when missing), so a reader sees the
/// old or the new file, never a partial one. The temp file never outlives a failure.
fn write(dir: &Path, file: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{FILE}.tmp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = RealFs
        .create_new_synced(&tmp, bytes)
        .and_then(|()| RealFs.replace(&tmp, file));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Deletes `file`, then `dir` only if nothing else is in it (`remove_dir` refuses a non-empty one).
fn delete(dir: &Path, file: &Path) -> io::Result<()> {
    fs::remove_file(file)?;
    let _ = fs::remove_dir(dir);
    Ok(())
}
