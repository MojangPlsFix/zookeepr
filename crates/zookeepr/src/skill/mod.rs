//! The agent skill stub (M3.A14; D47, PLAN §Skill installation): what `skill.status`, `skill.install` and
//! `skill.remove` find and do in each target of the daemon's own environment. Pure decisions; [`sys`] reads,
//! writes and deletes.
//!
//! Every install writes [`stub`]: the `include_str!` source (its content is M3.C4's), which carries the
//! [`MARKER`] line, followed by a seal line holding the digest of everything before it. A file is this build's
//! when it equals [`stub`]; an earlier build's when it carries the marker and an intact seal; anything else was
//! edited or not written by zookeepr and is never overwritten or deleted. A symlink, or anything else that is not
//! a regular file, is never zookeepr's. A missing file is created only if it is still missing; an existing one is
//! replaced or deleted only after it is proven ours again (see [`sys`]), so a change made between the read and the
//! write is never lost.

use std::io;
use std::path::Path;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::{SkillRoots, hash8};
use zookeepr_proto::skill::{SkillRow, SkillState, SkillStatus, SkillTarget};

pub mod sys;

#[cfg(test)]
mod tests;

/// The stub's file name inside a target's `zookeepr/` skill root.
pub const FILE: &str = "SKILL.md";

/// The line marking a zookeepr-managed stub.
pub const MARKER: &str = "<!-- zookeepr:managed v1 -->";

const SEAL_HEAD: &str = "<!-- zookeepr:digest ";
const SEAL_TAIL: &str = " -->\n";

/// The stub's source; it keeps the [`MARKER`] line.
const SOURCE: &str = include_str!("SKILL.md");

/// The guide `zookeepr skill` prints (M3.C4): version-matched, read from this binary, never from the daemon.
pub const GUIDE: &str = include_str!("GUIDE.md");

/// The file this build installs.
pub fn stub() -> String {
    seal(SOURCE)
}

/// `source` followed by its seal line.
pub fn seal(source: &str) -> String {
    format!("{source}{SEAL_HEAD}{}{SEAL_TAIL}", hash8(source))
}

/// Whether `bytes` is a stub some zookeepr build wrote and nobody edited since: the [`MARKER`] line and a seal
/// that matches everything before it.
fn sealed(bytes: &[u8]) -> bool {
    let Some(rest) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.strip_suffix(SEAL_TAIL))
    else {
        return false;
    };
    let Some(at) = rest.rfind(SEAL_HEAD) else {
        return false;
    };
    let (body, digest) = (&rest[..at], &rest[at + SEAL_HEAD.len()..]);
    body.lines().any(|line| line == MARKER) && hash8(body) == digest
}

/// The state of a target from the read of its `SKILL.md` (`Ok(None)`: no such file). A file that cannot be read
/// cannot be proven ours, so it counts as `modified`.
pub fn classify(read: &io::Result<Option<Vec<u8>>>, current: &str) -> SkillState {
    match read {
        Ok(None) => SkillState::NotInstalled,
        Ok(Some(bytes)) if bytes == current.as_bytes() => SkillState::Installed,
        Ok(Some(bytes)) if sealed(bytes) => SkillState::UpdateAvailable,
        Ok(Some(_)) | Err(_) => SkillState::Modified,
    }
}

/// A `skill.*` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Status,
    Install(Option<SkillTarget>),
    Remove(Option<SkillTarget>),
}

impl Op {
    /// The targets the request covers, in reply order: one, or both when none is named.
    pub fn targets(self) -> &'static [SkillTarget] {
        match self {
            Op::Install(Some(SkillTarget::Claude)) | Op::Remove(Some(SkillTarget::Claude)) => &[SkillTarget::Claude],
            Op::Install(Some(SkillTarget::Agents)) | Op::Remove(Some(SkillTarget::Agents)) => &[SkillTarget::Agents],
            Op::Status | Op::Install(None) | Op::Remove(None) => &SkillTarget::ALL,
            Op::Install(Some(SkillTarget::Unknown)) | Op::Remove(Some(SkillTarget::Unknown)) => &[],
        }
    }
}

/// The skill root of `target`; its `SKILL.md` is [`FILE`] inside.
pub fn root(roots: &SkillRoots, target: SkillTarget) -> &Path {
    match target {
        SkillTarget::Claude => &roots.claude,
        SkillTarget::Agents => &roots.agents,
        // No request covers it ([`Op::targets`]).
        SkillTarget::Unknown => Path::new(""),
    }
}

/// The most a `SKILL.md` zookeepr wrote can hold (64 KiB, far above any stub); a longer file is someone else's and is
/// not read further.
pub const READ_LIMIT: u64 = 65_536;

/// Whether a file in `state` is a stub zookeepr wrote and nobody edited, so it may be replaced or deleted.
pub fn managed(state: SkillState) -> bool {
    matches!(state, SkillState::Installed | SkillState::UpdateAvailable)
}

/// What a request does to one target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do.
    Keep,
    /// Write this build's stub (temp file, then a rename that never replaces a file it did not prove ours).
    Write,
    /// Delete the stub, and its `zookeepr/` directory if then empty.
    Delete,
    /// A `modified` file: left as is, and the request fails with `conflict`.
    Conflict,
}

/// The step `op` takes for a target in `state`: install writes a missing or earlier stub, remove deletes a managed
/// one, and neither touches a `modified` file.
pub fn step(op: Op, state: SkillState) -> Step {
    match (op, state) {
        (Op::Status, _) => Step::Keep,
        (_, SkillState::Modified | SkillState::Unknown) => Step::Conflict,
        (Op::Install(_), SkillState::NotInstalled | SkillState::UpdateAvailable) => Step::Write,
        (Op::Remove(_), SkillState::Installed | SkillState::UpdateAvailable) => Step::Delete,
        (Op::Install(_), SkillState::Installed) | (Op::Remove(_), SkillState::NotInstalled) => Step::Keep,
    }
}

/// What a `Write` or `Delete` found when it acted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The file changed since it was read (created, edited or deleted); it was left as found.
    Changed,
}

/// Why a target was not brought to the requested state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Its `modified` file at `path` was left as is.
    Conflict(String),
    /// Writing or deleting `path` failed.
    Io { path: String, error: String },
}

/// A target's state after `step` from `before`, and its failure: `done` is the IO result of a `Write` or `Delete`
/// (ignored for the other steps), whose failure leaves the file as it was. A file that changed underneath is
/// reported `modified`, as a conflict.
pub fn settle(step: Step, before: SkillState, done: io::Result<Outcome>, path: &str) -> (SkillState, Option<Failure>) {
    match (step, done) {
        (Step::Keep, _) => (before, None),
        (Step::Conflict, _) => (before, Some(Failure::Conflict(path.to_owned()))),
        (Step::Write | Step::Delete, Ok(Outcome::Changed)) => {
            (SkillState::Modified, Some(Failure::Conflict(path.to_owned())))
        }
        (Step::Write, Ok(Outcome::Done)) => (SkillState::Installed, None),
        (Step::Delete, Ok(Outcome::Done)) => (SkillState::NotInstalled, None),
        (Step::Write | Step::Delete, Err(err)) => (
            before,
            Some(Failure::Io {
                path: path.to_owned(),
                error: err.to_string(),
            }),
        ),
    }
}

/// The answer once every target was processed: the rows, unless a target failed. A write or delete failure
/// (`internal`, the path in `hint`) outranks a `conflict`.
pub fn reply(targets: Vec<SkillRow>, failures: &[Failure]) -> Result<SkillStatus, ErrorBody> {
    let io = failures.iter().find_map(|failure| match failure {
        Failure::Io { path, error } => Some((path, error)),
        Failure::Conflict(_) => None,
    });
    if let Some((path, error)) = io {
        return Err(
            ErrorBody::new(ErrorCode::Internal, format!("cannot update the skill: {error}")).with_hint(path.clone()),
        );
    }
    if let Some(Failure::Conflict(path)) = failures.first() {
        return Err(ErrorBody::new(
            ErrorCode::Conflict,
            format!("{path} was edited or not written by zookeepr; it is left as is"),
        )
        .with_hint(format!("edit or delete {path} yourself")));
    }
    Ok(SkillStatus { targets })
}
