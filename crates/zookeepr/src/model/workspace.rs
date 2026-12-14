//! Pure workspace state and command handlers. Handlers validate, mutate and return the events to broadcast;
//! persistence and filesystem checks belong to `service`.

use serde::{Deserialize, Serialize};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::{ProjectId, WorktreeId};
use zookeepr_proto::model::{
    EnvId, EnvPath, Project, ProjectEvent, ProjectKind, ProjectView, TermId, TerminalRec, Worktree, WorktreeMeta,
    worktree_id,
};

use super::names::{unique_name, validate_name};
use super::path::{PathStyle, base_name, dedupe_key, normalize};

/// The `workspace.json` schema version this build reads and writes.
pub const VERSION: u32 = 1;

/// The daemon's `workspace.json`: one environment's projects (in user order) and terminal records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub version: u32,
    pub env: EnvId,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub terminals: Vec<TerminalRec>,
    /// Whether paths are Windows syntax; a property of the host, never persisted.
    #[serde(skip, default)]
    windows_host: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AddOutcome {
    pub project: ProjectView,
    /// False when `(env, root)` already existed and nothing changed.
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

impl Workspace {
    pub fn new(env: EnvId, windows_host: bool) -> Self {
        Self {
            version: VERSION,
            env,
            projects: Vec::new(),
            terminals: Vec::new(),
            windows_host,
        }
    }

    /// Binds a loaded document to this daemon's environment and host syntax.
    pub fn adopt(&mut self, env: EnvId, windows_host: bool) {
        self.env = env;
        self.windows_host = windows_host;
        self.version = VERSION;
    }

    fn style(&self) -> PathStyle {
        PathStyle::of(&self.env, self.windows_host)
    }

    fn view(&self, project: &Project) -> ProjectView {
        ProjectView {
            env: self.env.clone(),
            project: project.clone(),
        }
    }

    fn upsert(&self, project: &Project) -> ProjectEvent {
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

    /// `project list`: every project in user order.
    pub fn list(&self) -> Vec<ProjectView> {
        self.projects.iter().map(|p| self.view(p)).collect()
    }

    /// A project by id or by (unique) name.
    pub fn resolve(&self, reference: &str) -> Result<usize, ErrorBody> {
        self.projects
            .iter()
            .position(|p| p.id.as_str() == reference)
            .or_else(|| self.projects.iter().position(|p| p.name == reference))
            .ok_or_else(|| not_found(reference))
    }

    /// `project add --folder`: idempotent on the `(env, root)` key. `fresh_id` supplies candidate id bits.
    pub fn add_folder(
        &mut self,
        path: &str,
        name: Option<&str>,
        mut fresh_id: impl FnMut() -> u32,
    ) -> Result<AddOutcome, ErrorBody> {
        let style = self.style();
        let root = self.normalize_path(path)?;
        let key = dedupe_key(style, root.as_str());
        if let Some(existing) = self.projects.iter().find(|p| dedupe_key(style, p.root.as_str()) == key) {
            return Ok(AddOutcome {
                project: self.view(existing),
                created: false,
                events: Vec::new(),
            });
        }
        let base = match name {
            Some(raw) => validate_name(raw).map_err(|why| ErrorBody::new(ErrorCode::InvalidName, why))?,
            None => base_name(style, root.as_str()),
        };
        let name = unique_name(&base, self.projects.iter().map(|p| p.name.as_str()));
        let id = loop {
            let candidate = ProjectId::from_u32(fresh_id());
            if self.projects.iter().all(|p| p.id != candidate) {
                break candidate;
            }
        };
        let order = u32::try_from(self.projects.len()).unwrap_or(u32::MAX);
        let project = Project {
            id,
            name,
            alias: None,
            icon: None,
            color: None,
            groups: Vec::new(),
            root: root.clone(),
            kind: ProjectKind::Folder,
            order,
            worktrees: vec![WorktreeMeta {
                path: root,
                alias: None,
                group: None,
                tab_order: Vec::new(),
            }],
        };
        let event = self.upsert(&project);
        let view = self.view(&project);
        self.projects.push(project);
        Ok(AddOutcome {
            project: view,
            created: true,
            events: vec![event],
        })
    }

    /// `project remove`: forgets the project and its terminal records; nothing on disk is touched.
    pub fn remove(&mut self, reference: &str) -> Result<RemoveOutcome, ErrorBody> {
        let at = self.resolve(reference)?;
        let gone = self.projects.remove(at);
        let owned: Vec<&EnvPath> = gone.worktrees.iter().map(|w| &w.path).collect();
        let terminals_closed: Vec<TermId> = self
            .terminals
            .iter()
            .filter(|t| owned.contains(&&t.worktree))
            .map(|t| t.id.clone())
            .collect();
        self.terminals.retain(|t| !terminals_closed.contains(&t.id));
        let mut events = vec![ProjectEvent::Remove { id: gone.id }];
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
    fn renumber(&mut self) -> Vec<ProjectEvent> {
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

    /// The project's single implicit worktree.
    pub fn worktrees(&self, reference: &str) -> Result<Vec<Worktree>, ErrorBody> {
        let project = &self.projects[self.resolve(reference)?];
        Ok(project
            .worktrees
            .iter()
            .map(|meta| Worktree {
                id: worktree_id(&self.env, &meta.path),
                project: project.id.clone(),
                path: meta.path.clone(),
                is_main: true,
            })
            .collect())
    }

    /// The owner of a worktree id.
    pub fn project_of_worktree(&self, id: &WorktreeId) -> Option<&Project> {
        self.projects
            .iter()
            .find(|p| p.worktrees.iter().any(|w| worktree_id(&self.env, &w.path) == *id))
    }

    fn owner_of(&self, worktree: &EnvPath) -> Option<usize> {
        self.projects
            .iter()
            .position(|p| p.worktrees.iter().any(|w| w.path == *worktree))
    }

    /// Records a new terminal tab, appended to its worktree's tab order.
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
        if let Some(meta) = self.projects[owner]
            .worktrees
            .iter_mut()
            .find(|w| w.path == rec.worktree)
        {
            meta.tab_order.push(rec.id.clone());
        }
        self.terminals.push(rec);
        Ok(vec![self.upsert(&self.projects[owner])])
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

    /// Moves a tab to `index` (clamped) in its worktree's tab order.
    pub fn move_tab(&mut self, id: &TermId, index: usize) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let rec = &self.terminals[self.terminal_index(id)?];
        let Some(owner) = self.owner_of(&rec.worktree) else {
            return Ok(Vec::new());
        };
        let worktree = rec.worktree.clone();
        let Some(meta) = self.projects[owner].worktrees.iter_mut().find(|w| w.path == worktree) else {
            return Ok(Vec::new());
        };
        let Some(from) = meta.tab_order.iter().position(|t| t == id) else {
            return Ok(Vec::new());
        };
        let to = index.min(meta.tab_order.len() - 1);
        if from == to {
            return Ok(Vec::new());
        }
        let tab = meta.tab_order.remove(from);
        meta.tab_order.insert(to, tab);
        Ok(vec![self.upsert(&self.projects[owner])])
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
mod tests {
    use zookeepr_proto::model::{Creator, TermKind, TermState};

    use super::*;

    fn counter() -> impl FnMut() -> u32 {
        let mut n = 0;
        move || {
            n += 1;
            n
        }
    }

    fn posix() -> Workspace {
        Workspace::new(EnvId::Native, false)
    }

    fn windows() -> Workspace {
        Workspace::new(EnvId::Native, true)
    }

    fn add(ws: &mut Workspace, path: &str) -> AddOutcome {
        ws.add_folder(path, None, counter_from(ws)).expect("add")
    }

    /// Ids that cannot collide with the ones already in `ws`.
    fn counter_from(ws: &Workspace) -> impl FnMut() -> u32 + use<> {
        let mut n = 1000 + u32::try_from(ws.projects.len()).unwrap();
        move || {
            n += 1;
            n
        }
    }

    fn term(id: u32, worktree: &str) -> TerminalRec {
        TerminalRec {
            id: TermId::from_u32(id),
            worktree: EnvPath(worktree.to_owned()),
            kind: TermKind::Shell,
            argv: vec!["sh".to_owned()],
            start_cwd: EnvPath(worktree.to_owned()),
            last_cwd: None,
            title_user: None,
            size: (80, 24),
            state: TermState::Running,
            status: Default::default(),
            created_by: Creator::App,
            pid_start: None,
            retry: None,
        }
    }

    fn names(ws: &Workspace) -> Vec<&str> {
        ws.projects.iter().map(|p| p.name.as_str()).collect()
    }

    fn orders(ws: &Workspace) -> Vec<u32> {
        ws.projects.iter().map(|p| p.order).collect()
    }

    #[test]
    fn add_returns_folder_project_with_one_worktree() {
        let mut ws = posix();
        let out = ws.add_folder("/tmp/notes/", None, counter()).unwrap();
        assert!(out.created);
        let p = &out.project.project;
        assert_eq!(out.project.env, EnvId::Native);
        assert_eq!(p.id, ProjectId::from_u32(1));
        assert_eq!(p.name, "notes");
        assert_eq!(p.root.as_str(), "/tmp/notes");
        assert_eq!(p.kind, ProjectKind::Folder);
        assert_eq!(p.order, 0);
        assert_eq!(p.worktrees.len(), 1);
        assert_eq!(p.worktrees[0].path, p.root);
        assert!(p.worktrees[0].tab_order.is_empty());
        assert_eq!(
            out.events,
            vec![ProjectEvent::Upsert {
                project: Box::new(out.project.clone())
            }]
        );
        assert_eq!(ws.list(), vec![out.project]);
    }

    #[test]
    fn add_is_idempotent_on_root_without_events() {
        let mut ws = posix();
        let first = add(&mut ws, "/a/notes");
        let again = ws.add_folder("/a//notes/./", Some("other"), counter()).unwrap();
        assert!(!again.created);
        assert!(again.events.is_empty());
        assert_eq!(again.project, first.project);
        assert_eq!(ws.projects.len(), 1);
        assert_eq!(ws.projects[0].name, "notes");
    }

    #[test]
    fn posix_dedupe_is_case_sensitive() {
        let mut ws = posix();
        add(&mut ws, "/a/App");
        let other = add(&mut ws, "/a/app");
        assert!(other.created);
        assert_eq!(ws.projects.len(), 2);
    }

    #[test]
    fn windows_dedupe_ignores_case_and_separators_and_keeps_first_spelling() {
        let mut ws = windows();
        let first = add(&mut ws, "C:\\src\\app");
        let again = add(&mut ws, "c:/SRC/App\\");
        assert!(!again.created);
        assert_eq!(again.project.project.id, first.project.project.id);
        assert_eq!(again.project.project.root.as_str(), "C:\\src\\app");
        assert_eq!(ws.projects.len(), 1);
    }

    #[test]
    fn dedupe_is_per_environment() {
        let mut native = posix();
        let mut wsl = Workspace::new(EnvId::Wsl("U".into()), true);
        add(&mut native, "/a/x");
        let out = add(&mut wsl, "/a/x");
        assert_eq!(out.project.env, EnvId::Wsl("U".into()));
        assert_eq!(out.project.project.root.as_str(), "/a/x");
    }

    #[test]
    fn wsl_refuses_windows_paths() {
        let mut wsl = Workspace::new(EnvId::Wsl("U".into()), true);
        for bad in ["C:\\a", "\\\\wsl$\\U\\home", "rel/path", ""] {
            let err = wsl.add_folder(bad, None, counter()).unwrap_err();
            assert_eq!(err.code, ErrorCode::BadRequest, "{bad:?}");
        }
        assert!(wsl.projects.is_empty());
    }

    #[test]
    fn relative_path_is_bad_request_with_hint() {
        let err = posix().add_folder("notes", None, counter()).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest);
        assert!(err.hint.unwrap().contains("native"));
    }

    #[test]
    fn names_are_unique_and_not_reused() {
        let mut ws = posix();
        for dir in ["a", "b", "c"] {
            add(&mut ws, &format!("/{dir}/app"));
        }
        assert_eq!(names(&ws), ["app", "app-2", "app-3"]);
        ws.remove("app").unwrap();
        assert_eq!(names(&ws), ["app-2", "app-3"]);
        add(&mut ws, "/d/app");
        assert_eq!(names(&ws), ["app-2", "app-3", "app-4"]);
    }

    #[test]
    fn explicit_name_is_validated_trimmed_and_uniquified() {
        let mut ws = posix();
        let out = ws.add_folder("/a/x", Some("  mine "), counter()).unwrap();
        assert_eq!(out.project.project.name, "mine");
        let clash = ws.add_folder("/b/y", Some("mine"), counter_from(&ws.clone())).unwrap();
        assert_eq!(clash.project.project.name, "mine-2");
        for bad in ["", "  ", "a\nb"] {
            let err = ws.add_folder("/c/z", Some(bad), counter()).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidName);
        }
        assert_eq!(ws.projects.len(), 2);
    }

    #[test]
    fn root_directory_gets_a_name() {
        let mut ws = posix();
        assert_eq!(add(&mut ws, "/").project.project.name, "root");
    }

    #[test]
    fn id_collisions_draw_again() {
        let mut ws = posix();
        add(&mut ws, "/a"); // takes id 1001
        let mut bits = [1001u32, 1001, 77].into_iter();
        let out = ws.add_folder("/b", None, || bits.next().unwrap()).unwrap();
        assert_eq!(out.project.project.id, ProjectId::from_u32(77));
    }

    #[test]
    fn order_follows_insertion() {
        let mut ws = posix();
        for dir in ["a", "b", "c"] {
            add(&mut ws, &format!("/{dir}"));
        }
        assert_eq!(orders(&ws), [0, 1, 2]);
        assert_eq!(
            ws.list().iter().map(|v| v.project.name.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn resolve_by_id_or_name() {
        let mut ws = posix();
        add(&mut ws, "/a");
        let b = add(&mut ws, "/b");
        assert_eq!(ws.resolve("b").unwrap(), 1);
        assert_eq!(ws.resolve(b.project.project.id.as_str()).unwrap(), 1);
        assert_eq!(ws.resolve("a").unwrap(), 0);
        assert_eq!(ws.resolve("nope").unwrap_err().code, ErrorCode::ProjectNotFound);
    }

    #[test]
    fn remove_emits_remove_then_renumbers_followers() {
        let mut ws = posix();
        let a = add(&mut ws, "/a").project.project.id;
        add(&mut ws, "/b");
        add(&mut ws, "/c");
        let out = ws.remove("a").unwrap();
        assert!(out.terminals_closed.is_empty());
        assert_eq!(out.events.len(), 3);
        assert_eq!(out.events[0], ProjectEvent::Remove { id: a });
        for (event, (name, order)) in out.events[1..].iter().zip([("b", 0), ("c", 1)]) {
            let ProjectEvent::Upsert { project } = event else {
                panic!("{event:?}")
            };
            assert_eq!((project.project.name.as_str(), project.project.order), (name, order));
        }
        assert_eq!(orders(&ws), [0, 1]);
    }

    #[test]
    fn remove_last_project_emits_only_remove() {
        let mut ws = posix();
        add(&mut ws, "/a");
        add(&mut ws, "/b");
        let out = ws.remove("b").unwrap();
        assert_eq!(out.events.len(), 1);
        assert!(matches!(out.events[0], ProjectEvent::Remove { .. }));
    }

    #[test]
    fn remove_unknown_changes_nothing() {
        let mut ws = posix();
        add(&mut ws, "/a");
        let before = ws.clone();
        assert_eq!(ws.remove("zzz").unwrap_err().code, ErrorCode::ProjectNotFound);
        assert_eq!(ws, before);
    }

    #[test]
    fn remove_closes_only_its_own_terminals() {
        let mut ws = posix();
        add(&mut ws, "/a");
        add(&mut ws, "/b");
        ws.add_terminal(term(1, "/a")).unwrap();
        ws.add_terminal(term(2, "/b")).unwrap();
        ws.add_terminal(term(3, "/a")).unwrap();
        let out = ws.remove("a").unwrap();
        assert_eq!(out.terminals_closed, vec![TermId::from_u32(1), TermId::from_u32(3)]);
        assert_eq!(ws.terminals.len(), 1);
        assert_eq!(ws.terminals[0].id, TermId::from_u32(2));
    }

    #[test]
    fn update_moves_and_renumbers() {
        let mut ws = posix();
        for dir in ["a", "b", "c", "d"] {
            add(&mut ws, &format!("/{dir}"));
        }
        let events = ws.update_order("d", 1).unwrap();
        assert_eq!(names(&ws), ["a", "d", "b", "c"]);
        assert_eq!(orders(&ws), [0, 1, 2, 3]);
        let changed: Vec<&str> = events
            .iter()
            .map(|e| match e {
                ProjectEvent::Upsert { project } => project.project.name.as_str(),
                ProjectEvent::Remove { .. } => panic!("unexpected remove"),
            })
            .collect();
        assert_eq!(changed, ["d", "b", "c"]);
    }

    #[test]
    fn update_forward_clamps_and_noop_is_silent() {
        let mut ws = posix();
        for dir in ["a", "b", "c"] {
            add(&mut ws, &format!("/{dir}"));
        }
        ws.update_order("a", 99).unwrap();
        assert_eq!(names(&ws), ["b", "c", "a"]);
        assert_eq!(orders(&ws), [0, 1, 2]);
        assert!(ws.update_order("a", 2).unwrap().is_empty());
        assert!(ws.update_order("b", 0).unwrap().is_empty());
        assert_eq!(ws.update_order("x", 0).unwrap_err().code, ErrorCode::ProjectNotFound);
        ws.update_order("a", 0).unwrap();
        assert_eq!(names(&ws), ["a", "b", "c"]);
        ws.update_order("b", u32::MAX).unwrap();
        assert_eq!(names(&ws), ["a", "c", "b"]);
    }

    #[test]
    fn implicit_worktree_is_main_with_stable_id() {
        let mut ws = posix();
        let p = add(&mut ws, "/a/notes").project.project;
        let wts = ws.worktrees("notes").unwrap();
        assert_eq!(wts.len(), 1);
        assert!(wts[0].is_main);
        assert_eq!(wts[0].project, p.id);
        assert_eq!(wts[0].path, p.root);
        assert_eq!(wts[0].id, worktree_id(&EnvId::Native, &p.root));
        assert_eq!(ws.project_of_worktree(&wts[0].id).map(|q| &q.id), Some(&p.id));
        assert!(ws.project_of_worktree(&WorktreeId::from_u32(1)).is_none());
        assert_eq!(ws.worktrees("zz").unwrap_err().code, ErrorCode::ProjectNotFound);
    }

    #[test]
    fn terminals_append_to_tab_order_and_emit_owner_upsert() {
        let mut ws = posix();
        add(&mut ws, "/a");
        let events = ws.add_terminal(term(1, "/a")).unwrap();
        ws.add_terminal(term(2, "/a")).unwrap();
        let ProjectEvent::Upsert { project } = &events[0] else {
            panic!()
        };
        assert_eq!(project.project.worktrees[0].tab_order, vec![TermId::from_u32(1)]);
        assert_eq!(
            ws.projects[0].worktrees[0].tab_order,
            vec![TermId::from_u32(1), TermId::from_u32(2)]
        );
        assert_eq!(ws.terminals.len(), 2);
    }

    #[test]
    fn terminal_needs_a_worktree_and_a_fresh_id() {
        let mut ws = posix();
        add(&mut ws, "/a");
        assert_eq!(
            ws.add_terminal(term(1, "/zzz")).unwrap_err().code,
            ErrorCode::WorktreeNotFound
        );
        ws.add_terminal(term(1, "/a")).unwrap();
        assert_eq!(ws.add_terminal(term(1, "/a")).unwrap_err().code, ErrorCode::Conflict);
        assert_eq!(ws.terminals.len(), 1);
        assert_eq!(ws.projects[0].worktrees[0].tab_order.len(), 1);
    }

    #[test]
    fn closing_a_tab_keeps_the_rest_of_the_order() {
        let mut ws = posix();
        add(&mut ws, "/a");
        for n in 1..=3 {
            ws.add_terminal(term(n, "/a")).unwrap();
        }
        let events = ws.remove_terminal(&TermId::from_u32(2)).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            ws.projects[0].worktrees[0].tab_order,
            vec![TermId::from_u32(1), TermId::from_u32(3)]
        );
        assert_eq!(ws.terminals.len(), 2);
        assert_eq!(
            ws.remove_terminal(&TermId::from_u32(2)).unwrap_err().code,
            ErrorCode::TerminalNotFound
        );
    }

    #[test]
    fn move_tab_reorders_clamps_and_noop_is_silent() {
        let mut ws = posix();
        add(&mut ws, "/a");
        for n in 1..=3 {
            ws.add_terminal(term(n, "/a")).unwrap();
        }
        let order = |ws: &Workspace| -> Vec<TermId> { ws.projects[0].worktrees[0].tab_order.clone() };
        let t = TermId::from_u32;
        assert_eq!(ws.move_tab(&t(3), 0).unwrap().len(), 1);
        assert_eq!(order(&ws), [t(3), t(1), t(2)]);
        assert!(ws.move_tab(&t(3), 0).unwrap().is_empty());
        ws.move_tab(&t(3), 99).unwrap();
        assert_eq!(order(&ws), [t(1), t(2), t(3)]);
        assert!(ws.move_tab(&t(3), 99).unwrap().is_empty());
        ws.move_tab(&t(1), 1).unwrap();
        assert_eq!(order(&ws), [t(2), t(1), t(3)]);
        assert_eq!(ws.move_tab(&t(9), 0).unwrap_err().code, ErrorCode::TerminalNotFound);
    }

    #[test]
    fn tabs_follow_tab_order_then_unordered_records() {
        let mut ws = posix();
        add(&mut ws, "/a");
        add(&mut ws, "/b");
        for (n, wt) in [(1, "/a"), (2, "/a"), (3, "/b"), (4, "/a")] {
            ws.add_terminal(term(n, wt)).unwrap();
        }
        let t = TermId::from_u32;
        ws.move_tab(&t(4), 0).unwrap();
        let ids =
            |ws: &Workspace, p: &str| -> Vec<TermId> { ws.tabs(p).unwrap().iter().map(|r| r.id.clone()).collect() };
        assert_eq!(ids(&ws, "a"), [t(4), t(1), t(2)]);
        assert_eq!(ids(&ws, "b"), [t(3)]);
        // A record missing from the order (hand-edited file) still shows, after the ordered ones.
        ws.projects[0].worktrees[0].tab_order.retain(|id| *id != t(1));
        assert_eq!(ids(&ws, "a"), [t(4), t(2), t(1)]);
        assert_eq!(ws.tabs("zz").unwrap_err().code, ErrorCode::ProjectNotFound);
    }

    #[test]
    fn document_shape_matches_plan() {
        let mut ws = Workspace::new(EnvId::Wsl("Ubuntu".into()), false);
        add(&mut ws, "/home/u/notes");
        ws.add_terminal(term(0x7a01c3e2, "/home/u/notes")).unwrap();
        let json = serde_json::to_value(&ws).unwrap();
        assert_eq!(json["version"], 1);
        assert_eq!(json["env"], "wsl:Ubuntu");
        assert!(json.get("windows_host").is_none());
        let p = &json["projects"][0];
        assert_eq!(p["kind"], "folder");
        assert_eq!(p["root"], "/home/u/notes");
        assert_eq!(p["order"], 0);
        assert_eq!(p["worktrees"][0]["tab_order"][0], "t_7a01c3e2");
        assert_eq!(json["terminals"][0]["worktree"], "/home/u/notes");
        let back: Workspace = serde_json::from_value(json).unwrap();
        assert_eq!(back.projects, ws.projects);
        assert_eq!(back.terminals, ws.terminals);
    }

    #[test]
    fn adopt_rebinds_environment_and_syntax() {
        let mut ws = Workspace::new(EnvId::Native, false);
        ws.version = 0;
        ws.adopt(EnvId::Wsl("U".into()), true);
        assert_eq!(ws.env, EnvId::Wsl("U".into()));
        assert_eq!(ws.version, VERSION);
        // Native-Windows would accept `C:\x`; the adopted WSL env must not.
        assert!(ws.normalize_path("C:\\x").is_err());
        let mut native = Workspace::new(EnvId::Wsl("U".into()), false);
        native.adopt(EnvId::Native, true);
        assert_eq!(native.normalize_path("c:/x").unwrap().as_str(), "C:\\x");
    }
}
