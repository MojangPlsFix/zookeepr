//! The daemon's git service (M2.G2, G3, G5, P7): project resolution for `project.add`, the worktree listing that
//! `worktree.list` and every refresh apply to the workspace model, and the refresh triggers (OSC 133 D, OSC 7,
//! the apps' `app.view`s, the 60 s fallback) on the daemon clock and timer thread. IO shell: the
//! decisions live in `git::{resolve, list, refresh}`; folder projects never reach it (D37). Worktree create, remove
//! and branch inspection (M2.P1, P6, P9) are in `worktree`, a machine without git and folders that become git projects in
//! `folders`, the line counts of a status in `lines`.

mod folders;
mod lines;
pub(super) mod worktree;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak, mpsc};
use std::thread;
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::{EnvPath, ProjectKind, ProjectView, TermId, worktree_id};

use super::Shared;
use crate::exec::{self, ExecError, ExecOutput, ExecRequest};
use crate::git::porcelain::Worktree;
use crate::git::refresh::{Due, Focus, Outcome, Scope, Triggers};
use crate::git::search::Search;
use crate::git::{First, Mode, Refresher, Runner, find, list, resolve, script};
use crate::model::{GitRoot, Listed, Outcome as Changed, PathStyle, Workspace, contains, normalize};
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
    search: Arc<Search>,
    run: Runner,
    /// The same git for what somebody waits for ([`exec::run_first`]).
    waited: Runner,
    refresher: Refresher,
    triggers: Mutex<Triggers>,
    /// Roots of the git projects this daemon run has listed successfully.
    listed: Mutex<HashSet<String>>,
    /// Roots that were listed for a selector, whether or not it worked ([`Git::read_branches`]).
    asked: Mutex<HashSet<String>>,
    /// One mutation per project at a time (create, remove).
    mutations: worktree::Mutations,
    /// Per project root, how many listings a create or remove applied: a refresh requested before the latest one
    /// may have listed before it, so its outcome is dropped (the mutation requests a fresh refresh).
    adopted: Mutex<HashMap<String, u64>>,
    /// Roots whose last listing caught a `git worktree add` midway and that were asked to list again.
    relisting: Mutex<HashSet<String>>,
    /// The line counts in flight and the projects too slow to count.
    counting: Arc<Mutex<lines::Counting>>,
}

impl Git {
    /// `timed`: how long git takes says whether a project is slow. Under a test's clock none is: the PC may be busy.
    pub(super) fn new(search: Search, timed: bool) -> Git {
        let search = Arc::new(search);
        // Every git the daemon runs goes through here (AC-GIT-15: none while the app is unfocused).
        let runner = |exec: fn(ExecRequest) -> Result<ExecOutput, ExecError>| -> Runner {
            let found = Arc::clone(&search);
            Arc::new(move |req: ExecRequest| {
                tracing::debug!(argv = ?req.argv, "git run");
                let mut out = found.run(req, exec)?;
                if !timed {
                    out.elapsed = Duration::ZERO;
                }
                Ok(out)
            })
        };
        let (run, waited) = (runner(exec::run), runner(exec::run_first));
        Git {
            shared: OnceLock::new(),
            refresher: Refresher::new(Mode::native(), Arc::clone(&run)),
            search,
            run,
            waited,
            triggers: Mutex::new(Triggers::default()),
            listed: Mutex::new(HashSet::new()),
            asked: Mutex::default(),
            mutations: Mutex::default(),
            adopted: Mutex::default(),
            relisting: Mutex::default(),
            counting: Arc::default(),
        }
    }

    /// Ties the service to its server once the server is shared; refreshes and triggers start only then.
    pub(super) fn bind(&self, shared: &Arc<Shared>) {
        // A second bind is the same server.
        let _ = self.shared.set(Arc::downgrade(shared));
        let (one, other) = (Arc::downgrade(shared), Arc::downgrade(shared));
        self.refresher.set_first(First {
            worktree: Box::new(move |root| Self::looked_at(&*one.upgrade()?, root)),
            done: Box::new(move |root, outcome| {
                if let Some(shared) = other.upgrade() {
                    shared.git.apply(&shared, root, outcome, shared.git.adoptions(root));
                }
            }),
            run: Arc::clone(&self.waited),
        });
    }

    fn shared(&self) -> Option<Arc<Shared>> {
        self.shared.get()?.upgrade()
    }

    /// The worktree of the project at `root` that a window shows, when it has others too.
    fn looked_at(shared: &Shared, root: &str) -> Option<String> {
        let shown = shared.hub.visible_worktrees();
        let guard = shared.projects.lock();
        let ws = guard.as_ref()?.workspace();
        shown.iter().find_map(|id| {
            let (project, worktree) = ws.resolve_worktree(id.as_str()).ok()?;
            let project = &ws.projects[project];
            let path = project.worktrees[worktree].path.as_str();
            (project.root.as_str() == root && project.worktrees.len() > 1).then(|| path.to_owned())
        })
    }

    /// Which git runs, for a clone, which runs too long for a [`Runner`].
    pub(crate) fn search(&self) -> &Search {
        &self.search
    }

    /// The git the core found, for what reads a worktree outside the refresh: somebody waits for that.
    pub(crate) fn runner(&self) -> Runner {
        Arc::clone(&self.waited)
    }

    /// Refreshes one worktree of the project at `root` and returns once its status is applied, or after a while.
    pub(crate) fn refresh_worktree(&self, root: &str, worktree: &str) {
        let (done, applied) = mpsc::channel();
        self.refresh(root, Scope::worktree(worktree), Some(done));
        // A refresh that takes longer still applies; nobody waits for it any more.
        let _ = applied.recv_timeout(script::STEP_TIMEOUT);
    }

    /// The server drains: no git refresh runs from now on ([`Refresher::stop`]).
    pub(super) fn stop(&self) {
        self.refresher.stop();
        lock(&self.counting).stop();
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

    /// The repository `dir` is in and the listing of its worktrees; `not_a_repo` when it is in none, or in that of the home
    /// folder ([`find::only_home`]).
    fn repository(&self, shared: &Shared, dir: &str) -> Result<(GitRoot, Vec<Worktree>), ErrorBody> {
        let top = resolve::work_tree(dir, (self.run)(resolve::resolve_request(dir)))?;
        if find::only_home(Path::new(&top), Path::new(dir), Path::new(&shared.info.env.home)) {
            return Err(resolve::no_repository(dir));
        }
        let mut listing = self.listing(&top)?;
        let first = list::main_checkout(&listing).ok_or_else(|| resolve::bare(dir))?;
        let root = if !find::is_git_dir(Path::new(first)) {
            first.to_owned()
        } else if find::is_checkout_of(Path::new(&top), Path::new(first)) {
            top
        } else {
            // From a linked worktree of a submodule, whose git directory knows its checkout.
            resolve::work_tree(first, (self.run)(resolve::resolve_request(first))).map_err(|_| resolve::bare(dir))?
        };
        list::name_main(&mut listing, &root);
        let default_branch = (self.run)(resolve::default_branch_request(&root))
            .ok()
            .filter(|out| out.code == Some(0))
            .and_then(|out| resolve::default_branch(out.stdout.as_bytes()));
        Ok((GitRoot { root, default_branch }, listing))
    }

    /// `project.add` without `--folder` (M2.G2, P7): G2 finds the work tree, the G3 listing names the main
    /// checkout (so a path inside a linked worktree resolves to it) and G8 the default branch. The project is
    /// added idempotently on its main checkout, durably, with the listing applied; statuses follow from a
    /// refresh. No model lock is held while git runs. Without a git that can be used it is a folder project
    /// ([`Git::add_without_git`]).
    pub(crate) fn add(
        &self,
        shared: &Shared,
        path: &str,
        name: Option<&str>,
    ) -> Result<Changed<ProjectView>, ErrorBody> {
        let dir = match shared.projects.lock().as_ref() {
            Some(model) => model.resolve_path(path)?,
            None => {
                return Err(shared.no_model());
            }
        };
        if !Path::new(dir.as_str()).is_dir() {
            return Err(ErrorBody::new(
                ErrorCode::PathNotFound,
                format!("{dir} is not an existing directory"),
            ));
        }
        let (repo, listing) = match self.repository(shared, dir.as_str()) {
            Ok(found) => found,
            Err(err) => {
                return match folders::lacking(err.code) {
                    Some(lacking) => Self::add_without_git(shared, dir.as_str(), name, lacking),
                    None => Err(err),
                };
            }
        };
        let mut guard = shared.projects.lock();
        let Some(model) = guard.as_mut() else {
            return Err(shared.no_model());
        };
        let mut added = model.add_git_project(&repo, name)?;
        // A folder project there is one of git's now.
        let settled = model.settle_folder(added.value.project.root.as_str(), &Ok(repo))?;
        added.events.extend(settled.events);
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

    /// The project at `root` is in the list again: its worktrees and their statuses are read anew.
    pub(crate) fn list_again(&self, root: &str) {
        self.refresh(root, Scope::Project, None);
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
        let mut to_count = Vec::new();
        shared.holds.before_git_apply();
        let mut guard = shared.projects.lock();
        // A number on screen stays on screen; only a focused window has it counted. Read under the model lock: a view
        // that comes later finds what is applied here ([`Git::count_missing`]), so one of the two starts the count.
        let shown = shared.hub.any_view(|view| view.visible);
        let focused = shared.hub.any_view(|view| view.visible && view.focused);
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
            // One status ahead of the others.
            None if outcome.batch.refs.is_none() && !facts.statuses.is_empty() => false,
            None => {
                tracing::warn!(%root, "git worktree list failed; the worktrees stay as they were");
                false
            }
        };
        for (path, mut status) in facts.statuses {
            let Ok(path) = normalize(style, &path) else { continue };
            let wt = worktree_id(&env, &EnvPath(path.clone()));
            if let Some(status) = &mut status
                && shown
                && lines::changed(status)
            {
                // Until it is counted again the count stays as it was.
                status.lines = model
                    .workspace()
                    .worktree_status(wt.as_str())
                    .and_then(|before| before.lines);
                if lines::dirty(status) {
                    to_count.push(lines::Dirty {
                        root: root.to_owned(),
                        id: wt.clone(),
                        path,
                    });
                }
            }
            // A worktree the model does not know (listing failed or raced) keeps nothing.
            if let Ok(done) = model.set_worktree_status(wt.as_str(), status) {
                events.extend(done.events);
            }
        }
        // Published under the model lock: a stale record never follows a newer one (`Model::publish`).
        shared.projects.publish(&events);
        self.outdate(&to_count);
        drop(guard);
        // After the status is out: counting never holds it up.
        if focused {
            self.count(shared, to_count);
        }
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

    /// Applies what git listed of the project at `root`, asked for when `asked` creates and removes had been applied.
    fn apply_listing(&self, shared: &Shared, root: &str, listed: &[Listed], asked: u64) {
        let mut guard = shared.projects.lock();
        let Some(model) = guard.as_mut().filter(|_| self.adoptions(root) == asked) else {
            return;
        };
        let id = |p: &&zookeepr_proto::model::Project| p.kind == ProjectKind::Git && p.root.as_str() == root;
        let id = model.workspace().projects.iter().find(id).map(|p| p.id.clone());
        let Some(Ok(synced)) = id.map(|id| model.sync_worktrees(id.as_str(), listed)) else {
            return;
        };
        shared.projects.publish(&synced.events);
        drop(guard);
        shared.terminals.discard(&synced.value, ExitWait::real(Duration::ZERO));
    }

    /// Git lists the projects at `roots` beside their refreshes: their worktrees and branches are known before the statuses of
    /// all of them, which can take long.
    fn list_soon(&self, roots: Vec<String>) {
        let Some(weak) = self.shared.get().cloned() else { return };
        for root in &roots {
            self.refresh(root, Scope::Project, None);
        }
        // One after the other: where the disk of one is gone, the second place for what he waits for stays free.
        let spawned = thread::Builder::new().name("git-list".into()).spawn(move || {
            for root in roots {
                let Some(shared) = weak.upgrade() else { return };
                let asked = shared.git.adoptions(&root);
                let listed = (shared.git.waited)(script::list_request(&root));
                let mut worktrees = listed.ok().and_then(|out| script::list_result(&out));
                if let Some(listing) = &mut worktrees {
                    list::name_main(listing, &root);
                    shared.git.apply_listing(&shared, &root, &list::listed(listing), asked);
                }
            }
        });
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot list the projects ahead of their refreshes");
        }
    }

    /// Before `worktree.list`: with `refresh`, every covered git project is refreshed (an explicit request,
    /// focused or not); otherwise only those this run has not listed yet (G3 on load). The `app` does not wait for that: it has
    /// the lists of its last run, and what git says comes to it as events.
    pub(crate) fn before_list(&self, shared: &Shared, project: Option<&str>, refresh: bool, app: bool) {
        if refresh {
            self.settle(shared, &folders::waiting(shared, project));
        }
        let mut roots = Self::roots(shared, project);
        if !refresh {
            let listed = lock(&self.listed);
            roots.retain(|root| !listed.contains(root));
            drop(listed);
            if app {
                self.list_soon(roots);
                return;
            }
            // The list does not wait for a slow login shell; what git says comes as events.
            if !self.search.is_ready() {
                for root in &roots {
                    self.refresh(root, Scope::Project, None);
                }
                return;
            }
        }
        self.refresh_all(&roots);
    }

    /// Before a request finds the worktree `selector`: no branch is known until git listed its project in this run. Where
    /// `<project>/<branch>` names nothing yet, the project is listed, once, also when that fails.
    pub(crate) fn read_branches(&self, shared: &Shared, selector: Option<&str>, caller: &Caller) {
        let Some(selector) = selector else { return };
        let Some((project, _)) = selector.split_once('/') else {
            return;
        };
        let found = {
            let guard = shared.projects.lock();
            let model = guard.as_ref();
            model.is_none_or(|model| model.workspace().select_worktree(selector, caller).is_ok())
        };
        if found {
            return;
        }
        let mut roots = Self::roots(shared, Some(project));
        roots.retain(|root| !lock(&self.listed).contains(root) && !lock(&self.asked).contains(root));
        self.refresh_all(&roots);
        lock(&self.asked).extend(roots);
    }

    /// `project.remove` of the project at `root`: nothing more is refreshed for it.
    pub(crate) fn forget(&self, shared: &Shared, root: &str) {
        lock(&self.listed).remove(root);
        lock(&self.asked).remove(root);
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
                    .filter(|(_, w)| contains(ws.style(), w.path.as_str(), cwd.as_str()))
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

    /// OSC 133 D: a command finished in terminal `id`, or its agent changed state (D36); its worktree is refreshed.
    pub(crate) fn command_finished(&self, id: &TermId) {
        self.settle_after_command(id);
        self.event(id, None);
    }

    /// OSC 7: terminal `id` moved to `cwd`; the worktree there is refreshed, or its project re-listed when `cwd`
    /// is outside every known worktree.
    pub(crate) fn cwd(&self, id: &TermId, cwd: &str) {
        self.event(id, Some(cwd));
    }

    /// An app's `app.view` changed or its connection left. When a window gains the focus and none had it, git projects
    /// this run has not listed yet are listed too (G3 on load).
    pub(crate) fn view_changed(&self, shared: &Shared) {
        let focused = shared.hub.focused();
        if !focused.is_empty() {
            self.settle_soon(folders::waiting(shared, None));
        }
        let (focus, unlisted) = {
            let guard = shared.projects.lock();
            let Some(model) = guard.as_ref() else { return };
            let ws = model.workspace();
            let focus: Focus = focused
                .into_iter()
                .map(|(app, project)| (app, project.and_then(|id| git_root(ws, |p| p.id == id))))
                .collect();
            let listed = lock(&self.listed);
            let unlisted: Vec<String> = ws
                .projects
                .iter()
                .filter(|p| p.kind == ProjectKind::Git && !listed.contains(p.root.as_str()))
                .map(|p| p.root.as_str().to_owned())
                .collect();
            (focus, unlisted)
        };
        self.count_missing(shared);
        let mut triggers = lock(&self.triggers);
        let loading = !focus.is_empty() && triggers.focus().is_empty();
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
