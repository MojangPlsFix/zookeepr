//! `changes.bases`: what a worktree can be compared with.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{Bases, Behind};

use crate::git::view::View;

/// The most branches answered.
const MAX_BRANCHES: usize = 2000;
const LOCAL: &str = "refs/heads/";
const REMOTE: &str = "refs/remotes/";

/// The answer from `for-each-ref`'s lines (`refname NUL symref`, the latest commit first) on the branch `current`.
fn from_refs(out: &str, current: Option<&str>) -> Bases {
    let (mut local, mut remote) = (Vec::new(), Vec::new());
    let mut head = None;
    for (name, target) in out.lines().filter_map(|line| line.split_once('\0')) {
        if let Some(name) = name.strip_prefix(LOCAL) {
            local.push(name);
        } else if let Some(name) = name.strip_prefix(REMOTE) {
            // `origin/HEAD` names the remote's default branch and is no branch; `origin`'s counts before another's.
            if target.is_empty() {
                remote.push(name);
            } else if head.is_none() || name.starts_with("origin/") {
                head = target.strip_prefix(REMOTE);
            }
        }
    }
    let usual = head
        .filter(|head| remote.contains(head))
        .map(|head| (head, head.split_once('/').map_or(head, |(_, branch)| branch)))
        .or_else(|| {
            ["main", "master"]
                .into_iter()
                .find(|name| local.contains(name))
                .map(|name| (name, name))
        })
        .filter(|&(_, short)| current != Some(short))
        .map(|(usual, _)| usual.to_owned());
    let branches = local
        .into_iter()
        .chain(remote)
        .take(MAX_BRANCHES)
        .map(str::to_owned)
        .collect();
    Bases {
        usual,
        branches,
        behind: None,
    }
}

/// The local branch of the usual base's name and the remote one, whichever of the two the base is.
fn pair(found: &Bases) -> Option<(String, String)> {
    let usual = found.usual.as_deref()?;
    let has = |name: &str| found.branches.iter().any(|branch| branch == name);
    let (local, remote) = if has(&format!("origin/{usual}")) {
        (usual.to_owned(), format!("origin/{usual}"))
    } else {
        (usual.split_once('/')?.1.to_owned(), usual.to_owned())
    };
    (has(&local) && has(&remote)).then_some((local, remote))
}

/// The local branches, then the remotes', the latest commit first, and the one a new branch most likely left.
///
/// # Errors
/// git's.
pub fn bases(view: &View<'_>) -> Result<Bases, ErrorBody> {
    let (refs, _) = view.read(&[
        "for-each-ref",
        "--sort=-committerdate",
        "--format=%(refname)%00%(symref)",
        "refs/heads",
        "refs/remotes",
    ])?;
    let head = view.git(&["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    let current = (head.code == Some(0)).then(|| head.stdout.trim());
    let mut found = from_refs(&refs, current);
    if let Some((branch, of)) = pair(&found) {
        let range = format!("{LOCAL}{branch}..{REMOTE}{of}");
        // One walk, of this pair alone; without its number the branches are as good.
        let count = view.read(&["rev-list", "--count", &range, "--"]).ok();
        let count = count
            .and_then(|(count, _)| count.trim().parse().ok())
            .filter(|&count| count > 0);
        found.behind = count.map(|count| Behind { branch, of, count });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_base_is_the_remotes_default_and_never_the_branch_itself() {
        let out = "refs/remotes/other/x\0\nrefs/heads/topic\0\nrefs/heads/main\0\nrefs/remotes/origin/HEAD\0\
                   refs/remotes/origin/trunk\nrefs/remotes/origin/trunk\0\nrefs/remotes/other/HEAD\0refs/remotes/other/x\n";
        let found = from_refs(out, Some("topic"));
        assert_eq!(found.usual.as_deref(), Some("origin/trunk"));
        assert_eq!(found.branches, ["topic", "main", "other/x", "origin/trunk"]);
        assert_eq!(from_refs(out, Some("trunk")).usual, None, "on it");
        let local = "refs/heads/master\0\nrefs/heads/topic\0\n";
        assert_eq!(from_refs(local, Some("topic")).usual.as_deref(), Some("master"));
        assert_eq!(from_refs(local, Some("master")).usual, None);
        assert_eq!(
            from_refs("refs/heads/topic\0\n", None),
            Bases {
                usual: None,
                branches: vec!["topic".into()],
                behind: None,
            }
        );
        let of = |out, current| pair(&from_refs(out, Some(current)));
        let both = "refs/heads/main\0\nrefs/heads/topic\0\nrefs/remotes/origin/main\0\n";
        let main = Some(("main".to_owned(), "origin/main".to_owned()));
        assert_eq!(of(both, "topic"), main);
        let head = format!("{both}refs/remotes/origin/HEAD\0refs/remotes/origin/main\n");
        assert_eq!(of(&head, "topic"), main);
        assert_eq!(of(out, "topic"), None, "no local trunk");
        assert_eq!(of(local, "topic"), None, "no remote");
    }
}
