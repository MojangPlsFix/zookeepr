//! Worktree records (D31): the persisted [`WorktreeMeta`] of each project joined with the runtime git facts of the
//! last listing. Order is the user's (D26): the main checkout first, then linked worktrees in the order of the
//! project's `worktrees`; new ones are appended, vanished ones dropped, and nothing git reports reorders them.
//!
//! The model never runs or parses git. Its inputs are the plain structs below, which project resolution (M2.G2)
//! and the worktree listing (M2.G3) fill from the porcelain parsers.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::{
    EnvPath, GitStatus, Project, ProjectEvent, ProjectKind, Style, TermId, WaitsFor, Worktree, WorktreeMeta,
    worktree_id,
};

use super::path::{base_name, dedupe_key, normalize};
use super::workspace::Workspace;
use crate::git::resolve;
use crate::worktree::select;

/// A repository's main checkout, as project resolution found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitRoot {
    /// The main checkout, absolute, in the environment's syntax.
    pub root: String,
    /// The branch `origin/HEAD` names, if any.
    pub default_branch: Option<String>,
}

/// What a worktree has checked out. An unborn branch is a `Branch`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    Branch(String),
    Detached(String),
}

/// One entry of `git worktree list --porcelain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    pub head: Head,
    /// The lock reason; empty when locked without one.
    pub locked: Option<String>,
    pub prunable: Option<String>,
}

/// The runtime git facts of one worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub head: Option<Head>,
    pub locked: Option<String>,
    pub prunable: Option<String>,
    pub status: Option<GitStatus>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// Terminal records of vanished (or hidden) worktrees, forgotten; their processes are the caller's to close.
    pub terminals_closed: Vec<TermId>,
    pub events: Vec<ProjectEvent>,
}

/// Why the folder project `project` has no worktrees but itself.
pub(crate) fn no_worktrees(project: &Project) -> ErrorBody {
    let name = &project.name;
    let (why, hint) = match project.waits_for {
        Some(WaitsFor::Git) => return resolve::missing(),
        Some(WaitsFor::NewerGit) => return resolve::too_old(),
        Some(WaitsFor::Repository) => ("no git repository", "run `git init` there"),
        Some(WaitsFor::Unknown) | None => (
            "a plain folder",
            "if it is a git repository, add it again with `zookeepr project add` and without --folder",
        ),
    };
    ErrorBody::new(
        ErrorCode::NotARepo,
        format!("{name} is {why}. Worktrees need a git repository."),
    )
    .with_hint(hint)
}

/// Where [`Workspace::in_a_worktree`] admits a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted {
    /// The directory itself, resolved.
    pub dir: EnvPath,
    /// The worktree that owns it.
    pub worktree: EnvPath,
}

impl Workspace {
    /// The wire record of `project.worktrees[index]`.
    pub(super) fn record(&self, project: &Project, index: usize) -> Worktree {
        let meta = &project.worktrees[index];
        let facts = self.facts.get(&meta.path);
        let head = facts.and_then(|f| f.head.as_ref());
        Worktree {
            hidden: meta.hidden,
            style: meta.style.clone(),
            id: worktree_id(&self.env, &meta.path),
            project: project.id.clone(),
            env: self.env.clone(),
            name: meta
                .alias
                .clone()
                .unwrap_or_else(|| base_name(self.style(), meta.path.as_str())),
            path: meta.path.clone(),
            main: index == 0,
            order: u32::try_from(index).unwrap_or(u32::MAX),
            branch: match head {
                Some(Head::Branch(branch)) => Some(branch.clone()),
                _ => None,
            },
            detached: match head {
                Some(Head::Detached(commit)) => Some(commit.clone()),
                _ => None,
            },
            locked: facts.and_then(|f| f.locked.clone()),
            prunable: facts.and_then(|f| f.prunable.clone()),
            alias: meta.alias.clone(),
            group: meta.group.clone(),
            status: facts.and_then(|f| f.status.clone()),
        }
    }

    fn records(&self, project: &Project) -> Vec<Worktree> {
        (0..project.worktrees.len()).map(|i| self.record(project, i)).collect()
    }

    pub(super) fn upsert_worktree(&self, project: &Project, index: usize) -> ProjectEvent {
        ProjectEvent::UpsertWorktree {
            worktree: Box::new(self.record(project, index)),
        }
    }

    /// `worktree list [--project P]`: one project's worktrees, or every project's, in user order.
    pub fn worktrees(&self, reference: Option<&str>) -> Result<Vec<Worktree>, ErrorBody> {
        match reference {
            Some(reference) => Ok(self.records(&self.projects[self.resolve(reference)?])),
            None => Ok(self.projects.iter().flat_map(|p| self.records(p)).collect()),
        }
    }

    /// The caller's place, normalised: its terminal's worktree, else its cwd.
    fn place(&self, caller: &Caller) -> Option<EnvPath> {
        caller
            .terminal
            .as_ref()
            .and_then(|t| self.terminals.iter().find(|r| r.id == *t))
            .map(|r| r.worktree.clone())
            .or_else(|| caller.cwd.as_deref().and_then(|cwd| self.normalize_path(cwd).ok()))
    }

    /// The worktree `sel` names for `caller` (PLAN §Conventions): its id, `<project>/<branch-or-slug>`, a path
    /// (relative ones against the caller's cwd) or `current`.
    pub fn select_worktree(&self, sel: &str, caller: &Caller) -> Result<Worktree, ErrorBody> {
        let records = self.worktrees(None)?;
        let place = self.place(caller);
        let project = |r: &str| self.resolve(r).ok().map(|at| self.projects[at].id.clone());
        let scope = select::Scope {
            records: &records,
            style: self.style(),
            project: &project,
            place: place.as_ref().map(EnvPath::as_str),
            cwd: caller.cwd.as_deref(),
        };
        select::select(&scope, sel).cloned()
    }

    /// The worktree holding `dir` (absolute, this environment's syntax), with the directory a program started
    /// there runs in. Where `dir` exists, `physical` resolves it as typed, as the filesystem does (`link/..` is
    /// the parent of the link's target), and that real directory must lie inside the real directory of a
    /// worktree, the deepest one owning it: a symlink out of the project is outside it, an alias from outside
    /// into it belongs to the worktree it reaches. Otherwise the cleaned spelling decides.
    pub fn in_a_worktree(&self, dir: &str, mut physical: impl FnMut(&str) -> Option<String>) -> Option<Admitted> {
        let spelled = self.normalize_path(dir).ok()?;
        let style = self.style();
        let records = self.worktrees(None).ok()?;
        match physical(dir) {
            Some(real) => records
                .iter()
                .filter_map(|w| {
                    let root = physical(w.path.as_str()).unwrap_or_else(|| w.path.as_str().to_owned());
                    super::contains(style, &root, &real).then_some((root.len(), w))
                })
                .max_by_key(|(depth, _)| *depth)
                .map(|(_, w)| Admitted {
                    dir: EnvPath(real),
                    worktree: w.path.clone(),
                }),
            None => select::holding(style, &records, spelled.as_str()).map(|w| Admitted {
                worktree: w.path.clone(),
                dir: spelled,
            }),
        }
    }

    /// `project` when given (non-empty), else the id of the project holding the caller.
    pub fn project_or_caller(&self, project: &str, caller: &Caller) -> Result<String, ErrorBody> {
        if !project.is_empty() {
            return Ok(project.to_owned());
        }
        let records = self.worktrees(None)?;
        self.place(caller)
            .and_then(|place| {
                select::holding(self.style(), &records, place.as_str()).map(|w| w.project.as_str().to_owned())
            })
            .ok_or_else(|| {
                ErrorBody::new(
                    ErrorCode::ProjectNotFound,
                    "no project given, and the caller is in none",
                )
                .with_hint("pass --project")
            })
    }

    /// A worktree by its `w_` id: `(project index, worktree index)`.
    pub fn resolve_worktree(&self, reference: &str) -> Result<(usize, usize), ErrorBody> {
        self.projects
            .iter()
            .enumerate()
            .find_map(|(p, project)| {
                project
                    .worktrees
                    .iter()
                    .position(|w| worktree_id(&self.env, &w.path).as_str() == reference)
                    .map(|w| (p, w))
            })
            .ok_or_else(|| ErrorBody::new(ErrorCode::WorktreeNotFound, format!("no worktree {reference:?}")))
    }

    /// `worktree.update {id, order}`: moves a linked worktree to `position` (clamped behind the main checkout,
    /// which never moves). Emits the project (its `worktrees` order) and every worktree whose order changed.
    pub fn update_worktree_order(&mut self, reference: &str, position: u32) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let (p, from) = self.resolve_worktree(reference)?;
        if from == 0 {
            return Err(ErrorBody::new(
                ErrorCode::IsMainWorktree,
                "the main checkout is always first",
            ));
        }
        let metas = &mut self.projects[p].worktrees;
        let to = usize::try_from(position)
            .unwrap_or(usize::MAX)
            .clamp(1, metas.len() - 1);
        if from == to {
            return Ok(Vec::new());
        }
        let moved = metas.remove(from);
        metas.insert(to, moved);
        let project = &self.projects[p];
        let mut events = vec![self.upsert(project)];
        events.extend((from.min(to)..=from.max(to)).map(|i| self.upsert_worktree(project, i)));
        Ok(events)
    }

    /// Applies a successful `git worktree list` of a git project (D31): listed worktrees without metadata are
    /// appended in listing order, metadata of unlisted ones is dropped with their terminal records, and the
    /// facts of every listed one are refreshed. A listing without the main checkout or with an unusable path
    /// changes nothing. Emits `remove` for each vanished worktree, the project when its `worktrees` changed,
    /// and every worktree whose record changed.
    pub fn sync_worktrees(&mut self, reference: &str, listed: &[Listed]) -> Result<SyncOutcome, ErrorBody> {
        let p = self.resolve(reference)?;
        let project = &self.projects[p];
        if project.kind == ProjectKind::Folder {
            return Err(no_worktrees(project));
        }
        let style = self.style();
        let mut found: Vec<(String, EnvPath, &Listed)> = Vec::with_capacity(listed.len());
        for entry in listed {
            let path = normalize(style, &entry.path)
                .map(EnvPath)
                .map_err(|why| ErrorBody::new(ErrorCode::GitFailed, format!("git listed an unusable path: {why}")))?;
            let key = dedupe_key(style, path.as_str());
            if found.iter().all(|(k, ..)| *k != key) {
                found.push((key, path, entry));
            }
        }
        let listed_key = |path: &EnvPath| {
            let key = dedupe_key(style, path.as_str());
            found.iter().position(|(k, ..)| *k == key)
        };
        if listed_key(&project.root).is_none() {
            return Err(ErrorBody::new(
                ErrorCode::GitFailed,
                format!("git did not list the main checkout {}", project.root),
            ));
        }
        let before = self.records(project);
        let old = project.worktrees.clone();
        let (mut metas, dropped): (Vec<WorktreeMeta>, Vec<WorktreeMeta>) =
            old.iter().cloned().partition(|m| listed_key(&m.path).is_some());
        let mut seen: Vec<bool> = vec![false; found.len()];
        let mut facts = Vec::with_capacity(found.len());
        for meta in &metas {
            if let Some(at) = listed_key(&meta.path) {
                seen[at] = true;
                facts.push((meta.path.clone(), found[at].2));
            }
        }
        for ((_, path, entry), seen) in found.iter().zip(seen) {
            if !seen {
                metas.push(WorktreeMeta {
                    hidden: false,
                    style: Style::default(),
                    path: path.clone(),
                    alias: None,
                    group: None,
                    tab_order: Vec::new(),
                });
                facts.push((path.clone(), entry));
            }
        }
        for (path, entry) in facts {
            let slot = self.facts.entry(path).or_default();
            slot.head = Some(entry.head.clone());
            slot.locked.clone_from(&entry.locked);
            slot.prunable.clone_from(&entry.prunable);
        }
        for meta in &dropped {
            self.facts.remove(&meta.path);
        }
        let terminals_closed: Vec<TermId> = self
            .terminals
            .iter()
            .filter(|t| dropped.iter().any(|m| m.path == t.worktree))
            .map(|t| t.id.clone())
            .collect();
        self.terminals.retain(|t| !terminals_closed.contains(&t.id));
        let changed = metas != old;
        self.projects[p].worktrees = metas;
        let project = &self.projects[p];
        let mut events: Vec<ProjectEvent> = dropped
            .iter()
            .map(|m| ProjectEvent::RemoveWorktree {
                id: worktree_id(&self.env, &m.path),
            })
            .collect();
        if changed {
            events.push(self.upsert(project));
        }
        for (index, record) in self.records(project).into_iter().enumerate() {
            if !before.contains(&record) {
                events.push(self.upsert_worktree(project, index));
            }
        }
        Ok(SyncOutcome {
            terminals_closed,
            events,
        })
    }

    /// `worktree.hide {id, hidden}` ("Remove from list", user 2026-12-15): the worktree stays in git and on disk;
    /// hiding forgets its terminal records (returned, their programs are ended by the caller). The main checkout
    /// is never hidden (the project is removed instead). Emits the worktree when it changed.
    pub fn set_worktree_hidden(&mut self, reference: &str, hidden: bool) -> Result<SyncOutcome, ErrorBody> {
        let (p, w) = self.resolve_worktree(reference)?;
        if w == 0 && hidden {
            return Err(ErrorBody::new(
                ErrorCode::IsMainWorktree,
                "the main checkout stays listed; remove the project instead",
            ));
        }
        let meta = &mut self.projects[p].worktrees[w];
        if meta.hidden == hidden {
            return Ok(SyncOutcome::default());
        }
        meta.hidden = hidden;
        let path = meta.path.clone();
        let terminals_closed: Vec<TermId> = if hidden {
            self.terminals
                .iter()
                .filter(|t| t.worktree == path)
                .map(|t| t.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        if hidden {
            self.keep_worktree(&path, &terminals_closed);
        }
        self.terminals.retain(|t| !terminals_closed.contains(&t.id));
        let project = &self.projects[p];
        Ok(SyncOutcome {
            terminals_closed,
            events: vec![self.upsert(project), self.upsert_worktree(project, w)],
        })
    }

    /// The status of the last scan of one worktree.
    pub fn worktree_status(&self, reference: &str) -> Option<&GitStatus> {
        let (p, w) = self.resolve_worktree(reference).ok()?;
        self.facts.get(&self.projects[p].worktrees[w].path)?.status.as_ref()
    }

    /// The git status scan of one worktree (M2.G4); `None` forgets it. Emits the worktree when it changed.
    pub fn set_worktree_status(
        &mut self,
        reference: &str,
        status: Option<GitStatus>,
    ) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let (p, w) = self.resolve_worktree(reference)?;
        let project = &self.projects[p];
        if project.kind == ProjectKind::Folder {
            return Err(no_worktrees(project));
        }
        let slot = self.facts.entry(project.worktrees[w].path.clone()).or_default();
        if slot.status == status {
            return Ok(Vec::new());
        }
        slot.status = status;
        Ok(vec![self.upsert_worktree(&self.projects[p], w)])
    }
}

#[cfg(test)]
#[path = "worktrees_tests.rs"]
mod tests;
