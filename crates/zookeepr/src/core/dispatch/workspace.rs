//! The workspace model's requests (projects, worktrees, groups; M1.D11, M2.D1, M2.P8), as [`super::on_msg`] decodes them.

use zookeepr_proto::clone::{CloneCancel, ClonePlan};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::workspace::{
    GroupCreate, GroupRemove, GroupRename, ProjectAdd, ProjectRemove, ProjectRename, ProjectUndoRemove, ProjectUpdate,
    WorktreeHide, WorktreeList, WorktreeMove, WorktreeRename, WorktreeUpdate,
};
use zookeepr_proto::worktree::WorktreeBranches;

/// A decoded `project.*` request for the workspace model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectOp {
    Add(ProjectAdd),
    List,
    Remove(ProjectRemove, Caller),
    UndoRemove(ProjectUndoRemove),
    Update(ProjectUpdate),
    WorktreeList(WorktreeList),
    WorktreeUpdate(WorktreeUpdate, Caller),
    Rename(ProjectRename),
    /// The worktree selector resolves against the connection's `hello` caller.
    WorktreeRename(WorktreeRename, Caller),
    WorktreeMove(WorktreeMove, Caller),
    WorktreeHide(WorktreeHide, Caller),
    WorktreeCurrent(Caller),
    /// An omitted project is the one holding the caller.
    GroupCreate(GroupCreate, Caller),
    GroupRename(GroupRename, Caller),
    GroupRemove(GroupRemove, Caller),
    WorktreeBranches(WorktreeBranches),
    ClonePlan(ClonePlan),
    CloneCancel(CloneCancel),
}

impl ProjectOp {
    /// Whether performing it may wait on git or on programs exiting: it then runs off the connection's reader
    /// thread, so the link's attach streams keep flowing (git `project.add`, `worktree.list`, `worktree.branches`,
    /// `project.remove`), or on a launch (`project.undo_remove`).
    pub fn blocks(&self) -> bool {
        match self {
            ProjectOp::Add(params) => !params.folder,
            ProjectOp::Remove(..)
            | ProjectOp::UndoRemove(_)
            | ProjectOp::WorktreeList(_)
            | ProjectOp::WorktreeBranches(_)
            | ProjectOp::ClonePlan(_) => true,
            _ => false,
        }
    }
}
