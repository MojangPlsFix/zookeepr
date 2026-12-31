//! The notes of closed tabs (`workspace.json` `closed`, the last closed last): what is kept of a tab that is closed,
//! how many and how long, and which of them can still be opened. Pure.

use std::collections::HashSet;
use zookeepr_proto::closed::{ClosedLimits, ClosedRec, ClosedTab};

use zookeepr_proto::model::{AgentStatus, EnvPath, TermId, TermKind, TermState, TerminalRec};

use crate::agent::harness::{Harness, name_of};
use crate::agent::launch::start_flags;
use crate::agent::options;

const DAY_MS: u64 = 86_400_000;

/// The note of the tab `rec` closed at `now_ms`: its session or folder, not its program. A command's tab comes back as a
/// shell, and no command line is kept but an agent's: whole when it holds no prompt, as a session with nothing to resume
/// starts with it, else the options that a resume repeats alone. `None` for a kind this build does not know.
pub fn note(rec: &TerminalRec, now_ms: u64) -> Option<ClosedRec> {
    let (kind, argv) = match &rec.kind {
        TermKind::Shell | TermKind::Command { .. } => (TermKind::Shell, Vec::new()),
        TermKind::Agent { harness, .. } => {
            let argv = Harness::from_key(harness).map(|harness| match start_flags(harness, &rec.argv) {
                Some(_) => rec.argv.clone(),
                None => {
                    // What cannot be repeated is said when the tab is opened again.
                    let mut argv = options::repeated(harness, &rec.argv, &|_| true)
                        .unwrap_or_else(|_| vec![options::RESTRICTION_LOST.to_owned()]);
                    // Alone when there is nothing to repeat: without it nobody would know.
                    argv.insert(0, harness.program().to_owned());
                    argv
                }
            });
            (rec.kind.clone(), argv.unwrap_or_default())
        }
        TermKind::Unknown => return None,
    };
    Some(ClosedRec {
        closed_ms: now_ms,
        terminal: TerminalRec {
            input_left: None,
            id: rec.id.clone(),
            worktree: rec.worktree.clone(),
            kind,
            argv,
            start_cwd: rec.start_cwd.clone(),
            last_cwd: rec.last_cwd.clone(),
            title_user: rec.title_user.clone(),
            size: rec.size,
            state: TermState::Lost,
            status: AgentStatus::default(),
            created_by: rec.created_by.clone(),
            pid_start: None,
            retry: None,
            session_ambiguous: rec.session_ambiguous,
            typed_agent: rec.typed_agent.clone().map(|typed| zookeepr_proto::model::TypedAgent {
                resumed: false,
                ..typed
            }),
            quiet: rec.quiet,
            unread_hold: false,
            pinned: rec.pinned,
            pinned_here: false,
            program: rec.program.clone(),
            folders: rec.folders.clone(),
            style: rec.style.clone(),
        },
    })
}

/// Drops the notes older than `limits.days` and all but the last `limits.tabs`.
pub fn prune(closed: &mut Vec<ClosedRec>, now_ms: u64, limits: ClosedLimits) {
    let oldest = now_ms.saturating_sub(u64::from(limits.days).saturating_mul(DAY_MS));
    closed.retain(|note| note.closed_ms >= oldest);
    let over = closed.len().saturating_sub(limits.tabs as usize);
    closed.drain(..over);
}

/// The folder `note` comes back in: where it was last, else where it started, else its worktree; `None` when the
/// worktree's folder is gone. `is_dir` says what is a folder now.
pub fn folder<'a>(note: &'a ClosedRec, is_dir: &dyn Fn(&str) -> bool) -> Option<&'a str> {
    let rec = &note.terminal;
    if !is_dir(rec.worktree.as_str()) {
        return None;
    }
    let last = rec.last_cwd.as_ref().map(|cwd| cwd.as_str());
    let order = match rec.kind {
        // An agent's session belongs to the folder it started in.
        TermKind::Agent { .. } => [Some(rec.start_cwd.as_str()), last],
        _ => [last, Some(rec.start_cwd.as_str())],
    };
    let found = order.into_iter().flatten().find(|cwd| is_dir(cwd));
    Some(found.unwrap_or(rec.worktree.as_str()))
}

/// The harness whose conversation `rec` comes back with.
fn harness(rec: &TerminalRec) -> Option<&str> {
    match &rec.kind {
        TermKind::Agent { harness, .. } => Some(harness),
        _ => rec.typed_agent.as_ref().map(|typed| typed.harness.as_str()),
    }
}

/// What the tab of `rec` is called while nothing of its program is known: its own name, its agent's, else that of `folder`.
pub(crate) fn title_of(rec: &TerminalRec, folder: &str) -> String {
    let named = harness(rec).map(name_of);
    let title = rec.title_user.as_deref().or(named);
    title.unwrap_or_else(|| last_part(folder)).to_owned()
}

/// The name of the folder `path`.
pub(crate) fn last_part(path: &str) -> &str {
    let mut parts = path.rsplit(['/', '\\']);
    parts.find(|part| !part.is_empty()).unwrap_or(path)
}

/// `note` as `terminal.closed` tells it; `None` when it cannot be opened.
fn row(note: &ClosedRec, is_dir: &dyn Fn(&str) -> bool, listed: &HashSet<EnvPath>) -> Option<ClosedTab> {
    let cwd = folder(note, is_dir)?.to_owned();
    let rec = &note.terminal;
    let harness = harness(rec);
    Some(ClosedTab {
        id: rec.id.clone(),
        title: title_of(rec, &cwd),
        worktree: rec.worktree.0.clone(),
        harness: harness.map(str::to_owned),
        cwd,
        closed_ms: note.closed_ms,
        off_list: !listed.contains(&rec.worktree),
        style: rec.style.clone(),
    })
}

/// The closed tabs `notes`, the last closed first, but for those without a folder; `listed`: the worktrees in the list.
pub fn rows(notes: &[ClosedRec], is_dir: &dyn Fn(&str) -> bool, listed: &HashSet<EnvPath>) -> Vec<ClosedTab> {
    let rows = notes.iter().rev();
    rows.filter_map(|note| row(note, is_dir, listed)).collect()
}

/// The note `terminal.reopen` opens: the one of tab `id`, else the last closed one whose worktree is there and in the list.
pub fn choose<'a>(
    notes: &'a [ClosedRec],
    id: Option<&TermId>,
    is_dir: &dyn Fn(&str) -> bool,
    listed: &HashSet<EnvPath>,
) -> Option<&'a ClosedRec> {
    let mut last_first = notes.iter().rev();
    last_first.find(|note| {
        let rec = &note.terminal;
        let meant = id.map_or_else(|| listed.contains(&rec.worktree), |id| rec.id == *id);
        meant && folder(note, is_dir).is_some()
    })
}

#[cfg(test)]
#[path = "closed_tests.rs"]
mod tests;
