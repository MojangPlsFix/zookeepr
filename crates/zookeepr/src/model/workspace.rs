//! Pure workspace state and command handlers. Handlers validate, mutate and return the events to broadcast;
//! persistence and filesystem checks belong to `service`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zookeepr_proto::closed::{ClosedLimits, ClosedRec};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::ProjectId;
use zookeepr_proto::model::{
    EnvId, EnvPath, Project, ProjectEvent, ProjectKind, ProjectView, Style, TermId, TerminalRec, WaitsFor,
    WorktreeMeta, worktree_id,
};
use zookeepr_proto::statefile::StateFile;

use super::closed;
use super::names::{unique_name, validate_name};
use super::path::{PathStyle, base_name, dedupe_key, normalize, resolve};
use super::removed::Removed;
use super::worktrees::{Facts, GitRoot};

/// The `workspace.json` schema version this build reads and writes. Version 2 (M2.D1) adds git projects and pins
/// the main checkout's metadata first in each project's `worktrees`; `migrate` lifts version 1 documents.
pub const VERSION: u32 = StateFile::Workspace.version();

/// The daemon's `workspace.json`: one environment's projects (in user order) and terminal records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub version: u32,
    pub env: EnvId,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub terminals: Vec<TerminalRec>,
    /// The tabs closed lately, the last closed last ([`super::closed`]).
    /// Kept in `tabs.json` ([`super::tabs_file`]).
    #[serde(skip)]
    pub closed: Vec<ClosedRec>,
    /// Whether paths are Windows syntax; a property of the host, never persisted.
    #[serde(skip, default)]
    windows_host: bool,
    /// The environment's home folder, where typed relative paths and `~` start; empty when unknown. Runtime only.
    #[serde(skip, default)]
    home: String,
    /// Git facts per worktree path from the last listing and status scan; runtime only (D31: always re-read).
    #[serde(skip, default)]
    pub(super) facts: BTreeMap<EnvPath, Facts>,
    /// What was removed lately, the last one last; runtime only.
    #[serde(skip, default)]
    pub(super) removed: Vec<Removed>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AddOutcome {
    pub project: ProjectView,
    /// False when the root (or a path physically the same) already belonged to a project and nothing changed.
    pub created: bool,
    pub events: Vec<ProjectEvent>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RemoveOutcome {
    pub terminals_closed: Vec<TermId>,
    pub events: Vec<ProjectEvent>,
}

fn not_found(reference: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::ProjectNotFound, format!("no project {reference:?}"))
}

/// `path` cut at its first `..` component: what precedes it, with its trailing separator, and what follows it.
fn split_at_dotdot(style: PathStyle, path: &str) -> Option<(&str, &str)> {
    let mut start = 0;
    loop {
        let end = path[start..]
            .find(|c| style.is_sep(c))
            .map_or(path.len(), |at| start + at);
        if &path[start..end] == ".." {
            return Some((&path[..start], &path[end..]));
        }
        if end == path.len() {
            return None;
        }
        start = end + 1;
    }
}

/// What a project is added as.
enum Kind {
    /// With its default branch.
    Git(Option<String>),
    Folder(Option<WaitsFor>),
}

impl Workspace {
    pub fn new(env: EnvId, windows_host: bool) -> Self {
        Self {
            version: VERSION,
            env,
            projects: Vec::new(),
            terminals: Vec::new(),
            closed: Vec::new(),
            windows_host,
            home: String::new(),
            facts: BTreeMap::new(),
            removed: Vec::new(),
        }
    }

    /// Sets the home folder that typed paths start at. Anything but an absolute path in this environment's syntax
    /// leaves it unknown.
    pub fn set_home(&mut self, home: &str) {
        self.home = normalize(self.style(), home).unwrap_or_default();
    }

    /// The home folder that typed paths start at; empty when unknown.
    pub fn home(&self) -> &str {
        &self.home
    }

    /// Binds a loaded document to this daemon's environment and host syntax.
    pub fn adopt(&mut self, env: EnvId, windows_host: bool) {
        self.env = env;
        self.windows_host = windows_host;
        self.version = VERSION;
    }

    /// Whether `other` persists to the same document (runtime git facts aside).
    pub fn same_document(&self, other: &Workspace) -> bool {
        self.projects == other.projects && self.terminals == other.terminals && self.closed == other.closed
    }

    pub fn style(&self) -> PathStyle {
        PathStyle::of(&self.env, self.windows_host)
    }

    pub(super) fn view(&self, project: &Project) -> ProjectView {
        ProjectView {
            env: self.env.clone(),
            project: project.clone(),
        }
    }

    pub(super) fn upsert(&self, project: &Project) -> ProjectEvent {
        ProjectEvent::Upsert {
            project: Box::new(self.view(project)),
        }
    }

    /// Normalises a caller-supplied path in this environment's syntax.
    pub fn normalize_path(&self, raw: &str) -> Result<EnvPath, ErrorBody> {
        normalize(self.style(), raw).map(EnvPath).map_err(|why| {
            ErrorBody::bad_request(why).with_hint(format!("environment {} needs an absolute path", self.env))
        })
    }

    /// The folder a person typed (`project.add`'s path), resolved like a shell would: `~` and relative paths start
    /// at [`Workspace::home`] ([`resolve`]), then the result is cleaned in this environment's syntax. A `..` is
    /// applied to the real directory before it (`physical`), as the filesystem does, so `link/..` is the parent
    /// of what `link` points at, the directory completion listed.
    pub fn resolve_path(
        &self,
        raw: &str,
        mut physical: impl FnMut(&str) -> Option<String>,
    ) -> Result<EnvPath, ErrorBody> {
        let style = self.style();
        let sep = style.sep();
        let mut cur = resolve(style, &self.home, raw).map_err(ErrorBody::bad_request)?;
        while let Some((head, tail)) = split_at_dotdot(style, &cur) {
            let head = normalize(style, head).map_err(ErrorBody::bad_request)?;
            let real = physical(&head).unwrap_or(head);
            let parent = normalize(style, &format!("{real}{sep}..")).map_err(ErrorBody::bad_request)?;
            cur = format!("{parent}{sep}{tail}");
        }
        normalize(style, &cur).map(EnvPath).map_err(ErrorBody::bad_request)
    }

    /// `project list`: every project in user order.
    pub fn list(&self) -> Vec<ProjectView> {
        self.projects.iter().map(|p| self.view(p)).collect()
    }

    /// A project by id, else by name or alias: several projects so named are `ambiguous`, with their ids in
    /// `hint` (PLAN §Conventions).
    pub fn resolve(&self, reference: &str) -> Result<usize, ErrorBody> {
        if let Some(at) = self.projects.iter().position(|p| p.id.as_str() == reference) {
            return Ok(at);
        }
        let hits: Vec<usize> = (0..self.projects.len())
            .filter(|&at| {
                let p = &self.projects[at];
                p.name == reference || p.alias.as_deref() == Some(reference)
            })
            .collect();
        match hits[..] {
            [] => Err(not_found(reference)),
            [at] => Ok(at),
            _ => {
                let ids: Vec<&str> = hits.iter().map(|&at| self.projects[at].id.as_str()).collect();
                Err(
                    ErrorBody::new(ErrorCode::Ambiguous, format!("{reference:?} names several projects"))
                        .with_hint(ids.join(", ")),
                )
            }
        }
    }

    /// The same-physical-path guard: the project owning a worktree at `root`, by spelling (the `(env, root)` key)
    /// or, failing that, by physical location. `physical` maps a normalised path to its normalised physical
    /// spelling (symlinks resolved), or `None` when that cannot be determined.
    fn owner_of_place(&self, root: &str, physical: &mut dyn FnMut(&str) -> Option<String>) -> Option<usize> {
        let style = self.style();
        let key = dedupe_key(style, root);
        let owns = |p: &Project, key: &str| p.worktrees.iter().any(|w| dedupe_key(style, w.path.as_str()) == key);
        if let Some(at) = self.projects.iter().position(|p| owns(p, &key)) {
            return Some(at);
        }
        let place = dedupe_key(style, &physical(root)?);
        self.projects.iter().position(|p| {
            p.worktrees
                .iter()
                .any(|w| physical(w.path.as_str()).is_some_and(|q| dedupe_key(style, &q) == place))
        })
    }

    /// `project add --folder`: idempotent on the root (see [`Workspace::add_git`]).
    pub fn add_folder(
        &mut self,
        path: &str,
        name: Option<&str>,
        fresh_id: impl FnMut() -> u32,
        physical: impl FnMut(&str) -> Option<String>,
    ) -> Result<AddOutcome, ErrorBody> {
        self.add_waiting_folder(path, None, name, fresh_id, physical)
    }

    /// [`Workspace::add_folder`] for one that is a git project as soon as it has what it `waits_for`.
    pub fn add_waiting_folder(
        &mut self,
        path: &str,
        waits_for: Option<WaitsFor>,
        name: Option<&str>,
        fresh_id: impl FnMut() -> u32,
        physical: impl FnMut(&str) -> Option<String>,
    ) -> Result<AddOutcome, ErrorBody> {
        let root = self.normalize_path(path)?;
        self.add(root, Kind::Folder(waits_for), name, fresh_id, physical)
    }

    /// `project add` of a repository whose main checkout git resolution (M2.G2) found. Idempotent: a root that
    /// is, by spelling or physically, a worktree of an existing project returns that project unchanged.
    /// `fresh_id` supplies candidate id bits.
    pub fn add_git(
        &mut self,
        repo: &GitRoot,
        name: Option<&str>,
        fresh_id: impl FnMut() -> u32,
        physical: impl FnMut(&str) -> Option<String>,
    ) -> Result<AddOutcome, ErrorBody> {
        let root = self.normalize_path(&repo.root)?;
        self.add(root, Kind::Git(repo.default_branch.clone()), name, fresh_id, physical)
    }

    fn add(
        &mut self,
        root: EnvPath,
        kind: Kind,
        name: Option<&str>,
        mut fresh_id: impl FnMut() -> u32,
        mut physical: impl FnMut(&str) -> Option<String>,
    ) -> Result<AddOutcome, ErrorBody> {
        if let Some(at) = self.owner_of_place(root.as_str(), &mut physical) {
            return Ok(AddOutcome {
                project: self.view(&self.projects[at]),
                created: false,
                events: Vec::new(),
            });
        }
        let base = match name {
            Some(raw) => validate_name(raw).map_err(|why| ErrorBody::new(ErrorCode::InvalidName, why))?,
            None => base_name(self.style(), root.as_str()),
        };
        let name = unique_name(&base, self.projects.iter().map(|p| p.name.as_str()));
        let id = loop {
            let candidate = ProjectId::from_u32(fresh_id());
            if self.projects.iter().all(|p| p.id != candidate) {
                break candidate;
            }
        };
        let order = u32::try_from(self.projects.len()).unwrap_or(u32::MAX);
        let (kind, default_branch, waits_for) = match kind {
            Kind::Git(default_branch) => (ProjectKind::Git, default_branch, None),
            Kind::Folder(waits_for) => (ProjectKind::Folder, None, waits_for),
        };
        let project = Project {
            id,
            name,
            alias: None,
            icon: None,
            color: None,
            groups: Vec::new(),
            root: root.clone(),
            kind,
            default_branch,
            waits_for,
            order,
            worktrees: vec![WorktreeMeta {
                hidden: false,
                style: Style::default(),
                path: root,
                alias: None,
                group: None,
                tab_order: Vec::new(),
            }],
        };
        let events = vec![self.upsert(&project), self.upsert_worktree(&project, 0)];
        let view = self.view(&project);
        self.projects.push(project);
        Ok(AddOutcome {
            project: view,
            created: true,
            events,
        })
    }

    /// What git said about the folder project at `root`: when it is the main checkout of a repository, it is a git project
    /// from now on, under its id and with its terminals; else what it still waits for. Git that runs and makes it none (a
    /// linked worktree, one of a bare repository) is not what is missing: it is a plain folder then. Nothing changes for any
    /// other project.
    pub fn settle_folder(&mut self, root: &str, said: &Result<GitRoot, Option<WaitsFor>>) -> Vec<ProjectEvent> {
        let found = said
            .as_ref()
            .ok()
            .filter(|found| self.normalize_path(&found.root).is_ok_and(|main| main.as_str() == root));
        let folder = |p: &&mut Project| p.kind == ProjectKind::Folder && p.root.as_str() == root;
        let Some(project) = self.projects.iter_mut().find(folder) else {
            return Vec::new();
        };
        let before = (project.kind, project.waits_for);
        if let Some(found) = found {
            project.kind = ProjectKind::Git;
            project.default_branch.clone_from(&found.default_branch);
        }
        project.waits_for = match said {
            Err(Some(lacking)) => Some(*lacking),
            Err(None) => project.waits_for.filter(|waits_for| *waits_for == WaitsFor::Repository),
            Ok(_) => None,
        };
        if (project.kind, project.waits_for) == before {
            return Vec::new();
        }
        let project = project.clone();
        vec![self.upsert(&project)]
    }

    /// `project remove`: forgets the project, its worktrees and its terminal records; nothing on disk is touched.
    /// Every worktree is removed before its project. Refused with `busy` while an agent in one of its worktrees
    /// works or waits, unless `force` ([`crate::term::control::removal_set`], AC-PROJ-10); nothing changes then.
    pub fn remove(&mut self, reference: &str, force: bool) -> Result<RemoveOutcome, ErrorBody> {
        let at = self.resolve(reference)?;
        for worktree in &self.projects[at].worktrees {
            crate::term::control::removal_set(&self.terminals, &worktree.path, |_| false, force)?;
        }
        let worktrees = &self.projects[at].worktrees;
        let terminals_closed: Vec<TermId> = self
            .terminals
            .iter()
            .filter(|t| worktrees.iter().any(|w| w.path == t.worktree))
            .map(|t| t.id.clone())
            .collect();
        self.keep_project(at, &terminals_closed);
        let gone = self.projects.remove(at);
        let owned: Vec<&EnvPath> = gone.worktrees.iter().map(|w| &w.path).collect();
        self.terminals.retain(|t| !terminals_closed.contains(&t.id));
        let mut events: Vec<ProjectEvent> = owned
            .iter()
            .map(|path| ProjectEvent::RemoveWorktree {
                id: worktree_id(&self.env, path),
            })
            .collect();
        for path in owned {
            self.facts.remove(path);
        }
        events.push(ProjectEvent::Remove { id: gone.id });
        events.extend(self.renumber());
        Ok(RemoveOutcome {
            terminals_closed,
            events,
        })
    }

    /// `project update`: moves the project to `position` (clamped) in the user order.
    pub fn update_order(&mut self, reference: &str, position: u32) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let from = self.resolve(reference)?;
        let to = usize::try_from(position)
            .unwrap_or(usize::MAX)
            .min(self.projects.len() - 1);
        let moved = self.projects.remove(from);
        self.projects.insert(to, moved);
        Ok(self.renumber())
    }

    /// Makes `order` the dense index again; one `upsert` per project whose value changed.
    pub(super) fn renumber(&mut self) -> Vec<ProjectEvent> {
        let mut changed = Vec::new();
        for (index, project) in self.projects.iter_mut().enumerate() {
            let order = u32::try_from(index).unwrap_or(u32::MAX);
            if project.order != order {
                project.order = order;
                changed.push(index);
            }
        }
        changed.into_iter().map(|i| self.upsert(&self.projects[i])).collect()
    }

    fn owner_of(&self, worktree: &EnvPath) -> Option<usize> {
        self.projects
            .iter()
            .position(|p| p.worktrees.iter().any(|w| w.path == *worktree))
    }

    /// Records a new terminal tab, the last of its worktree's, or of the pinned ones there.
    pub fn add_terminal(&mut self, rec: TerminalRec) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let Some(owner) = self.owner_of(&rec.worktree) else {
            return Err(ErrorBody::new(
                ErrorCode::WorktreeNotFound,
                format!("no worktree at {}", rec.worktree),
            ));
        };
        if self.terminals.iter().any(|t| t.id == rec.id) {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                format!("terminal {} exists", rec.id),
            ));
        }
        self.push_terminal(rec);
        Ok(vec![self.upsert(&self.projects[owner])])
    }

    /// [`Workspace::add_terminal`] of one that is fit to be added, in a worktree or not.
    pub(super) fn push_terminal(&mut self, rec: TerminalRec) {
        let worktree = rec.worktree.clone();
        self.terminals.push(rec);
        self.arrange(&worktree, &self.tab_ids(&worktree));
    }

    /// The tabs of the worktree at `worktree` as the list has them.
    fn tab_ids(&self, worktree: &EnvPath) -> Vec<TermId> {
        let tabs = self.terminals.iter().filter(|rec| rec.worktree == *worktree);
        tabs.map(|rec| rec.id.clone()).collect()
    }

    /// Puts the tabs of the worktree at `worktree` into the order `tabs`, the pinned ones before all others (AC-TABS-43): in
    /// the list, where they keep the slots they have together, and in its project. Every way a tab comes, moves, returns or
    /// is pinned ends here.
    fn arrange(&mut self, worktree: &EnvPath, tabs: &[TermId]) -> Vec<ProjectEvent> {
        let slots: Vec<usize> = (0..self.terminals.len())
            .filter(|&at| self.terminals[at].worktree == *worktree)
            .collect();
        let mut recs: Vec<TerminalRec> = slots.iter().map(|&at| self.terminals[at].clone()).collect();
        recs.sort_by_key(|rec| (!rec.pinned, tabs.iter().position(|id| *id == rec.id)));
        let order: Vec<TermId> = recs.iter().map(|rec| rec.id.clone()).collect();
        for (slot, rec) in slots.into_iter().zip(recs) {
            self.terminals[slot] = rec;
        }
        let Some(owner) = self.owner_of(worktree) else {
            return Vec::new();
        };
        let mut metas = self.projects[owner].worktrees.iter_mut();
        match metas.find(|meta| meta.path == *worktree) {
            Some(meta) if meta.tab_order != order => meta.tab_order = order,
            _ => return Vec::new(),
        }
        vec![self.upsert(&self.projects[owner])]
    }

    /// The pin of a tab of the worktree at `worktree` came or went: it is the last of the pinned ones now, or the first of the
    /// others.
    pub(super) fn pin_changed(&mut self, worktree: &EnvPath) -> Vec<ProjectEvent> {
        self.arrange(worktree, &self.tab_ids(worktree))
    }

    /// The order of a document that a build without pins wrote.
    pub(super) fn put_pinned_first(&mut self) {
        let pinned = self.terminals.iter().filter(|rec| rec.pinned);
        let worktrees: BTreeSet<EnvPath> = pinned.map(|rec| rec.worktree.clone()).collect();
        for worktree in worktrees {
            self.arrange(&worktree, &self.tab_ids(&worktree));
        }
    }

    /// [`Workspace::remove_terminal`] of a tab that is closed at `now_ms`: a note of it is kept within `limits`.
    pub fn close_terminal(
        &mut self,
        id: &TermId,
        now_ms: u64,
        limits: ClosedLimits,
    ) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let note = closed::note(&self.terminals[self.terminal_index(id)?], now_ms);
        let events = self.remove_terminal(id)?;
        self.closed.extend(note);
        closed::prune(&mut self.closed, now_ms, limits);
        Ok(events)
    }

    /// Drops a terminal record and its place in the tab order; the other tabs keep theirs.
    pub fn remove_terminal(&mut self, id: &TermId) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let at = self.terminal_index(id)?;
        let rec = self.terminals.remove(at);
        let Some(owner) = self.owner_of(&rec.worktree) else {
            return Ok(Vec::new());
        };
        for meta in &mut self.projects[owner].worktrees {
            meta.tab_order.retain(|t| t != id);
        }
        Ok(vec![self.upsert(&self.projects[owner])])
    }

    /// Moves a tab to `index` among the tabs of its worktree, as near to it as its pin or the pins of others let it.
    pub fn move_tab(&mut self, id: &TermId, index: usize) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let worktree = self.terminals[self.terminal_index(id)?].worktree.clone();
        let mut tabs = self.tab_ids(&worktree);
        tabs.retain(|tab| tab != id);
        tabs.insert(index.min(tabs.len()), id.clone());
        Ok(self.arrange(&worktree, &tabs))
    }

    /// The tab goes behind the tabs of the worktree at `worktree`, a pinned one behind its pinned ones; nothing for the one it is in.
    pub fn move_to_worktree(&mut self, id: &TermId, worktree: &EnvPath) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let mut rec = self.terminals[self.terminal_index(id)?].clone();
        if rec.worktree == *worktree {
            return Ok(Vec::new());
        }
        let meta = self.projects.iter().flat_map(|p| &p.worktrees);
        // A tab in one that is off the list could not be reached.
        if !meta.filter(|w| !w.hidden).any(|w| w.path == *worktree) {
            return Err(ErrorBody::new(
                ErrorCode::WorktreeNotFound,
                format!("no worktree at {worktree} in the app's list"),
            ));
        }
        let mut events = self.remove_terminal(id)?;
        rec.worktree.clone_from(worktree);
        events.extend(self.add_terminal(rec)?);
        Ok(events)
    }

    fn terminal_index(&self, id: &TermId) -> Result<usize, ErrorBody> {
        self.terminals
            .iter()
            .position(|t| t.id == *id)
            .ok_or_else(|| ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}")))
    }

    /// The terminals of one worktree, in tab order (records missing from the order follow in creation order).
    pub fn tabs(&self, reference: &str) -> Result<Vec<&TerminalRec>, ErrorBody> {
        let project = &self.projects[self.resolve(reference)?];
        let mut out = Vec::new();
        for meta in &project.worktrees {
            for id in &meta.tab_order {
                out.extend(self.terminals.iter().find(|t| t.id == *id));
            }
            out.extend(
                self.terminals
                    .iter()
                    .filter(|t| t.worktree == meta.path && !meta.tab_order.contains(&t.id)),
            );
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
