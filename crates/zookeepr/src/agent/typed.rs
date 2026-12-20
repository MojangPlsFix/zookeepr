//! A harness agent the user typed into a shell tab (D41, User decisions 2026-12-19): the session its harness's own
//! session hook or extension reports (`agent.report_session`), what the terminal's record keeps of it, and what a
//! lost shell resumes. Best effort: a report that does not validate changes nothing, and a record that does not
//! validate again at the next start leaves a plain shell. Pure: the terminal registry stores the record.

use zookeepr_proto::agent::SessionReport;
use zookeepr_proto::model::TypedAgent;

use super::harness::{self, Harness, SessionRef};
use crate::resume::plan::is_uuid;

/// The longest path a report may carry.
const MAX_PATH: usize = 4096;
/// The longest omp or Pi session id.
const MAX_ID: usize = 128;

/// Why a report was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    UnknownHarness,
    /// A Claude Code or Codex id that is not a canonical UUID, an omp or Pi id that is not a plain word, or no
    /// session at all.
    BadSession,
    /// Not absolute, a `..` step, a control character, or too long.
    BadPath,
    /// Not above the last accepted report's sequence number.
    Stale,
}

impl Refused {
    pub fn message(self) -> &'static str {
        match self {
            Refused::UnknownHarness => "unknown harness",
            Refused::BadSession => "the session id is not valid for this harness",
            Refused::BadPath => "the session path is not a clean absolute path",
            Refused::Stale => "a newer session report was accepted already",
        }
    }
}

/// An omp or Pi session id: a word that never reads as an option.
fn plain_id(id: &str) -> bool {
    id.len() <= MAX_ID
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Whether `id` names a session of `harness`: Claude Code and Codex use canonical UUIDs.
fn valid_id(harness: Harness, id: &str) -> bool {
    if harness.resumes_by_path() {
        plain_id(id)
    } else {
        is_uuid(id)
    }
}

/// Whether `path` is a clean absolute path, POSIX (`/…`) or Windows (`C:\…`, `\\server\…`): no `..` step, no
/// control character, at most [`MAX_PATH`] bytes.
pub fn clean_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let absolute = bytes.first() == Some(&b'/')
        || path.starts_with(r"\\")
        || (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/'));
    absolute
        && bytes.len() <= MAX_PATH
        && !path.chars().any(char::is_control)
        && !path.split(['/', '\\']).any(|step| step == "..")
}

/// The record a valid `report` stands for, or why it is refused (its terminal is checked by the caller).
pub fn validate(report: &SessionReport) -> Result<TypedAgent, Refused> {
    let harness = Harness::from_key(&report.harness).ok_or(Refused::UnknownHarness)?;
    let id = report.session_id.as_deref().filter(|id| !id.is_empty());
    if id.is_some_and(|id| !valid_id(harness, id)) {
        return Err(Refused::BadSession);
    }
    let path = report.path.as_deref().filter(|path| !path.is_empty());
    if path.is_some_and(|path| !clean_path(path)) {
        return Err(Refused::BadPath);
    }
    // Claude Code and Codex resume by id; omp and Pi by either.
    let resumable = id.is_some() || (path.is_some() && harness.resumes_by_path());
    if !resumable {
        return Err(Refused::BadSession);
    }
    Ok(TypedAgent {
        harness: harness.key().to_owned(),
        session_id: id.unwrap_or_default().to_owned(),
        path: path.map(str::to_owned),
        seq: report.seq,
        resumed: false,
    })
}

/// Whether `a` and `b` are one session of one harness.
fn same_session(a: &TypedAgent, b: &TypedAgent) -> bool {
    a.harness == b.harness && a.session_id == b.session_id && a.path == b.path
}

/// What the record keeps after the validated report `new`, given the one it holds (`current`): `new` replaces it
/// (a `/clear` or a fork starts another session), unless it is not newer. The same session reported again (the
/// resumed agent's own start) stays marked as resumed until its early window has passed.
pub fn accept(current: Option<&TypedAgent>, new: TypedAgent) -> Result<TypedAgent, Refused> {
    match current {
        Some(current) if current.seq >= new.seq => Err(Refused::Stale),
        Some(current) => Ok(TypedAgent {
            resumed: current.resumed && same_session(current, &new),
            ..new
        }),
        None => Ok(new),
    }
}

/// The table resume argv of the record `typed` and the session file it needs, if any: a harness that resumes from
/// its session file uses the file when one was reported (it must still exist then); a Claude Code or Codex
/// transcript must exist too when one was reported (an agent quit before its first message has none, and its id
/// resumes nothing). `None` when the record does not validate again.
pub fn resume_argv(typed: &TypedAgent) -> Option<(Harness, Vec<String>, Option<&str>)> {
    let harness = Harness::from_key(&typed.harness)?;
    let path = typed.path.as_deref().filter(|path| clean_path(path));
    let id = Some(typed.session_id.as_str()).filter(|id| valid_id(harness, id));
    let session = match (path, id) {
        (Some(path), _) if harness.resumes_by_path() => SessionRef::Path(path),
        (_, Some(id)) => SessionRef::Id(id),
        _ => return None,
    };
    Some((harness, harness::typed_argv(harness, session)?, path))
}

#[cfg(test)]
#[path = "typed_tests.rs"]
mod tests;
