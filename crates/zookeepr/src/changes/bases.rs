//! `changes.bases`: what a worktree can be compared with.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::Bases;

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
    Bases { usual, branches }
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
    Ok(from_refs(&refs, current))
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
            }
        );
    }
}
