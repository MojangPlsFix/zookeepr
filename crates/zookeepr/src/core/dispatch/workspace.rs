//! The workspace model's methods (projects, worktrees, groups; M1.D11, M2.D1, M2.P8): their wire names and params.
//! [`super::on_msg`] decodes them into [`super::ProjectOp`]s.

use serde::Serialize;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::worktree::WorktreeBranches;

/// `project.add` [`ProjectAdd`] → the project view plus `focused`.
pub const PROJECT_ADD: &str = "project.add";
/// `project.list {}` → `[ProjectView]` in user order.
pub const PROJECT_LIST: &str = "project.list";
/// `project.remove` [`ProjectRemove`] → [`ProjectRemoved`]; forgets only, nothing on disk changes.
pub const PROJECT_REMOVE: &str = "project.remove";
/// `project.update` [`ProjectUpdate`] → `{}`: moves the project in the user order.
pub const PROJECT_UPDATE: &str = "project.update";
/// `worktree.list` [`WorktreeList`] → `[Worktree]`, the main checkout first, then the user order.
pub const WORKTREE_LIST: &str = "worktree.list";
/// `worktree.update` [`WorktreeUpdate`] → `{}`: moves a linked worktree in the user order (R15).
pub const WORKTREE_UPDATE: &str = "worktree.update";
/// `project.rename` [`ProjectRename`] → the project view: alias, icon and colour (M2.P8).
pub const PROJECT_RENAME: &str = "project.rename";
/// `worktree.rename` [`WorktreeRename`] → `Worktree`: the worktree's alias.
pub const WORKTREE_RENAME: &str = "worktree.rename";
/// `worktree.move` [`WorktreeMove`] → `Worktree`: its manual group.
pub const WORKTREE_MOVE: &str = "worktree.move";
/// `worktree.hide` [`WorktreeHide`] → `Worktree`: "Remove from list" (`hidden:true`) or back (`hidden:false`);
/// nothing in git or on disk changes (user 2026-12-15).
pub const WORKTREE_HIDE: &str = "worktree.hide";
/// `worktree.current {}` → `Worktree`: the caller terminal's worktree, else the one holding the caller's cwd;
/// `not_in_worktree` otherwise.
pub const WORKTREE_CURRENT: &str = "worktree.current";
/// `group.create` [`GroupCreate`] → `Group`.
pub const GROUP_CREATE: &str = "group.create";
/// `group.rename` [`GroupRename`] → `Group`; its members follow a new name.
pub const GROUP_RENAME: &str = "group.rename";
/// `group.remove` [`GroupRemove`] → `{removed:true}`; its members stay, unassigned.
pub const GROUP_REMOVE: &str = "group.remove";

/// `project.rename` params: `id` is a project id or name. Omitted fields stay as they are; an empty `name` clears
/// the alias, and `icon`/`color` `"none"` clear those (PLAN §Command table).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectRename {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// `worktree.rename` params: `id` is a worktree selector (id, `<project>/<branch-or-slug>`, path relative to the
/// caller's cwd, or `current`); an empty `name` clears the alias.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeRename {
    pub id: String,
    pub name: String,
}

/// `worktree.move` params: `id` is a worktree selector as for [`WorktreeRename`]; `group` names a group of its
/// project, or `"none"` unassigns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeMove {
    pub id: String,
    pub group: String,
}

/// `worktree.hide` params: `id` is a worktree selector as for [`WorktreeRename`]; `hidden` defaults to true.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeHide {
    pub id: String,
    #[serde(default = "yes")]
    pub hidden: bool,
    /// Hide even while an agent in its terminals is working or blocked (else `busy`, like `worktree.remove`).
    #[serde(default)]
    pub force: bool,
}

fn yes() -> bool {
    true
}

/// `group.create` params: `project` is a project id or name; omitted (empty), the project holding the caller.
/// Groups are one level deep: a `parent` is ignored like any unknown field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct GroupCreate {
    #[serde(default)]
    pub project: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// `group.rename` params: `group` is the group's current name in `project` (omitted: the caller's, as for
/// [`GroupCreate`]); omitted fields stay as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct GroupRename {
    #[serde(default)]
    pub project: String,
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// `group.remove` params; an omitted `project` is the caller's, as for [`GroupCreate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct GroupRemove {
    #[serde(default)]
    pub project: String,
    pub group: String,
}

/// `project.add` params. Without `folder` the path must be inside a git work tree, and the project is its main
/// checkout (M2.G2); otherwise `not_a_repo` with the `--folder` hint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectAdd {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub focus: bool,
}

/// `project.remove` params: `id` is a project id or name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectRemove {
    pub id: String,
    /// Remove even while an agent in one of its worktrees works or waits for an answer (else `busy`).
    #[serde(default)]
    pub force: bool,
}

/// `project.remove` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectRemoved {
    pub removed: bool,
    pub terminals_closed: Vec<zookeepr_proto::ids::TerminalId>,
}

/// `project.update` params: `id` is a project id or name; `order` is the new (clamped) position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectUpdate {
    pub id: String,
    pub order: u32,
}

/// `worktree.list` params: `project` is a project id or name (omitted: every project); `refresh` asks for a git
/// refresh first (M2.G4).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeList {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default)]
    pub refresh: bool,
}

/// `worktree.update` params: `id` is a worktree selector; `order` is the new position, clamped behind the main checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WorktreeUpdate {
    pub id: String,
    pub order: u32,
}

/// A decoded `project.*` request for the workspace model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectOp {
    Add(ProjectAdd),
    List,
    Remove(ProjectRemove),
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
}

impl ProjectOp {
    /// Whether performing it may wait on git or on programs exiting: it then runs off the connection's reader
    /// thread, so the link's attach streams keep flowing (git `project.add`, `worktree.list`, `worktree.branches`,
    /// `project.remove`).
    pub fn blocks(&self) -> bool {
        match self {
            ProjectOp::Add(params) => !params.folder,
            ProjectOp::Remove(_) | ProjectOp::WorktreeList(_) | ProjectOp::WorktreeBranches(_) => true,
            _ => false,
        }
    }
}
