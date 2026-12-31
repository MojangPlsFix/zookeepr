//! One environment's project and worktree requests: add, order, edit, the new-worktree step's branches and path
//! completion, worktree create/remove/hide and project removal. The tree follows the core's events.

use serde_json::{Value, json};
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::{Reply, TERMINAL_LIST};
use zookeepr_proto::terminal::TERMINAL_UPDATE;
use zookeepr_proto::workspace::{
    FS_COMPLETE, FsComplete, PROJECT_ADD, PROJECT_REMOVE, PROJECT_UNDO_REMOVE, PROJECT_UPDATE, ProjectAdd,
    ProjectRemove, ProjectUndoRemove, ProjectUpdate, WORKTREE_HIDE, WORKTREE_LIST, WORKTREE_UPDATE, WorktreeHide,
    WorktreeList, WorktreeUpdate,
};
use zookeepr_proto::worktree::{
    WORKTREE_BRANCHES, WORKTREE_CREATE, WORKTREE_REMOVE, WorktreeBranches, WorktreeCreate, WorktreeRemove,
};

use super::refusal::{log_refusal, refused};
use super::{EnvConn, Pending, Update, params};
use crate::vm::close::Action;
use crate::vm::groups;
use crate::vm::remove::RemoveWorktree;
use crate::vm::tabs::follow_strip;

impl EnvConn {
    /// `project.add`: a repository becomes a git project (M2.G2); a directory the core finds no repository in
    /// (`not_a_repo`) is added again as a plain folder (D37).
    pub fn add_project(&mut self, path: &str) -> bool {
        self.send_add(path, false)
    }

    /// The core added a project, or had it: `value` is its record. It is opened, and its worktrees are listed.
    pub(super) fn project_added(&mut self, value: Value) -> Vec<Update> {
        let mut updates = vec![Update::Projects];
        if let Some(view) = self.record::<ProjectView>("project", value) {
            let id = view.project.id.as_str().to_owned();
            let project = Some(id.clone());
            let refresh = false;
            let list = params(WorktreeList {
                project: project.clone(),
                refresh,
            });
            self.request(WORKTREE_LIST, list, Pending::WorktreeList { project });
            updates.push(Update::ProjectAdded(id));
            let notice = crate::vm::drvfs::warning(&view.env, &view.project);
            let notice = notice.or_else(|| crate::vm::folder::added(&view.project));
            updates.extend(notice.map(Update::ProjectNotice));
            self.upsert_project(view);
        }
        updates
    }

    pub(super) fn send_add(&mut self, path: &str, folder: bool) -> bool {
        let add = ProjectAdd {
            path: path.to_owned(),
            name: None,
            folder,
            focus: false,
        };
        let path = path.to_owned();
        self.live_request(PROJECT_ADD, params(add), Pending::ProjectAdd { path, folder })
    }

    /// `project.update {id, order}`: moves a project in the user order (AC-TREE-17).
    pub fn update_project_order(&mut self, id: &str, order: u32) -> bool {
        let id = id.to_owned();
        let update = params(ProjectUpdate { id, order });
        self.live_request(PROJECT_UPDATE, update, Pending::Fire(PROJECT_UPDATE))
    }

    /// `worktree.update {id, order}`: moves a linked worktree among its project's (AC-TREE-17).
    pub fn update_worktree_order(&mut self, id: &str, order: u32) -> bool {
        let id = id.to_owned();
        let update = params(WorktreeUpdate { id, order });
        self.live_request(WORKTREE_UPDATE, update, Pending::Fire(WORKTREE_UPDATE))
    }

    /// An Edit modal's save (M2.U5): `project.rename`, `group.rename`, `group.create` or `worktree.rename` with
    /// the modal's params; the tree follows the core's events.
    pub fn edit(&mut self, method: &'static str, params: Value) -> bool {
        self.live_request(method, params, Pending::Fire(method))
    }

    /// `worktree.branches {project}`: the answer comes as [`Update::Branches`], a refusal as
    /// [`Update::BranchesFailed`].
    pub fn worktree_branches(&mut self, project: &str) -> bool {
        let project = project.to_owned();
        let of = params(WorktreeBranches {
            project: project.clone(),
        });
        self.live_request(WORKTREE_BRANCHES, of, Pending::Branches { project })
    }

    /// `fs.complete {prefix: routed}` for the add-project text `typed` (`routed` is `typed` in this environment's
    /// spelling, [`crate::vm::palette::routed_prefix`]): the answer comes as [`Update::Completed`] keyed by
    /// `typed`, its paths in the typed spelling (none when refused).
    pub fn fs_complete(&mut self, typed: &str, routed: &str) -> bool {
        let pending = Pending::FsComplete {
            typed: typed.to_owned(),
            routed: routed.to_owned(),
        };
        let prefix = routed.to_owned();
        self.live_request(FS_COMPLETE, params(FsComplete { prefix }), pending)
    }

    /// `worktree.create` from the palette's new-worktree step: a new `branch` from `from`, or the existing branch
    /// `existing` (a remote one checks out its tracking branch). The app brings it to the front on the answer, where the
    /// user still is (PLAN §Create flow); the core is not asked to.
    pub fn create_worktree(&mut self, project: &str, branch: &str, from: Option<&str>, existing: bool) -> bool {
        let named = |wanted: bool| wanted.then(|| branch.to_owned());
        let create = WorktreeCreate {
            name: branch.to_owned(),
            project: Some(project.to_owned()),
            branch: named(!existing),
            existing: named(existing),
            from: from.filter(|_| !existing).map(str::to_owned),
            ..WorktreeCreate::default()
        };
        let pending = Pending::WorktreeCreate {
            branch: branch.to_owned(),
        };
        self.live_request(WORKTREE_CREATE, params(create), pending)
    }

    /// `worktree.remove {id, force, stop_busy, delete_branch}`: the end comes as [`Update::WorktreeRemoved`] or
    /// [`Update::WorktreeRemoveFailed`].
    pub fn remove_worktree(&mut self, request: &RemoveWorktree) -> bool {
        let remove = WorktreeRemove {
            id: request.id.clone(),
            force: request.force,
            stop_busy: request.stop_busy,
            delete_branch: request.delete_branch,
        };
        self.live_request(
            WORKTREE_REMOVE,
            params(remove),
            Pending::WorktreeRemove(request.clone()),
        )
    }

    /// `terminal.list` before hiding or deleting a worktree or removing a project (`removal`); the answer ends in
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
        let id = id.to_owned();
        self.live_request(WORKTREE_HIDE, params(WorktreeHide { id, hidden, force }), pending)
    }

    /// The worktrees the tree and the palette list: every one not removed from the list.
    pub fn listed_worktrees(&self) -> Vec<Worktree> {
        self.worktrees.iter().filter(|w| !w.hidden).cloned().collect()
    }

    /// `project.remove {id, force}`: the project leaves through the core's `remove` event; a refusal comes as
    /// [`Update::ProjectRemoveFailed`].
    pub fn remove_project(&mut self, id: &str, name: &str, force: bool) -> bool {
        let id = id.to_owned();
        let pending = Pending::ProjectRemove {
            id: id.clone(),
            name: name.to_owned(),
        };
        self.live_request(PROJECT_REMOVE, params(ProjectRemove { id, force }), pending)
    }

    /// `group.remove {project, group}`: its members stay, in no group. The tree follows the core's events, a refusal comes
    /// as [`Update::ProjectRemoveFailed`].
    pub fn remove_group(&mut self, project: &str, group: &str) -> bool {
        let request = groups::remove_group(project, group);
        let pending = Pending::GroupRemove {
            // The id the core keeps it under for `project.undo_remove`.
            id: format!("{project}/{group}"),
            name: group.to_owned(),
        };
        self.live_request(request.method, request.params, pending)
    }

    /// Whoever removed project, worktree or group `id` here is offered its return, by a core that can.
    pub(super) fn off_list(&self, id: String, name: String) -> Option<Update> {
        self.core_takes(PROJECT_UNDO_REMOVE)
            .then_some(Update::OffList { id, name })
    }

    /// A project or group left the list.
    pub(super) fn removed(&self, id: String, name: String) -> Vec<Update> {
        self.off_list(id, name).into_iter().collect()
    }

    /// `project.undo_remove {id}` of what was called `name`: it comes back through the core's events, a refusal as
    /// [`Update::UndoFailed`]. False without a live connection.
    pub fn undo_removal(&mut self, id: &str, name: &str) -> bool {
        let pending = Pending::UndoRemove { name: name.to_owned() };
        let id = id.to_owned();
        self.live_request(PROJECT_UNDO_REMOVE, params(ProjectUndoRemove { id }), pending)
    }

    /// Nothing to tell for a record that arrives equal.
    pub(super) fn upsert_project(&mut self, view: ProjectView) -> Vec<Update> {
        if self.projects.contains(&view) {
            return Vec::new();
        }
        let mut updates = vec![Update::Projects];
        updates.extend(self.order_tabs(&view));
        self.projects.retain(|p| p.project.id != view.project.id);
        self.projects.push(view);
        self.projects.sort_by_key(|p| p.project.order);
        self.sort_worktrees();
        updates
    }

    /// The strip moved a tab here and sent the request `id`. Until its answer the strip is ahead of what the core tells
    /// of the moves before it.
    pub fn tab_moved(&mut self, id: u64) {
        self.tab_move = Some(id);
    }

    /// The core answered a change of a tab from the strip. After the last move its order counts again.
    pub(super) fn tab_answered(&mut self, id: u64, reply: &Reply) -> Vec<Update> {
        let mut updates = Vec::new();
        if self.tab_move == Some(id) {
            self.tab_move = None;
            let projects = std::mem::take(&mut self.projects);
            let moved = projects.iter().filter_map(|view| self.order_tabs(view)).last();
            self.projects = projects;
            updates.extend(moved);
        }
        if let Reply::Err(err) = reply {
            log_refusal(&Pending::Fire(TERMINAL_UPDATE), err);
            updates.extend(refused(TERMINAL_UPDATE, err));
        }
        updates
    }

    /// The tabs of `view`'s worktrees take its order, whoever moved them: a command, another computer's app.
    fn order_tabs(&mut self, view: &ProjectView) -> Option<Update> {
        if self.tab_move.is_some() {
            return None;
        }
        let mut moved = false;
        for worktree in &view.project.worktrees {
            let order: Vec<String> = worktree.tab_order.iter().map(|id| id.as_str().to_owned()).collect();
            moved |= follow_strip(&mut self.terminals, |t| t.id.as_str(), &order);
        }
        moved.then_some(Update::Terminals)
    }

    /// False for a record that arrives equal.
    pub(super) fn upsert_worktree(&mut self, mut worktree: Worktree) -> bool {
        self.keep_branch(&mut worktree);
        match self.worktrees.iter_mut().find(|w| w.id == worktree.id) {
            Some(slot) if *slot == worktree => return false,
            Some(slot) => *slot = worktree,
            None => self.worktrees.push(worktree),
        }
        self.sort_worktrees();
        true
    }

    /// The worktrees of a list ([`Self::keep_branch`]).
    pub(super) fn read_worktrees(&mut self, value: Value) -> Option<Vec<Worktree>> {
        let mut listed = self.records::<Worktree>("worktree", value)?;
        listed.iter_mut().for_each(|worktree| self.keep_branch(worktree));
        Some(listed)
    }

    /// A core that has just started tells of a worktree before git told it the branch: the one known from before stays until
    /// then. Git always names one, or the commit.
    fn keep_branch(&self, worktree: &mut Worktree) {
        if worktree.branch.is_none()
            && worktree.detached.is_none()
            && let Some(known) = self.worktrees.iter().find(|known| known.id == worktree.id)
        {
            worktree.branch.clone_from(&known.branch);
            worktree.detached.clone_from(&known.detached);
        }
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
