//! `worktree.branches` (M2.P9; D33a): the sources a new worktree can start from, from G3 and G4: every local branch
//! (with the worktree it is checked out in, wherever that is) and every `origin` branch, each with its upstream
//! counters and tip age. Local branches come first, newest commit first within each kind. Pure.

use zookeepr_proto::ids::WorktreeId;
use zookeepr_proto::worktree::BranchInfo;

use super::branch_of;
use crate::git::porcelain::{RefRow, Worktree};
use crate::git::resolve::{HEADS, ORIGIN};

/// The branches of G4 `refs`, local ones joined with the worktree of `listing` they are checked out in; `id_of`
/// names a listed worktree path.
pub fn branches(listing: &[Worktree], refs: &[RefRow], id_of: impl Fn(&str) -> Option<WorktreeId>) -> Vec<BranchInfo> {
    let mut out: Vec<BranchInfo> = refs
        .iter()
        .filter_map(|row| {
            let (name, remote) = match row.refname.strip_prefix(HEADS) {
                Some(local) => (local.to_owned(), false),
                None => {
                    let remote = row.refname.strip_prefix(ORIGIN).filter(|b| *b != "HEAD")?;
                    (format!("origin/{remote}"), true)
                }
            };
            let worktree = listing
                .iter()
                .filter(|_| !remote)
                .find(|w| branch_of(w) == Some(name.as_str()))
                .and_then(|w| id_of(&w.path));
            let up = row.upstream.as_ref();
            Some(BranchInfo {
                name,
                remote,
                worktree,
                upstream: up.filter(|u| !u.gone).map(|u| u.name.clone()),
                ahead: up.map_or(0, |u| u.ahead),
                behind: up.map_or(0, |u| u.behind),
                committed_ms: row
                    .committer_unix
                    .and_then(|s| u64::try_from(s).ok())
                    .map(|s| s.saturating_mul(1000)),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.remote
            .cmp(&b.remote)
            .then(b.committed_ms.cmp(&a.committed_ms))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::porcelain::Upstream;

    fn row(refname: &str, upstream: Option<(&str, bool, u32, u32)>, date: Option<i64>) -> RefRow {
        RefRow {
            refname: refname.into(),
            upstream: upstream.map(|(name, gone, ahead, behind)| Upstream {
                name: name.into(),
                gone,
                ahead,
                behind,
            }),
            committer_unix: date,
        }
    }

    fn wt(path: &str, branch: &str) -> Worktree {
        Worktree {
            path: path.into(),
            branch: Some(format!("refs/heads/{branch}")),
            ..Worktree::default()
        }
    }

    #[test]
    fn locals_then_remotes_newest_first() {
        let listing = [wt("/src/app", "main"), wt("/elsewhere/y", "feat/y")];
        let refs = [
            row("refs/remotes/origin/HEAD", None, Some(50)),
            row("refs/remotes/origin/topic", None, Some(40)),
            row("refs/remotes/origin/main", None, Some(30)),
            row("refs/heads/main", Some(("origin/main", false, 0, 3)), Some(30)),
            row("refs/heads/feat/y", Some(("origin/feat/y", true, 0, 0)), Some(60)),
            row("refs/heads/old", None, None),
            row("refs/heads/a", None, Some(30)),
            row("refs/tags/v1", None, Some(99)),
            row("refs/remotes/upstream/x", None, Some(99)),
        ];
        let id = |p: &str| Some(WorktreeId::from_u32(p.len() as u32));
        let got = branches(&listing, &refs, id);
        let names: Vec<&str> = got.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["feat/y", "a", "main", "old", "origin/topic", "origin/main"]);
        let y = &got[0];
        assert_eq!(
            (y.remote, y.worktree.clone(), y.upstream.as_deref()),
            (false, id("/elsewhere/y"), None)
        );
        assert_eq!(y.committed_ms, Some(60_000));
        let main = &got[2];
        assert_eq!(
            (main.worktree.clone(), main.upstream.as_deref(), main.ahead, main.behind),
            (id("/src/app"), Some("origin/main"), 0, 3)
        );
        assert_eq!((got[3].committed_ms, got[3].worktree.clone()), (None, None));
        let topic = &got[4];
        assert!(topic.remote);
        assert_eq!(topic.worktree, None);
        // A remote is never joined to a checkout, even of a same-named local branch.
        let remote_main = &got[5];
        assert_eq!(
            (remote_main.worktree.clone(), remote_main.upstream.clone()),
            (None, None)
        );
    }

    #[test]
    fn counters_and_negative_dates() {
        let refs = [row("refs/heads/b", Some(("origin/b", false, 2, 1)), Some(-5))];
        let got = branches(&[], &refs, |_| None);
        assert_eq!((got[0].ahead, got[0].behind, got[0].committed_ms), (2, 1, None));
    }
}
