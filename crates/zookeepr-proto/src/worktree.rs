//! Worktree create, remove and branch inspection on the wire (M2.P1, P6, P9; PLAN §Command table, §Create flow,
//! §Remove flow). `worktree.create` and `worktree.remove` are long operations: an `op` reply first, then the final
//! result on the same request id (PLAN §Requests).

use serde::{Deserialize, Serialize};

use crate::handshake::Persistence;
use crate::ids::{TerminalId, WorktreeId};
use crate::model::{EnvPath, Worktree};

/// `worktree.create` [`WorktreeCreate`] → [`WorktreeCreated`].
pub const WORKTREE_CREATE: &str = "worktree.create";
/// `worktree.remove` [`WorktreeRemove`] → [`WorktreeRemoved`].
pub const WORKTREE_REMOVE: &str = "worktree.remove";
/// `worktree.branches` [`WorktreeBranches`] → [`Branches`]: the sources a new worktree can start from.
pub const WORKTREE_BRANCHES: &str = "worktree.branches";

/// `worktree.create` params. `name` names the folder (its slug) and, without `branch` or `existing`, the new branch.
/// `branch` is a new branch, `existing` a local branch or a remote one (`origin/x`, checked out as tracking branch
/// `x`); `from` is the ref a new branch starts at. `project` defaults to the caller's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCreate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default)]
    pub focus: bool,
}

/// `worktree.create` result. An existing checkout of the branch is reused: `created:false`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeCreated {
    pub created: bool,
    pub branch_created: bool,
    /// The ref a new branch started at; null when no branch was made from a base.
    pub base: Option<String>,
    /// Whether the best-effort fetch of the default branch succeeded.
    pub fetched: bool,
    pub worktree: Worktree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_terminal: Option<TerminalId>,
    pub persistence: Persistence,
    /// Whether the worktree is in front: as `focus` says, or else that the app was asked.
    pub focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<crate::msg::FocusOutcome>,
}

/// `worktree.remove` params: `id` is a worktree selector (`w_…` id, `<project>/<branch-or-slug>`, a path, or
/// `current`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRemove {
    pub id: String,
    /// Discards uncommitted changes (`git worktree remove --force`).
    #[serde(default)]
    pub force: bool,
    /// Stops a working or blocked agent in the worktree instead of refusing `busy`; checked, like the terminals
    /// stopped, only once git's guards pass.
    #[serde(default)]
    pub stop_busy: bool,
    #[serde(default)]
    pub delete_branch: bool,
}

/// Why `--delete-branch` kept the branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchKept {
    /// `git branch -d` refused: the branch is not merged.
    NotMerged,
    /// The project's default branch is never deleted.
    DefaultBranch,
    /// A reason a newer daemon sends; the branch was still kept.
    #[serde(other)]
    Unknown,
}

/// `worktree.remove` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRemoved {
    pub removed: bool,
    pub terminals_closed: Vec<TerminalId>,
    /// The branch the worktree had checked out; null when detached.
    pub branch: Option<String>,
    pub branch_deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_kept_reason: Option<BranchKept>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// The directory git could not fully delete; zookeepr never deletes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leftover_path: Option<EnvPath>,
}

/// `worktree.branches` params: `project` is a project id or name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeBranches {
    pub project: String,
}

/// One local branch or `origin` branch of a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    /// `feat/login`, or `origin/feat/login` for a remote one.
    pub name: String,
    pub remote: bool,
    /// The worktree it is checked out in (local branches only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
    /// Unix ms of the tip's committer date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_ms: Option<u64>,
}

/// `worktree.branches` result: the base a new branch starts at by default, then every branch, local ones first,
/// newest commit first within each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branches {
    pub base: String,
    pub branches: Vec<BranchInfo>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn create_params_default_and_skip() {
        let p: WorktreeCreate = serde_json::from_value(json!({"name": "x"})).unwrap();
        assert_eq!(
            p,
            WorktreeCreate {
                name: "x".into(),
                ..WorktreeCreate::default()
            }
        );
        assert_eq!(serde_json::to_value(&p).unwrap(), json!({"name": "x", "focus": false}));
    }

    #[test]
    fn removed_shape() {
        let r = WorktreeRemoved {
            removed: true,
            terminals_closed: Vec::new(),
            branch: None,
            branch_deleted: false,
            branch_kept_reason: Some(BranchKept::NotMerged),
            warnings: Vec::new(),
            leftover_path: None,
        };
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({"removed": true, "terminals_closed": [], "branch": null, "branch_deleted": false,
                   "branch_kept_reason": "not_merged", "warnings": []})
        );
        let back: WorktreeRemoved = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
        assert_eq!(back, r);
        let p: WorktreeRemove = serde_json::from_value(json!({"id": "w_1"})).unwrap();
        assert!(!p.force && !p.delete_branch);
        assert_eq!(
            serde_json::to_value(BranchKept::DefaultBranch).unwrap(),
            json!("default_branch")
        );
    }
}
