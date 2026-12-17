//! The daemon's git service (M2.G2, G3, G5, P7): project resolution for `project.add`, the worktree listing that
//! `worktree.list` and every refresh apply to the workspace model, and the refresh triggers (OSC 133 D, OSC 7,
//! the attached app's `app.view`, the 60 s fallback) on the daemon clock and timer thread. IO shell: the
//! decisions live in `git::{resolve, list, refresh}`; folder projects never reach it (D37). Worktree create, remove
//! and branch inspection (M2.P1, P6, P9) are in `worktree`.

pub(super) mod worktree;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak, mpsc};
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{EnvPath, ProjectKind, ProjectView, TermId, worktree_id};

use super::Shared;
use crate::exec;
use crate::git::porcelain::Worktree;
use crate::git::refresh::{Due, Focus, Outcome, Scope, Triggers};
use crate::git::{Mode, Refresher, Runner, list, resolve, script};
use crate::model::{GitRoot, Outcome as Changed, PathStyle, Workspace, contains, normalize};
use crate::term::ExitWait;

/// How long `project.remove` waits for the programs of the terminals it closes to exit.
pub(crate) const CLOSE_WAIT: Duration = Duration::from_secs(5);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The root of the git project `pick` finds in `ws`.
fn git_root(ws: &Workspace, pick: impl Fn(&zookeepr_proto::model::Project) -> bool) -> Option<String> {
    ws.projects
        .iter()
        .find(|p| p.kind == ProjectKind::Git && pick(p))
        .map(|p| p.root.as_str().to_owned())
}

pub(crate) struct Git {
    shared: OnceLock<Weak<Shared>>,
    run: Runner,
    refresher: Refresher,
    /// Set when the server drains: no refresh starts and a running one starts no further git command, so the
    /// daemon's end does not wait for (or cut off) git it started while stopping.
    stopped: Arc<AtomicBool>,
    triggers: Mutex<Triggers>,
    /// Roots of the git projects this daemon run has listed successfully.
    listed: Mutex<HashSet<String>>,
    /// One mutation per project at a time (create, remove).
    mutations: worktree::Mutations,
    /// Per project root, how many listings a create or remove applied: a refresh requested before the latest one
    /// may have listed before it, so its outcome is dropped (the mutation requests a fresh refresh).
    adopted: Mutex<HashMap<String, u64>>,
    /// Roots whose last listing caught a `git worktree add` midway and that were asked to list again.
    relisting: Mutex<HashSet<String>>,
}

impl Git {
    pub(super) fn new() -> Git {
        let run: Runner = Arc::new(exec::run);
        let stopped = Arc::new(AtomicBool::new(false));
        let refresh_run: Runner = {
            let (run, stopped) = (Arc::clone(&run), Arc::clone(&stopped));
            Arc::new(move |req| {
                if stopped.load(Ordering::Acquire) {
                    return Err(exec::ExecError::Pool("the core is stopping".into()));
                }
                run(req)
            })
        };
        Git {
            shared: OnceLock::new(),
            refresher: Refresher::new(Mode::native(), refresh_run),
            run,
            stopped,
            triggers: Mutex::new(Triggers::default()),
            listed: Mutex::new(HashSet::new()),
            mutations: Mutex::default(),
            adopted: Mutex::default(),
            relisting: Mutex::default(),
        }
    }

    /// Ties the service to its server once the server is shared; refreshes and triggers start only then.
    pub(super) fn bind(&self, shared: &Arc<Shared>) {
        // A second bind is the same server.
        let _ = self.shared.set(Arc::downgrade(shared));
    }

    fn shared(&self) -> Option<Arc<Shared>> {
        self.shared.get()?.upgrade()
    }

    /// The server drains: refreshes stop (see [`Git::stopped`]).
    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    /// G3 at `root`, run now.
    fn listing(&self, root: &str) -> Result<Vec<Worktree>, ErrorBody> {
        let out = (self.run)(script::list_request(root)).map_err(|e| resolve::failure("worktree list", &e))?;
        if out.code != Some(0) {
            return Err(resolve::exited("worktree list", &out));
        }
        script::list_result(&out)
            .ok_or_else(|| ErrorBody::new(ErrorCode::GitFailed, "git worktree list printed no usable listing"))
    }

    /// `project.add` without `--folder` (M2.G2, P7): G2 finds the work tree, the G3 listing names the main
    /// checkout (so a path inside a linked worktree resolves to it) and G8 the default branch. The project is
    /// added idempotently on its main checkout, durably, with the listing applied; statuses follow from a
    /// refresh. No model lock is held while git runs.
    pub(crate) fn add(
        &self,
        shared: &Shared,
        path: &str,
        name: Option<&str>,
    ) -> Result<Changed<ProjectView>, ErrorBody> {
        let dir = match shared.projects.lock().as_ref() {
            Some(model) => model.workspace().resolve_path(path)?,
            None => {
                return Err(ErrorBody::new(
                    ErrorCode::Internal,
                    "this server has no workspace model",
                ));
            }
        };
        if !Path::new(dir.as_str()).is_dir() {
            return Err(ErrorBody::new(
                ErrorCode::PathNotFound,
                format!("{dir} is not an existing directory"),
            ));
        }
        let top = resolve::work_tree(dir.as_str(), (self.run)(resolve::resolve_request(dir.as_str())))?;
        let listing = self.listing(&top)?;
        let main = list::main_checkout(&listing)
            .ok_or_else(|| resolve::bare(dir.as_str()))?
            .to_owned();
        let default_branch = (self.run)(resolve::default_branch_request(&main))
            .ok()
            .filter(|out| out.code == Some(0))
            .and_then(|out| resolve::default_branch(out.stdout.as_bytes()));
        let repo = GitRoot {
            root: main,
            default_branch,
        };
        let mut guard = shared.projects.lock();
        let Some(model) = guard.as_mut() else {
            return Err(ErrorBody::new(
                ErrorCode::Internal,
                "this server has no workspace model",
            ));
        };
        let mut added = model.add_git_project(&repo, name)?;
        let project = added.value.project.clone();
        let closed = match model.sync_worktrees(project.id.as_str(), &list::listed(&listing)) {
            Ok(synced) => {
                added.events.extend(synced.events);
                synced.value
            }
            Err(err) => {
                tracing::warn!(project = %project.id, error = %err.message, "cannot apply the listing of a new project");
                Vec::new()
            }
        };
        if let Some(listed) = model.list_projects().into_iter().find(|v| v.project.id == project.id) {
            added.value = listed;
        }
        shared.projects.publish(&std::mem::take(&mut added.events));
        drop(guard);
        shared.terminals.discard(&closed, ExitWait::real(Duration::ZERO));
        lock(&self.listed).insert(project.root.as_str().to_owned());
        self.refresh(project.root.as_str(), Scope::Project, None);
        Ok(added)
    }

    /// Requests a refresh of the project at `root`; its outcome is applied on the refresh thread, then `done`
    /// (if any) is told.
    fn refresh(&self, root: &str, scope: Scope, done: Option<mpsc::Sender<()>>) {
        let Some(weak) = self.shared.get().cloned() else {
            return;
        };
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let owned = root.to_owned();
        let asked = self.adoptions(root);
        self.refresher.request(
            root,
            scope,
            Box::new(move |result: &Result<Outcome, exec::ExecError>| {
                match (result, weak.upgrade()) {
                    (Ok(outcome), Some(shared)) => shared.git.apply(&shared, &owned, outcome, asked),
                    (Err(err), _) => tracing::warn!(root = %owned, %err, "git refresh failed"),
                    (Ok(_), None) => {}
                }
                if let Some(done) = done {
                    // The requester may have given up waiting.
                    let _ = done.send(());
                }
            }),
        );
    }

    /// Refreshes every root in `roots` (whole projects) and returns once each outcome is applied.
    fn refresh_all(&self, roots: &[String]) {
        let (tx, rx) = mpsc::channel();
        for root in roots {
            self.refresh(root, Scope::Project, Some(tx.clone()));
        }
        drop(tx);
        for _ in roots {
            if rx.recv().is_err() {
                return;
            }
        }
    }

    /// How many listings a create or remove applied to the project at `root`.
    fn adoptions(&self, root: &str) -> u64 {
        lock(&self.adopted).get(root).copied().unwrap_or_default()
    }

    /// Applies a refresh outcome to the git project at `root` (M2.G3): a successful listing replaces its
    /// worktrees (terminals of vanished ones are closed), a failed one changes nothing; parsed statuses are set.
    /// An outcome requested before a create or remove applied its own listing (`asked` is older) is stale and
    /// dropped. Checked under the model lock, which that listing is applied under too.
    fn apply(&self, shared: &Shared, root: &str, outcome: &Outcome, asked: u64) {
        let facts = list::facts(outcome, shared.clock.wall_ms());
        let mut guard = shared.projects.lock();
        let Some(model) = guard.as_mut() else { return };
        if self.adoptions(root) != asked {
            return;
        }
        let ws = model.workspace();
        let Some(id) = ws
            .projects
            .iter()
            .find(|p| p.kind == ProjectKind::Git && p.root.as_str() == root)
            .map(|p| p.id.as_str().to_owned())
        else {
            // Removed while the refresh ran.
            return;
        };
        let env = ws.env.clone();
        let style = PathStyle::of(&env, cfg!(windows));
        let mut events = Vec::new();
        let mut closed = Vec::new();
        let listed = match &facts.listed {
            Some(listed) => match model.sync_worktrees(&id, listed) {
                Ok(synced) => {
                    closed = synced.value;
                    events.extend(synced.events);
                    true
                }
                Err(err) => {
                    tracing::warn!(%root, error = %err.message, "cannot apply a worktree listing");
                    false
                }
            },
            None => {
                tracing::warn!(%root, "git worktree list failed; the worktrees stay as they were");
                false
            }
        };
        for (path, status) in facts.statuses {
            let Ok(path) = normalize(style, &path) else { continue };
            let wt = worktree_id(&env, &EnvPath(path));
            // A worktree the model does not know (listing failed or raced) keeps nothing.
            if let Ok(done) = model.set_worktree_status(wt.as_str(), status) {
                events.extend(done.events);
            }
        }
        // Published under the model lock: a stale record never follows a newer one (`Model::publish`).
        shared.projects.publish(&events);
        drop(guard);
        shared.terminals.discard(&closed, ExitWait::real(Duration::ZERO));
        if listed {
            lock(&self.listed).insert(root.to_owned());
        }
        if let Some(listed) = &facts.listed {
            // A `git worktree add` was midway: list again (debounced, or on the next focus). Once per sighting,
            // so an add that died holding its lock never keeps git busy.
            let midway = list::initializing(listed);
            let fresh = if midway {
                lock(&self.relisting).insert(root.to_owned())
            } else {
                lock(&self.relisting).remove(root);
                false
            };
            if fresh {
                let mut triggers = lock(&self.triggers);
                triggers.event(shared.clock.mono_ms(), root, Scope::Project);
                shared.hub.arm_git(triggers.deadline());
            }
        }
    }

    /// The git roots a `worktree.list` of `project` (every project when `None`) covers.
    fn roots(shared: &Shared, project: Option<&str>) -> Vec<String> {
        let guard = shared.projects.lock();
        let Some(model) = guard.as_ref() else {
            return Vec::new();
        };
        let ws = model.workspace();
        match project {
            Some(reference) => ws
                .resolve(reference)
                .ok()
                .and_then(|at| git_root(ws, |p| p.id == ws.projects[at].id))
                .into_iter()
                .collect(),
            None => ws
                .projects
                .iter()
                .filter(|p| p.kind == ProjectKind::Git)
                .map(|p| p.root.as_str().to_owned())
                .collect(),
        }
    }

    /// Before `worktree.list`: with `refresh`, every covered git project is refreshed (an explicit request,
    /// focused or not); otherwise only those this run has not listed yet (G3 on load).
    pub(crate) fn before_list(&self, shared: &Shared, project: Option<&str>, refresh: bool) {
        let mut roots = Self::roots(shared, project);
        if !refresh {
            let listed = lock(&self.listed);
            roots.retain(|root| !listed.contains(root));
        }
        self.refresh_all(&roots);
    }

    /// `project.remove` of the project at `root`: nothing more is refreshed for it.
    pub(crate) fn forget(&self, shared: &Shared, root: &str) {
        lock(&self.listed).remove(root);
        let mut triggers = lock(&self.triggers);
        triggers.forget(root);
        shared.hub.arm_git(triggers.deadline());
    }

    /// Starts `due` and re-arms the timer for the next deadline.
    fn run_due(&self, shared: &Shared, triggers: MutexGuard<'_, Triggers>, due: Due) {
        shared.hub.arm_git(triggers.deadline());
        drop(triggers);
        for (root, scope) in due {
            self.refresh(&root, scope, None);
        }
    }

    /// An event of terminal `id`: the git project and scope it concerns, from the terminal's worktree and, for
    /// OSC 7, its new `cwd`.
    fn event(&self, id: &TermId, cwd: Option<&str>) {
        let Some(shared) = self.shared() else { return };
        let target = {
            let guard = shared.projects.lock();
            let Some(model) = guard.as_ref() else { return };
            let ws = model.workspace();
            let Some(rec) = ws.terminals.iter().find(|t| t.id == *id) else {
                return;
            };
            let home = git_root(ws, |p| p.worktrees.iter().any(|w| w.path == rec.worktree));
            match cwd.map(|raw| ws.normalize_path(raw)) {
                None => home.map(|root| (root, Scope::worktree(rec.worktree.as_str()))),
                Some(Ok(cwd)) => ws
                    .projects
                    .iter()
                    .filter(|p| p.kind == ProjectKind::Git)
                    .flat_map(|p| p.worktrees.iter().map(move |w| (p, w)))
                    .filter(|(_, w)| contains(w.path.as_str(), cwd.as_str()))
                    .max_by_key(|(_, w)| w.path.as_str().len())
                    .map(|(p, w)| (p.root.as_str().to_owned(), Scope::worktree(w.path.as_str())))
                    .or_else(|| home.map(|root| (root, Scope::Project))),
                Some(Err(_)) => None,
            }
        };
        let Some((root, scope)) = target else { return };
        let mut triggers = lock(&self.triggers);
        triggers.event(shared.clock.mono_ms(), &root, scope);
        shared.hub.arm_git(triggers.deadline());
    }

    /// OSC 133 D: a command finished in terminal `id`; its worktree is refreshed.
    pub(crate) fn command_finished(&self, id: &TermId) {
        self.event(id, None);
    }

    /// OSC 7: terminal `id` moved to `cwd`; the worktree there is refreshed, or its project re-listed when `cwd`
    /// is outside every known worktree.
    pub(crate) fn cwd(&self, id: &TermId, cwd: &str) {
        self.event(id, Some(cwd));
    }

    /// The attached app's `app.view` changed or an app connection left. On gaining focus, git projects this run
    /// has not listed yet are listed too (G3 on load).
    pub(crate) fn view_changed(&self, shared: &Shared) {
        let view = shared.hub.app_view();
        let (focus, unlisted) = {
            let guard = shared.projects.lock();
            let Some(model) = guard.as_ref() else { return };
            let ws = model.workspace();
            let selected = view
                .as_ref()
                .and_then(|v| v.selected_project.as_ref())
                .and_then(|id| git_root(ws, |p| p.id == *id));
            let focus = Focus {
                focused: view.as_ref().is_some_and(|v| v.visible && v.focused),
                selected,
            };
            let listed = lock(&self.listed);
            let unlisted: Vec<String> = ws
                .projects
                .iter()
                .filter(|p| p.kind == ProjectKind::Git && !listed.contains(p.root.as_str()))
                .map(|p| p.root.as_str().to_owned())
                .collect();
            (focus, unlisted)
        };
        let mut triggers = lock(&self.triggers);
        let loading = focus.focused && !triggers.focus().focused;
        let mut due = triggers.view(shared.clock.mono_ms(), focus);
        if loading {
            for root in unlisted {
                if due.iter().all(|(r, _)| *r != root) {
                    due.push((root, Scope::Project));
                }
            }
        }
        self.run_due(shared, triggers, due);
    }

    /// The timer reached the triggers' deadline.
    pub(crate) fn tick(&self, shared: &Shared) {
        let mut triggers = lock(&self.triggers);
        let due = triggers.due(shared.clock.mono_ms());
        self.run_due(shared, triggers, due);
    }
}
