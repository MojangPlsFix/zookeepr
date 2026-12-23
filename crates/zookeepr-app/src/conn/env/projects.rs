//! One environment's project and worktree requests: add, order, edit, the new-worktree step's branches and path
//! completion, worktree create/remove/hide and project removal. The tree follows the core's events.

use serde_json::{Value, json};
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::TERMINAL_LIST;
use zookeepr_proto::worktree::{WORKTREE_BRANCHES, WORKTREE_REMOVE};

use super::{
    EnvConn, FS_COMPLETE, PROJECT_ADD, PROJECT_REMOVE, PROJECT_UPDATE, Pending, WORKTREE_CREATE, WORKTREE_HIDE,
    WORKTREE_UPDATE,
};
use crate::vm::close::Action;
use crate::vm::remove::RemoveWorktree;

impl EnvConn {
    /// `project.add`: a repository becomes a git project (M2.G2); a directory the core finds no repository in
    /// (`not_a_repo`) is added again as a plain folder (D37).
    pub fn add_project(&mut self, path: &str) -> bool {
        self.send_add(path, false)
    }

    pub(super) fn send_add(&mut self, path: &str, folder: bool) -> bool {
        self.live_request(
            PROJECT_ADD,
            json!({ "path": path, "folder": folder }),
            Pending::ProjectAdd {
                path: path.to_owned(),
                folder,
            },
        )
    }

    /// `project.update {id, order}`: moves a project in the user order (AC-TREE-17).
    pub fn update_project_order(&mut self, id: &str, order: u32) -> bool {
        self.live_request(
            PROJECT_UPDATE,
            json!({ "id": id, "order": order }),
            Pending::Fire(PROJECT_UPDATE),
        )
    }

    /// `worktree.update {id, order}`: moves a linked worktree among its project's (AC-TREE-17).
    pub fn update_worktree_order(&mut self, id: &str, order: u32) -> bool {
        self.live_request(
            WORKTREE_UPDATE,
            json!({ "id": id, "order": order }),
            Pending::Fire(WORKTREE_UPDATE),
        )
    }

    /// An Edit modal's save (M2.U5): `project.rename`, `group.rename`, `group.create` or `worktree.rename` with
    /// the modal's params; the tree follows the core's events.
    pub fn edit(&mut self, method: &'static str, params: Value) -> bool {
        self.live_request(method, params, Pending::Fire(method))
    }

    /// `worktree.branches {project}`: the answer comes as [`Update::Branches`], a refusal as
    /// [`Update::BranchesFailed`].
    pub fn worktree_branches(&mut self, project: &str) -> bool {
        let pending = Pending::Branches {
            project: project.to_owned(),
        };
        self.live_request(WORKTREE_BRANCHES, json!({ "project": project }), pending)
    }

    /// `fs.complete {prefix: routed}` for the add-project text `typed` (`routed` is `typed` in this environment's
    /// spelling, [`crate::vm::palette::routed_prefix`]): the answer comes as [`Update::Completed`] keyed by
    /// `typed`, its paths in the typed spelling (none when refused).
    pub fn fs_complete(&mut self, typed: &str, routed: &str) -> bool {
        let pending = Pending::FsComplete {
            typed: typed.to_owned(),
            routed: routed.to_owned(),
        };
        self.live_request(FS_COMPLETE, json!({ "prefix": routed }), pending)
    }

    /// `worktree.create` from the palette's new-worktree step: a new `branch` from `from`, or the existing branch
    /// `existing` (a remote one checks out its tracking branch); UI creates focus (PLAN §Create flow).
    pub fn create_worktree(&mut self, project: &str, branch: &str, from: Option<&str>, existing: bool) -> bool {
        let mut params = json!({ "name": branch, "project": project, "focus": true });
        if existing {
            params["existing"] = json!(branch);
        } else {
            params["branch"] = json!(branch);
            if let Some(from) = from {
                params["from"] = json!(from);
            }
        }
        let pending = Pending::WorktreeCreate {
            branch: branch.to_owned(),
        };
        self.live_request(WORKTREE_CREATE, params, pending)
    }

    /// `worktree.remove {id, force, stop_busy, delete_branch}`: the end comes as [`Update::WorktreeRemoved`] or
    /// [`Update::WorktreeRemoveFailed`].
    pub fn remove_worktree(&mut self, request: &RemoveWorktree) -> bool {
        let params = json!({
            "id": request.id,
            "force": request.force,
            "stop_busy": request.stop_busy,
            "delete_branch": request.delete_branch,
        });
        self.live_request(WORKTREE_REMOVE, params, Pending::WorktreeRemove(request.clone()))
    }

    /// `terminal.list` before hiding or deleting a worktree (`removal`); the answer ends in
    /// [`Update::RemovalChecked`].
    pub fn check_removal(&mut self, removal: &Action) -> bool {
        self.live_request(TERMINAL_LIST, json!({}), Pending::RemovalCheck(removal.clone()))
    }

    /// `worktree.hide {id, hidden, force}`: "Remove from list", or back; `force` once the user confirmed stopping
    /// a busy agent in its tabs (the core refuses `busy` otherwise). The tree follows the core's events, a refusal
    /// comes as [`Update::WorktreeHideFailed`] and showing one again as [`Update::WorktreeShown`].
    pub fn hide_worktree(&mut self, id: &str, name: &str, hidden: bool, force: bool) -> bool {
        let pending = Pending::Hide {
            name: name.to_owned(),
            hidden,
        };
        self.live_request(
            WORKTREE_HIDE,
            json!({ "id": id, "hidden": hidden, "force": force }),
            pending,
        )
    }

    /// The worktrees the tree and the palette list: every one not removed from the list.
    pub fn listed_worktrees(&self) -> Vec<Worktree> {
        self.worktrees.iter().filter(|w| !w.hidden).cloned().collect()
    }

    /// `project.remove {id}`: the project leaves through the core's `remove` event; a refusal comes as
    /// [`Update::ProjectRemoveFailed`].
    pub fn remove_project(&mut self, id: &str, name: &str) -> bool {
        let pending = Pending::ProjectRemove { name: name.to_owned() };
        self.live_request(PROJECT_REMOVE, json!({ "id": id }), pending)
    }

    /// False for a record that arrives equal.
    pub(super) fn upsert_project(&mut self, view: ProjectView) -> bool {
        if self.projects.contains(&view) {
            return false;
        }
        self.projects.retain(|p| p.project.id != view.project.id);
        self.projects.push(view);
        self.projects.sort_by_key(|p| p.project.order);
        self.sort_worktrees();
        true
    }

    /// False for a record that arrives equal.
    pub(super) fn upsert_worktree(&mut self, worktree: Worktree) -> bool {
        match self.worktrees.iter_mut().find(|w| w.id == worktree.id) {
            Some(slot) if *slot == worktree => return false,
            Some(slot) => *slot = worktree,
            None => self.worktrees.push(worktree),
        }
        self.sort_worktrees();
        true
    }

    /// Project order, then worktree order; worktrees of an unknown project last.
    pub(super) fn sort_worktrees(&mut self) {
        let projects = &self.projects;
        let rank = |w: &Worktree| {
            let project = projects.iter().position(|p| p.project.id == w.project);
            (project.unwrap_or(usize::MAX), w.order)
        };
        self.worktrees.sort_by_key(rank);
    }
}
