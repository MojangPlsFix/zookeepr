//! Worktree listing (M2.G3; D31 "always re-read from `git worktree list --porcelain`"): turns a refresh outcome
//! into the plain facts the workspace model applies. A successful listing replaces the project's worktrees
//! (vanished ones dropped, new ones appended, user order kept by the model); a failed or missing listing changes
//! nothing. Each parsed status becomes the worktree's [`GitStatus`]; a missing or malformed one keeps the last.
//! Pure.

use std::path::Path;

use zookeepr_proto::model::GitStatus;

use super::find;
use super::porcelain::{EntryKind, Status, Worktree};
use super::refresh::{Outcome, wants_status};
use super::script::Untracked;
use crate::model::{Head, Listed};

/// The main checkout of a listing: git always lists it first. `None` for an empty listing or a bare repository
/// (its first entry is the bare directory; bare layouts are deferred).
#[must_use]
pub fn main_checkout(listing: &[Worktree]) -> Option<&str> {
    listing.first().filter(|w| !w.bare).map(|w| w.path.as_str())
}

/// Puts the project's `root` where git lists the git directory of its main checkout ([`find::is_git_dir`]).
pub fn name_main(listing: &mut [Worktree], root: &str) {
    let main = listing.first_mut().filter(|w| !w.bare);
    if let Some(main) = main.filter(|w| find::is_git_dir(Path::new(&w.path))) {
        root.clone_into(&mut main.path);
    }
}

fn head(w: &Worktree) -> Head {
    match &w.branch {
        Some(full) => Head::Branch(full.strip_prefix("refs/heads/").unwrap_or(full).to_owned()),
        None => Head::Detached(w.head.clone().unwrap_or_default()),
    }
}

/// The model's view of a listing: every entry but a bare one, in listing order.
#[must_use]
pub fn listed(listing: &[Worktree]) -> Vec<Listed> {
    listing
        .iter()
        .filter(|w| !w.bare)
        .map(|w| Listed {
            path: w.path.clone(),
            head: head(w),
            locked: w.locked.clone(),
            prunable: w.prunable.clone(),
        })
        .collect()
}

/// The counts of a G5 by the acceptance definitions: staged (index side) and unstaged (work-tree side) of
/// changed and renamed entries, conflicts, untracked files (unknown under `-uno`); ignored files never count.
/// Ahead/behind are against the upstream only, 0 without one. `checked_at_ms` is the scan's wall time.
#[must_use]
pub fn status(s: &Status, untracked: Untracked, checked_at_ms: u64) -> GitStatus {
    let mut out = GitStatus {
        upstream: s.upstream.clone(),
        checked_at_ms,
        ..GitStatus::default()
    };
    (out.ahead, out.behind) = s.ahead_behind.unwrap_or_default();
    let mut loose = 0;
    for e in &s.entries {
        match e.kind {
            EntryKind::Changed | EntryKind::Renamed { .. } => {
                out.staged += u32::from(e.xy[0] != b'.');
                out.unstaged += u32::from(e.xy[1] != b'.');
            }
            EntryKind::Unmerged => out.conflicted += 1,
            EntryKind::Untracked => loose += 1,
            EntryKind::Ignored => {}
        }
    }
    out.untracked = (untracked == Untracked::Normal).then_some(loose);
    out
}

/// What one refresh tells the model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// The listing, when it succeeded.
    pub listed: Option<Vec<Listed>>,
    /// The new status of each worktree path: parsed from git, or `None` for a listed worktree that can have
    /// none (prunable: its directory is gone).
    pub statuses: Vec<(String, Option<GitStatus>)>,
}

/// The lock reason `git worktree add` holds while it is still creating a worktree.
pub const INITIALIZING: &str = "initializing";

/// Whether a listing caught a `git worktree add` midway (a worktree locked `initializing`, its HEAD not yet set):
/// that entry is transient, so the project is listed again.
#[must_use]
pub fn initializing(listed: &[Listed]) -> bool {
    listed.iter().any(|w| w.locked.as_deref() == Some(INITIALIZING))
}

/// The facts of a refresh outcome scanned at `now_ms`.
#[must_use]
pub fn facts(outcome: &Outcome, now_ms: u64) -> Facts {
    let parsed = outcome
        .batch
        .status
        .iter()
        .filter_map(|(path, s)| Some((path.clone(), Some(status(s.as_ref()?, outcome.untracked, now_ms)))));
    let gone = outcome
        .batch
        .worktrees
        .iter()
        .flatten()
        .filter(|w| !w.bare && !wants_status(w))
        .map(|w| (w.path.clone(), None));
    Facts {
        listed: outcome.batch.worktrees.as_deref().map(listed),
        statuses: parsed.chain(gone).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::porcelain::{Batch, StatusEntry};

    #[test]
    fn an_add_in_progress_is_initializing() {
        let entry = |locked: Option<&str>| Listed {
            path: "/w".into(),
            head: Head::Detached("0".repeat(40)),
            locked: locked.map(str::to_owned),
            prunable: None,
        };
        assert!(initializing(&[entry(None), entry(Some("initializing"))]));
        assert!(!initializing(&[entry(None), entry(Some("usb")), entry(Some(""))]));
        assert!(!initializing(&[]));
    }

    fn wt(path: &str) -> Worktree {
        Worktree {
            path: path.to_owned(),
            head: Some("abc".to_owned()),
            ..Worktree::default()
        }
    }

    fn entry(kind: EntryKind, xy: &[u8; 2]) -> StatusEntry {
        StatusEntry {
            kind,
            xy: *xy,
            path: "p".to_owned(),
        }
    }

    #[test]
    fn the_main_checkout_is_the_first_non_bare_entry() {
        assert_eq!(main_checkout(&[wt("/r"), wt("/w")]), Some("/r"));
        let bare = Worktree {
            bare: true,
            ..wt("/r.git")
        };
        assert_eq!(main_checkout(&[bare, wt("/w")]), None);
        assert_eq!(main_checkout(&[]), None);
    }

    #[test]
    fn listing_maps_heads_locks_and_prunes_and_skips_bare() {
        let branch = Worktree {
            branch: Some("refs/heads/feat/login".to_owned()),
            locked: Some("on usb".to_owned()),
            ..wt("/a")
        };
        let detached = Worktree {
            detached: true,
            prunable: Some("gone".to_owned()),
            ..wt("/b")
        };
        let odd = Worktree {
            branch: Some("weird".to_owned()),
            head: None,
            ..wt("/c")
        };
        let headless = Worktree { head: None, ..wt("/d") };
        let bare = Worktree { bare: true, ..wt("/e") };
        let out = listed(&[branch, detached, odd, headless, bare]);
        assert_eq!(
            out,
            vec![
                Listed {
                    path: "/a".into(),
                    head: Head::Branch("feat/login".into()),
                    locked: Some("on usb".into()),
                    prunable: None
                },
                Listed {
                    path: "/b".into(),
                    head: Head::Detached("abc".into()),
                    locked: None,
                    prunable: Some("gone".into())
                },
                Listed {
                    path: "/c".into(),
                    head: Head::Branch("weird".into()),
                    locked: None,
                    prunable: None
                },
                Listed {
                    path: "/d".into(),
                    head: Head::Detached(String::new()),
                    locked: None,
                    prunable: None
                },
            ]
        );
    }

    #[test]
    fn status_counts_follow_the_definitions() {
        let s = Status {
            oid: Some("x".into()),
            head: Some("feat/login".into()),
            upstream: Some("origin/feat/login".into()),
            ahead_behind: Some((2, 1)),
            entries: vec![
                entry(EntryKind::Changed, b"M."),
                entry(EntryKind::Changed, b".M"),
                entry(EntryKind::Changed, b"MM"),
                entry(EntryKind::Renamed { orig: "o".into() }, b"R."),
                entry(EntryKind::Changed, b"A."),
                entry(EntryKind::Unmerged, b"UU"),
                entry(EntryKind::Untracked, b"??"),
                entry(EntryKind::Untracked, b"??"),
                entry(EntryKind::Ignored, b"!!"),
            ],
        };
        assert_eq!(
            status(&s, Untracked::Normal, 7),
            GitStatus {
                upstream: Some("origin/feat/login".into()),
                ahead: 2,
                behind: 1,
                staged: 4,
                unstaged: 2,
                untracked: Some(2),
                conflicted: 1,
                checked_at_ms: 7,
                lines: None,
            }
        );
        let uno = status(&s, Untracked::No, 7);
        assert_eq!((uno.untracked, uno.staged), (None, 4));
        let clean = status(&Status::default(), Untracked::Normal, 0);
        assert_eq!(
            clean,
            GitStatus {
                untracked: Some(0),
                ..GitStatus::default()
            }
        );
    }

    #[test]
    fn facts_keep_failed_sections_out() {
        let ok = Status {
            ahead_behind: Some((0, 3)),
            ..Status::default()
        };
        let gone = Worktree {
            prunable: Some("gitdir file points to non-existent location".into()),
            ..wt("/p")
        };
        let bare = Worktree { bare: true, ..wt("/b") };
        let outcome = Outcome {
            batch: Batch {
                worktrees: Some(vec![wt("/r"), wt("/w"), gone, bare]),
                refs: None,
                status: vec![("/r".into(), Some(ok)), ("/w".into(), None)],
            },
            untracked: Untracked::No,
        };
        let f = facts(&outcome, 5);
        assert_eq!(f.listed.as_ref().map(Vec::len), Some(3));
        assert_eq!(f.statuses.len(), 2, "{:?}", f.statuses);
        assert_eq!(f.statuses[0].0, "/r");
        let r = f.statuses[0].1.as_ref().unwrap();
        assert_eq!((r.behind, r.untracked, r.checked_at_ms), (3, None, 5));
        assert_eq!(
            f.statuses[1],
            ("/p".to_owned(), None),
            "a prunable worktree has no status"
        );
        let failed = Outcome {
            batch: Batch::default(),
            untracked: Untracked::Normal,
        };
        assert_eq!(facts(&failed, 1), Facts::default());
    }
}
