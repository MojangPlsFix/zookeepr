//! In which folders of its harness the agent of a terminal has its conversation: those its terminal was started with
//! ([`TerminalRec::folders`]), whatever the user's own variables say now. Everything that looks for the conversation of a
//! terminal, and everything that brings one back, asks here.

use std::path::Path;

use zookeepr_proto::model::TerminalRec;
use zookeepr_proto::variables::Named;

use super::returns::transcript;
use crate::agent::harness::{Harness, session_file};
use crate::ipc::server::Shared;

/// Those of its start; those of now, where nobody knows them.
fn of_start(shared: &Shared, rec: &TerminalRec) -> Named {
    let now = || shared.terminals.folders(rec.worktree.as_str(), &shared.prefs_now().0);
    rec.folders.clone().unwrap_or_else(now)
}

/// Where the conversation of `rec` may be: in the folders of its start; in those of now, for a terminal that a build started
/// which did not write them down; and in the login shell's, whose own settings may have had the last word.
fn candidates(shared: &Shared, rec: &TerminalRec) -> [Named; 3] {
    let now = shared.terminals.folders(rec.worktree.as_str(), &shared.prefs_now().0);
    [of_start(shared, rec), now, Named::new()]
}

/// Whether the file of session `id` of `rec`'s agent, started in `cwd`, is there, and with which folders; `None` when zookeepr
/// cannot tell.
fn find(shared: &Shared, rec: &TerminalRec, harness: Harness, cwd: &str, id: &str) -> (Option<bool>, Named) {
    let of_start = || of_start(shared, rec);
    let Some(kept) = harness.spec().transcript else {
        return (None, of_start());
    };
    let mut there = Some(false);
    for (at, folders) in candidates(shared, rec).into_iter().enumerate() {
        let Some(roots) = shared.setup.terminal_roots(&folders, cwd) else {
            return (None, of_start());
        };
        let config = (kept.dir)(&roots);
        let Some(file) = session_file(harness, config, cwd, id) else {
            return (None, of_start());
        };
        match transcript(harness, &file) {
            Some(true) => return (Some(true), folders),
            // The folder it was started with is gone, or on a disk that is not there: that is no session without a message.
            Some(false) if at > 0 || folders.is_empty() || config.is_dir() => {}
            _ => there = None,
        }
    }
    (there, of_start())
}

/// Whether the session file of `id` is there ([`find`]).
pub(super) fn on_disk(shared: &Shared, rec: &TerminalRec, harness: Harness, cwd: &str, id: &str) -> Option<bool> {
    find(shared, rec, harness, cwd, id).0
}

/// The folders `rec`'s agent comes back with in `cwd` to its session `id`, whose file it reported as `file`.
pub(super) fn of(
    shared: &Shared,
    rec: &TerminalRec,
    harness: Harness,
    cwd: &str,
    (id, file): (&str, Option<&str>),
) -> Named {
    let (Some(kept), Some(file)) = (harness.spec().transcript, file) else {
        return find(shared, rec, harness, cwd, id).1;
    };
    let holds = |folders: &Named| {
        let roots = shared.setup.terminal_roots(folders, cwd);
        roots.is_some_and(|roots| Path::new(file).starts_with((kept.dir)(&roots)))
    };
    let mut candidates = candidates(shared, rec).into_iter();
    candidates.find(holds).unwrap_or_else(|| of_start(shared, rec))
}
