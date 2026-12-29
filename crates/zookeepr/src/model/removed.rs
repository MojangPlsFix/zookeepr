//! What was taken off the list lately (`project.remove`, `worktree.hide`, `group.remove`), so that `project.undo_remove` can
//! put it back (AC-PROJ-42). Kept while the core runs, never written: it is for a slip that is noticed at once.

use zookeepr_proto::closed::{ClosedLimits, ClosedRec};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{EnvPath, Group, Project, ProjectEvent, ProjectKind, TermId, WorktreeMeta, worktree_id};

use super::{Workspace, closed};

/// How many removals are kept.
const KEPT: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
enum What {
    Project(Box<Project>),
    Worktree(EnvPath),
    /// The one at the place `at` among the groups of `project`, with its members.
    Group {
        project: String,
        at: usize,
        group: Group,
        members: Vec<EnvPath>,
    },
}

/// One removal with the notes of the tabs it closed, in their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    id: String,
    what: What,
    tabs: Vec<ClosedRec>,
}

/// What a removal was undone to.
#[derive(Debug, PartialEq, Eq)]
pub struct Undone {
    /// The root of a git project that is back, whose worktrees git is to be asked about.
    pub git_root: Option<String>,
    /// The notes of its tabs, to be opened again in this order ([`Workspace::closed`]).
    pub tabs: Vec<TermId>,
}

impl Workspace {
    /// The notes of the tabs `ids`, in the order they stand in their worktrees.
    fn notes_of(&self, worktrees: &[&EnvPath], ids: &[TermId]) -> Vec<ClosedRec> {
        let metas = self.projects.iter().flat_map(|project| &project.worktrees);
        let order: Vec<&TermId> = metas
            .filter(|meta| worktrees.contains(&&meta.path))
            .flat_map(|meta| &meta.tab_order)
            .collect();
        let mut gone: Vec<_> = self.terminals.iter().filter(|rec| ids.contains(&rec.id)).collect();
        gone.sort_by_key(|rec| order.iter().position(|id| **id == rec.id).unwrap_or(usize::MAX));
        gone.into_iter().filter_map(|rec| closed::note(rec, 0)).collect()
    }

    fn keep(&mut self, removed: Removed) {
        self.removed.retain(|kept| kept.id != removed.id);
        self.removed.push(removed);
        let over = self.removed.len().saturating_sub(KEPT);
        self.removed.drain(..over);
    }

    /// Before the project at `at` goes with its terminals `closed`.
    pub(super) fn keep_project(&mut self, at: usize, closed: &[TermId]) {
        let project = &self.projects[at];
        let worktrees: Vec<&EnvPath> = project.worktrees.iter().map(|meta| &meta.path).collect();
        let tabs = self.notes_of(&worktrees, closed);
        let mut project = project.clone();
        for meta in &mut project.worktrees {
            meta.tab_order.clear();
        }
        self.keep(Removed {
            id: project.id.as_str().to_owned(),
            what: What::Project(Box::new(project)),
            tabs,
        });
    }

    /// Before the worktree at `path` is hidden and its terminals `closed` go.
    pub(super) fn keep_worktree(&mut self, path: &EnvPath, closed: &[TermId]) {
        let tabs = self.notes_of(&[path], closed);
        self.keep(Removed {
            id: worktree_id(&self.env, path).as_str().to_owned(),
            what: What::Worktree(path.clone()),
            tabs,
        });
    }

    /// Before group `g` of the project at `p` goes. Its id is `<project>/<name>`.
    pub(super) fn keep_group(&mut self, p: usize, g: usize) {
        let project = &self.projects[p];
        let group = project.groups[g].clone();
        let of = |meta: &&WorktreeMeta| meta.group.as_deref() == Some(group.name.as_str());
        let members = project.worktrees.iter().filter(of).map(|meta| meta.path.clone());
        self.keep(Removed {
            id: format!("{}/{}", project.id.as_str(), group.name),
            what: What::Group {
                project: project.id.as_str().to_owned(),
                at: g,
                members: members.collect(),
                group,
            },
            tabs: Vec::new(),
        });
    }

    /// `project.undo_remove`: puts project, worktree or group `id` back where it stood, with its names, groups and colours, and the
    /// notes of its tabs among the closed ones, as closed at `now_ms`. `project_not_found` when nothing is known of it
    /// (another core, too long ago), `conflict` when its folder is in the list again.
    pub fn undo_remove(
        &mut self,
        id: &str,
        now_ms: u64,
        limits: ClosedLimits,
    ) -> Result<(Undone, Vec<ProjectEvent>), ErrorBody> {
        let at = self
            .removed
            .iter()
            .position(|removed| removed.id == id)
            .ok_or_else(|| {
                ErrorBody::new(ErrorCode::ProjectNotFound, "this removal cannot be undone any more")
                    .with_hint("add the project again")
            })?;
        let (git_root, events) = match &self.removed[at].what {
            What::Worktree(path) => {
                let path = worktree_id(&self.env, path);
                let shown = self.set_worktree_hidden(path.as_str(), false)?;
                (None, shown.events)
            }
            What::Project(project) => {
                let project = (**project).clone();
                self.put_back(project)?
            }
            What::Group {
                project,
                at,
                group,
                members,
            } => {
                let (project, at) = (project.clone(), *at);
                let (group, members) = (group.clone(), members.clone());
                (None, self.put_group_back(&project, at, group, &members)?)
            }
        };
        let mut notes = self.removed.remove(at).tabs;
        for note in &mut notes {
            note.closed_ms = now_ms;
        }
        let tabs = notes.iter().map(|note| note.terminal.id.clone()).collect();
        self.closed.extend(notes);
        closed::prune(&mut self.closed, now_ms, limits);
        Ok((Undone { git_root, tabs }, events))
    }

    /// `group` with those of its `members` that are in no other one by now.
    fn put_group_back(
        &mut self,
        project: &str,
        at: usize,
        group: Group,
        members: &[EnvPath],
    ) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let p = self.resolve(project)?;
        self.name_taken(p, &group.name)?;
        let name = group.name.clone();
        let groups = &mut self.projects[p].groups;
        groups.insert(at.min(groups.len()), group);
        let mut back = Vec::new();
        for (index, meta) in self.projects[p].worktrees.iter_mut().enumerate() {
            if meta.group.is_none() && members.contains(&meta.path) {
                meta.group = Some(name.clone());
                back.push(index);
            }
        }
        Ok(self.group_events(p, &back))
    }

    fn put_back(&mut self, project: Project) -> Result<(Option<String>, Vec<ProjectEvent>), ErrorBody> {
        let same = |known: &&Project| known.id == project.id || known.root == project.root;
        if let Some(known) = self.projects.iter().find(same) {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                format!("{} is in the list again", known.name),
            ));
        }
        let git_root = (project.kind == ProjectKind::Git).then(|| project.root.as_str().to_owned());
        let at = usize::try_from(project.order).map_or(self.projects.len(), |at| at.min(self.projects.len()));
        self.projects.insert(at, project);
        let project = &self.projects[at];
        let mut events = vec![self.upsert(project)];
        events.extend((0..project.worktrees.len()).map(|w| self.upsert_worktree(project, w)));
        events.extend(self.renumber());
        Ok((git_root, events))
    }
}
