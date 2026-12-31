//! What a resume finds on this system for an agent that still runs ([`crate::resume::returns`]).

use std::io::ErrorKind;
use std::path::Path;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermKind, TermState, TerminalRec};
use zookeepr_proto::terminal::{options_unknown_note, restriction_note, unsupported_note};

use super::{Real, folders};
use crate::agent::harness::{Harness, no_longer};
use crate::agent::options;
use crate::ipc::server::Shared;
use crate::resume::plan::{self, Decision, Gate, Reported, Respawn, World};
use crate::resume::returns::{self, Back};

/// Whether the session file `path` is there, where its harness names it or, for one with a directory per project, in
/// another's: Claude Code keeps a conversation of another worktree (`/resume`) or one moved with `/cd` in that one's, names
/// the file it would have here all the same, and finds the id from anywhere (2.1.357).
pub(super) fn transcript(harness: Harness, path: &Path) -> Option<bool> {
    match is_file(path) {
        Some(false) if harness.missing_transcript_is_fresh() => in_another_project(path),
        there => there,
    }
}

fn in_another_project(path: &Path) -> Option<bool> {
    let (Some(projects), Some(name)) = (path.parent().and_then(Path::parent), path.file_name()) else {
        return Some(false);
    };
    match projects.read_dir() {
        Ok(mut projects) => Some(projects.any(|project| project.is_ok_and(|dir| dir.path().join(name).is_file()))),
        Err(err) if err.kind() == ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Whether `path` is a file; `None` when it cannot be told.
fn is_file(path: &Path) -> Option<bool> {
    match path.metadata() {
        Ok(metadata) => Some(metadata.is_file()),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Some(false),
        Err(_) => None,
    }
}

/// [`Real`], where the program that reported a record runs.
struct Running<'a>(Real<'a>);

impl World for Running<'_> {
    fn is_dir(&self, path: &str) -> bool {
        self.0.is_dir(path)
    }
    fn transcript(&self, harness: Harness, path: &str) -> Option<bool> {
        self.0.transcript(harness, path)
    }
    fn is_worktree(&self, path: &str) -> bool {
        self.0.is_worktree(path)
    }
    fn alive(&self, _rec: &TerminalRec) -> bool {
        false
    }
    fn home(&self) -> &str {
        self.0.home()
    }
    fn reported(&self, rec: &TerminalRec) -> Option<Reported> {
        self.0.record(rec)
    }
}

/// The terminals of `running` whose agent, ended now, comes back under the gate in force, and what as.
pub(crate) fn returning(shared: &Shared, running: &[TerminalRec]) -> Vec<(TerminalId, Harness, Back)> {
    under(shared, running, shared.resumer.gate(shared))
}

/// [`returning`] under `gate`.
pub(super) fn under(shared: &Shared, running: &[TerminalRec], gate: Gate) -> Vec<(TerminalId, Harness, Back)> {
    let on_disk = |rec: &TerminalRec, harness, cwd: &str, id: &str| folders::on_disk(shared, rec, harness, cwd, id);
    let settings = shared.prefs_now().0;
    let inside = |argv: &[String], cwd: &str| shared.terminals.runs_inside(argv, cwd, &settings);
    let starts = |rec: &TerminalRec, respawn: &Respawn| {
        let starts = match respawn {
            Respawn::Typed { harness, argv, cwd } => shared
                .agents
                .typed_resume(*harness, argv.clone())
                .is_some_and(|argv| inside(&argv, cwd)),
            Respawn::Reported {
                argv,
                cwd,
                in_shell: true,
                ..
            } => program_there(shared, respawn) && inside(argv, cwd),
            _ => program_there(shared, respawn),
        };
        starts && freer(shared, rec, respawn).is_none()
    };
    returns::returning(running, gate, &Running(Real::of(shared)), &on_disk, &starts)
}

/// Whether the program that `respawn` runs is there; a reported command of another name than its harness's counts as it.
fn program_there(shared: &Shared, respawn: &Respawn) -> bool {
    if let Respawn::Reported { argv, .. } = respawn {
        let program = argv.first().map_or("", String::as_str);
        if Path::new(program).is_absolute() {
            return crate::pty::executable(Path::new(program));
        }
        if respawn.harness().is_none_or(|harness| harness.program() != program) {
            return true;
        }
    }
    let harness = respawn.harness();
    harness.is_none_or(|harness| shared.agents.locate(harness).is_some())
}

/// Why the agent of `rec` cannot start again: its program is gone.
pub(super) fn uninstalled(shared: &Shared, rec: &TerminalRec) -> Option<ErrorBody> {
    let Decision::Respawn(respawn) = plan::decide(&returns::lost(rec), &Running(Real::of(shared))) else {
        return None;
    };
    if program_there(shared, &respawn) {
        return None;
    }
    let program = match &respawn {
        Respawn::Reported { argv, .. } => argv.first()?,
        _ => respawn.harness()?.program(),
    };
    Some(ErrorBody::new(
        ErrorCode::HarnessNotFound,
        format!("{program} was not found on this environment's PATH, so the agent keeps running"),
    ))
}

/// Why the running agent of `rec` would have more access than now when it came back as `respawn`. An agent tab's options are
/// those of its launch, which every resume repeats; those of one typed by hand are its process's.
fn freer(shared: &Shared, rec: &TerminalRec, respawn: &Respawn) -> Option<&'static str> {
    if matches!(rec.kind, TermKind::Agent { .. }) {
        return kept_from(rec);
    }
    let (harness, argv) = match respawn {
        Respawn::Typed { harness, argv, .. } => (*harness, argv),
        Respawn::Reported { harness, argv, .. } => ((*harness)?, argv),
        _ => return None,
    };
    let had = shared.terminals.front_options(&rec.id, harness);
    options::unrepeatable(had.as_deref()).or_else(|| {
        let args = options::arguments(harness, argv).unwrap_or_default();
        options::loses_restriction(harness, &had?, args).then_some(options::LOST)
    })
}

/// What the shell `rec` says that comes back without its agent: its harness is no longer supported, or a restriction would be
/// gone.
pub(super) fn left_out(shared: &Shared, rec: &TerminalRec) -> Option<String> {
    let typed = rec.typed_agent.as_ref();
    let without = match typed.map(|typed| (typed, Harness::from_key(&typed.harness))) {
        Some((typed, None)) => return Some(unsupported_note(&no_longer(&typed.harness))),
        Some((typed, Some(harness))) if options::restriction_lost(&typed.options) => Some(harness),
        _ => plan::left_behind(rec, &Real::of(shared)),
    };
    without.map(|harness| restriction_note(harness.name()))
}

/// What the terminal of `rec` says above its agent of `harness` when nobody knows all the options it was started with.
pub(super) fn options_note(rec: &TerminalRec, harness: Harness) -> Option<String> {
    let unknown = match (&rec.kind, &rec.typed_agent) {
        (TermKind::Agent { .. }, _) => rec.argv.is_empty(),
        (_, Some(typed)) => typed.harness == harness.key() && options::are_unknown(&typed.options),
        _ => false,
    };
    unknown.then(|| options_unknown_note(harness.name()))
}

/// The same above the command that its agent of `harness` reported for its resume (OSC 7577), whose options were read then.
pub(super) fn reported_note(shared: &Shared, rec: &TerminalRec, harness: Harness) -> Option<String> {
    let held = || {
        let typed = rec.typed_agent.as_ref();
        typed.is_some_and(|typed| typed.harness == harness.key() && !options::are_unknown(&typed.options))
    };
    let read = || {
        Real::of(shared)
            .record(rec)
            .is_some_and(|reported| reported.options.is_some())
    };
    if matches!(rec.kind, TermKind::Agent { .. }) {
        return options_note(rec, harness);
    }
    (!held() && !read()).then(|| options_unknown_note(harness.name()))
}

/// Why the agent of tab `rec` does not come back at all ([`plan::RESTRICTION_LOST`]).
pub(super) fn kept_from(rec: &TerminalRec) -> Option<&'static str> {
    let TermKind::Agent { harness, .. } = &rec.kind else {
        return None;
    };
    options::repeated(Harness::from_key(harness)?, &rec.argv, &|_| true).err()
}

/// Why the agent of `rec` is not restarted: it would come back with more access than it has, or not at all for that.
pub(crate) fn refusal(shared: &Shared, rec: &TerminalRec) -> Option<&'static str> {
    let rec = returns::lost(rec);
    let respawn = match plan::decide(&rec, &Running(Real::of(shared))) {
        Decision::Respawn(respawn) => respawn,
        Decision::Stop(plan::RESTRICTION_LOST) => return kept_from(&rec),
        Decision::Stop(_) => return None,
    };
    let left_out = || {
        let typed = rec.typed_agent.as_ref().filter(|_| !respawn.is_agent())?;
        options::restriction_lost(&typed.options).then_some(options::LOST)
    };
    freer(shared, &rec, &respawn).or_else(left_out)
}

/// Whether terminal `id`'s agent of `harness`, ended now, comes back under `gate` with its session or has none yet, going by the records
/// as they are: asked under the terminal's lock, right before its end ([`crate::term::registry::Terminals::suspend`]). The
/// ones that ended before it count, so of two shells with one session only one ends.
pub(super) fn returns_now(shared: &Shared, id: &TerminalId, harness: Harness, gate: Gate) -> bool {
    let mut records = shared.terminals.records();
    records.retain(|rec| matches!(rec.state, TermState::Running | TermState::Pending));
    let mut back = under(shared, &records, gate).into_iter();
    back.any(|(other, of, _)| other == *id && of == harness)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-RESUME-40
    #[test]
    fn a_transcript_is_found_in_another_projects_directory() {
        let root = std::env::temp_dir().join(format!("zkr{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let named = root.join("-w-tab").join("u.jsonl");
        let there = |harness| transcript(harness, &named);
        assert_eq!(there(Harness::Claude), Some(false), "no store yet");
        std::fs::create_dir_all(root.join("-w-other")).expect("a project");
        std::fs::write(root.join("-w-other").join("v.jsonl"), "").expect("another session");
        assert_eq!(there(Harness::Claude), Some(false));
        std::fs::write(root.join("-w-other").join("u.jsonl"), "").expect("the session");
        assert_eq!(there(Harness::Claude), Some(true));
        assert_eq!(there(Harness::Pi), Some(false), "it opens the file it named");
        let _ = std::fs::remove_dir_all(&root);
    }
}
