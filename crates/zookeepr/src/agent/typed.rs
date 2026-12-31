//! The session a harness's own session hook or extension reports (`agent.report_session`; D41, User decisions
//! 2026-12-19), what the terminal's record keeps of it, and what a lost terminal resumes: the agent the user typed into
//! a shell tab, and the conversation an agent tab shows since `/clear` or `/resume` ([`shown`]). Best effort: a report
//! that does not validate changes nothing, and a record that does not validate again at the next start leaves a plain
//! shell, or the session the tab was started with. Pure: the terminal registry stores the record.

use zookeepr_proto::agent::SessionReport;
use zookeepr_proto::model::{TermKind, TerminalRec, TypedAgent};

use super::harness::{self, Harness, SessionRef};
use super::options;
use crate::resume::plan::is_uuid;

/// The longest path a report may carry.
const MAX_PATH: usize = 4096;
/// The longest plain-word session id.
const MAX_ID: usize = 128;

/// Why a report was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    UnknownHarness,
    /// An id that is not the harness's kind (a canonical UUID or a plain word), or no session at all.
    BadSession,
    /// Not absolute, a `..` step, a control character, or too long.
    BadPath,
    /// Not above the last accepted report's sequence number.
    Stale,
    /// Of another agent, started inside the tab's own ([`nested`]).
    Nested,
}

impl Refused {
    pub fn message(self) -> &'static str {
        match self {
            Refused::UnknownHarness => "unknown harness",
            Refused::BadSession => "the session id is not valid for this harness",
            Refused::BadPath => "the session path is not a clean absolute path",
            Refused::Stale => "a newer session report was accepted already",
            Refused::Nested => "the session of an agent started inside this one is not the tab's",
        }
    }
}

/// A plain-word session id: a word that never reads as an option.
fn plain_id(id: &str) -> bool {
    id.len() <= MAX_ID
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Whether `id` names a session of `harness`: a canonical UUID where it uses them, else a plain word.
fn valid_id(harness: Harness, id: &str) -> bool {
    if harness.spec().uuid_sessions {
        is_uuid(id)
    } else {
        plain_id(id)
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
    // Every harness resumes by id, some by the session file too.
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
        options: Vec::new(),
    })
}

/// Whether `report`, for an agent tab that shows session `shown`, comes from another agent of the harness that runs inside
/// it, such as a `claude -p` it started. The tab's own agent starts once, with the id zookeepr gave it: only another process
/// starts up with another one. A harness that picks its ids itself tells the two apart by its environment.
pub fn nested(report: &SessionReport, shown: &str) -> bool {
    !shown.is_empty()
        && report.source.as_deref() == Some("startup")
        && report.session_id.as_deref() != Some(shown)
        && Harness::from_key(&report.harness).is_some_and(Harness::owns_session_id)
}

/// Whether `a` and `b` are one session of one harness.
fn same_session(a: &TypedAgent, b: &TypedAgent) -> bool {
    a.harness == b.harness && a.session_id == b.session_id && a.path == b.path
}

/// What the record keeps after the validated report `new`, given the one it holds (`current`): `new` replaces it
/// (a `/clear` or a fork starts another session), unless it is not newer. The same session reported again (the
/// resumed agent's own start) stays marked as resumed until its early window has passed. `options` are those of the
/// process that reports ([`super::options`]); where they are not known, the ones held for this harness stay. Held by the
/// agent's own word they may be another process's, and without any nobody knows them ([`options::unknown`]).
pub fn accept(
    current: Option<&TypedAgent>,
    new: TypedAgent,
    options: Option<Vec<String>>,
) -> Result<TypedAgent, Refused> {
    match current {
        Some(current) if current.seq >= new.seq => Err(Refused::Stale),
        current => Ok(TypedAgent {
            resumed: current.is_some_and(|current| current.resumed && same_session(current, &new)),
            options: options.unwrap_or_else(|| {
                let held = current.filter(|current| current.harness == new.harness);
                match held.map(|held| held.options.clone()) {
                    Some(held) if !options::are_told(&held) => held,
                    held => options::unknown(held.unwrap_or_default()),
                }
            }),
            ..new
        }),
    }
}

/// The harness of the record `typed`, what resumes its session, and its file when one was reported: a harness that resumes
/// from its session file uses the file. `None` when the record does not validate again.
fn checked(typed: &TypedAgent) -> Option<(Harness, SessionRef<'_>, Option<&str>)> {
    let harness = Harness::from_key(&typed.harness)?;
    let path = typed.path.as_deref().filter(|path| clean_path(path));
    let id = Some(typed.session_id.as_str()).filter(|id| valid_id(harness, id));
    let session = match (path, id) {
        (Some(path), _) if harness.resumes_by_path() => SessionRef::Path(path),
        (_, Some(id)) => SessionRef::Id(id),
        _ => return None,
    };
    Some((harness, session, path))
}

/// The table resume argv of the record `typed` ([`checked`]), followed by the options it was typed with, and the session
/// file it needs, if any: the file it resumes from must still exist, and any other's reported transcript too (an agent
/// quit before its first message has none, and its id resumes nothing). `is_dir` says whether a folder an option names
/// is still one.
pub fn resume_argv<'a>(
    typed: &'a TypedAgent,
    is_dir: &dyn Fn(&str) -> bool,
) -> Option<(Harness, Vec<String>, Option<&'a str>)> {
    let (harness, session, path) = checked(typed)?;
    if options::restriction_lost(&typed.options) {
        return None;
    }
    let mut argv = harness::typed_argv(harness, session)?;
    argv.extend(options::keep(harness, &typed.options, is_dir));
    Some((harness, argv, path))
}

/// `folder` as an option of an agent started in `cwd` names it.
pub fn from_cwd(cwd: &str, folder: &str) -> String {
    let drive = folder.as_bytes().get(1) == Some(&b':');
    if folder.starts_with(['/', '\\']) || drive {
        folder.to_owned()
    } else {
        format!("{cwd}/{folder}")
    }
}

/// The conversation of a terminal's agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session<'a> {
    pub harness: &'a str,
    /// Empty when only its file is known.
    pub id: &'a str,
    /// Its file, when the harness reported one.
    pub file: Option<&'a str>,
}

impl Session<'_> {
    /// Whether both are one conversation, wherever its two agents run.
    pub fn same(&self, other: &Session<'_>) -> bool {
        self.harness == other.harness
            && if self.id.is_empty() || other.id.is_empty() {
                self.file.is_some() && self.file == other.file
            } else {
                self.id == other.id
            }
    }
}

fn reported(rec: &TerminalRec) -> Option<Session<'_>> {
    let typed = rec.typed_agent.as_ref()?;
    let (_, _, file) = checked(typed)?;
    Some(Session {
        harness: &typed.harness,
        id: &typed.session_id,
        file,
    })
}

/// The session an agent tab shows since it left the one it was started with (`/clear`, `/resume`), as its harness's hook
/// reported it; `None` while it shows its own, and for every other terminal. Its id is on the tab's kind too ([`show`]): a
/// core of 0.1.0-alpha.4 resumes that one, and where it wrote another there the report is an old one. A kind holds UUIDs
/// only; Pi and omp may use other ids.
pub fn shown(rec: &TerminalRec) -> Option<Session<'_>> {
    let TermKind::Agent { harness, session_id } = &rec.kind else {
        return None;
    };
    reported(rec).filter(|session| session.harness == harness && (session.id == session_id || !is_uuid(session.id)))
}

/// Records that `rec`'s agent told `reported`, which its tab shows from now on, or its shell runs.
pub fn show(rec: &mut TerminalRec, reported: &TypedAgent) {
    if let TermKind::Agent { session_id, .. } = &mut rec.kind
        && is_uuid(&reported.session_id)
    {
        session_id.clone_from(&reported.session_id);
    }
    rec.typed_agent = Some(reported.clone());
}

/// The conversation `rec`'s agent has, in a tab of its own or typed into a shell; `None` when no session is known.
pub fn session(rec: &TerminalRec) -> Option<Session<'_>> {
    match &rec.kind {
        // A command that was lost came back as a shell, whatever its record keeps of it.
        TermKind::Shell | TermKind::Command { .. } => reported(rec),
        TermKind::Agent { harness, session_id } => shown(rec).or_else(|| {
            (!session_id.is_empty()).then_some(Session {
                harness,
                id: session_id,
                file: None,
            })
        }),
        TermKind::Unknown => None,
    }
}

#[cfg(test)]
#[path = "typed_tests.rs"]
mod tests;
