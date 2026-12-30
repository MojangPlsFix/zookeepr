//! The connection side of `project.clone*` (user, 2026-12-28): the clones that run, each once per target, what the windows
//! are told of them, and their end with the core. What git gets and what is deleted is decided in [`crate::clone`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use zookeepr_proto::clone::{
    CloneCancel, CloneCancelled, ClonePlan, ClonePlanned, CloneStart, CloneState, CloneStep, FOLDER,
};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::OpId;
use zookeepr_proto::model::EnvPath;
use zookeepr_proto::repo_address::{Address, Parsed, Scheme, parse};

use super::conn::shown;
use super::server::Shared;
use crate::agent::update::tail::Tail;
use crate::clone::failure::{self, Why};
use crate::clone::git;
use crate::clone::journal::{self, Entry};
use crate::clone::progress::{Progress, tells};
use crate::clone::sys::{self, Journal};
use crate::clone::target::{self, Place};
use crate::core::dispatch::shutting_down;
use crate::exec::tree::{End, Output};
use crate::exec::{self, ExecError};
use crate::git::resolve;
use crate::model::{PathStyle, dedupe_key};
use crate::store::Env;

/// How long the core's end waits for its clones to be gone; what is left then is the next core's.
const STOP_GRACE: Duration = Duration::from_secs(3);

/// How a clone ended: the checkout, or why there is none.
type Done = Arc<OnceLock<Result<String, ErrorBody>>>;

/// A clone that runs.
struct Running {
    /// Its target, as two spellings of one path are the same.
    key: String,
    address: Address,
    /// The requests that wait for it.
    ops: Vec<OpId>,
    state: CloneState,
    /// A window asked for it: the windows are told how far it is.
    told: bool,
    cancelled: Arc<AtomicBool>,
    /// It is being put in its place: too late to cancel.
    placing: bool,
    done: Done,
}

#[derive(Default)]
struct State {
    running: Vec<Running>,
    /// Those that failed while no window was there.
    failed: Vec<CloneState>,
}

#[derive(Default)]
pub(crate) struct Clones {
    state: Mutex<State>,
    ended: Condvar,
    /// The core ends.
    stop: AtomicBool,
    pub(crate) journal: Journal,
}

/// A clone this thread carries out.
struct Ticket {
    op: OpId,
    address: Address,
    target: String,
    cancelled: Arc<AtomicBool>,
}

enum Begun {
    Run(Ticket),
    /// The same clone runs already: its end is this one's.
    Join(Done),
}

fn internal(err: impl std::fmt::Display) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, err.to_string())
}

/// A clone of another repository runs into `target`.
fn taken(target: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Conflict,
        format!("Another repository is being cloned to {target}."),
    )
    .with_detail(FOLDER)
}

/// What is cloned to `path` would be the configuration of a repository.
fn in_git_dir(path: &str) -> ErrorBody {
    ErrorBody::bad_request(format!(
        "{path} is in the Git directory of a repository. Choose another folder."
    ))
    .with_detail(FOLDER)
}

/// The address of `text`; what is none is refused without repeating it.
fn read(text: &str) -> Result<Address, ErrorBody> {
    match parse(text) {
        Parsed::Address(address) => Ok(address),
        Parsed::Refused(why) => Err(ErrorBody::bad_request(why.message())),
        Parsed::Path => Err(ErrorBody::bad_request("This is no address of a Git repository.")
            .with_hint("https://host/owner/repo, git@host:owner/repo or github.com/owner/repo")),
    }
}

/// The sentence for a file operation that failed at `path`.
fn cannot(address: &Address, path: &str, err: &std::io::Error) -> ErrorBody {
    tracing::warn!(%err, "a clone cannot use its folder");
    if err.kind() == std::io::ErrorKind::StorageFull {
        return failure::error(Why::DiskFull, address);
    }
    if err.kind() == std::io::ErrorKind::InvalidInput {
        return in_git_dir(path);
    }
    ErrorBody::new(
        ErrorCode::GitFailed,
        format!(
            "{} cannot be cloned to {path}: that folder cannot be written.",
            address.name
        ),
    )
    .with_detail(FOLDER)
}

impl Clones {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The repository that is being cloned to the target `key`.
    fn runs(&self, key: &str) -> Option<Address> {
        let state = self.lock();
        state
            .running
            .iter()
            .find(|run| run.key == key)
            .map(|run| run.address.clone())
    }

    /// Tells the windows what `state` holds now, in the order it changes.
    fn tell(shared: &Shared, state: &State) {
        let running = state.running.iter().filter(|run| run.told).map(|run| &run.state);
        shared.hub.set_clones(running.chain(&state.failed).cloned().collect());
        shared.hub.publish_core(&shared.info);
    }

    /// Registers the clone of `address` into `target` for request `op`, or finds the one that runs.
    fn begin(
        &self,
        shared: &Shared,
        address: &Address,
        target: &str,
        op: &OpId,
        app: bool,
    ) -> Result<Begun, ErrorBody> {
        let key = dedupe_key(style(shared)?, target);
        let mut state = self.lock();
        if self.stop.load(Ordering::Acquire) {
            return Err(shutting_down());
        }
        if let Some(run) = state.running.iter_mut().find(|run| run.key == key) {
            if !run.address.same_repository(address) {
                return Err(taken(target));
            }
            run.ops.push(op.clone());
            run.told |= app;
            let done = Arc::clone(&run.done);
            Self::tell(shared, &state);
            return Ok(Begun::Join(done));
        }
        let folder = Path::new(target)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let cancelled = Arc::new(AtomicBool::new(false));
        state.running.push(Running {
            key,
            address: address.clone(),
            ops: vec![op.clone()],
            state: CloneState {
                op: op.clone(),
                name: folder.unwrap_or_else(|| address.name.clone()),
                address: address.url.clone(),
                path: EnvPath(target.to_owned()),
                step: CloneStep::Connecting,
                percent: None,
                error: None,
            },
            told: app,
            cancelled: Arc::clone(&cancelled),
            placing: false,
            done: Done::default(),
        });
        Self::tell(shared, &state);
        Ok(Begun::Run(Ticket {
            op: op.clone(),
            address: address.clone(),
            target: target.to_owned(),
            cancelled,
        }))
    }

    /// The clone of `ticket` ended with `outcome`.
    fn end(&self, shared: &Shared, ticket: &Ticket, outcome: &Result<String, ErrorBody>) {
        let mut state = self.lock();
        let Some(at) = state.running.iter().position(|run| run.state.op == ticket.op) else {
            return;
        };
        let run = state.running.remove(at);
        // Its first and only end.
        let _ = run.done.set(outcome.clone());
        if let Err(error) = outcome
            && run.told
            && !run.cancelled.load(Ordering::Acquire)
            && !shared.hub.live().app_attached
        {
            state.failed.push(CloneState {
                error: Some(error.clone()),
                ..run.state
            });
        }
        Self::tell(shared, &state);
        drop(state);
        self.ended.notify_all();
    }

    fn wait(&self, done: &Done) -> Result<String, ErrorBody> {
        let state = self.lock();
        drop(
            self.ended
                .wait_while(state, |_| done.get().is_none())
                .unwrap_or_else(PoisonError::into_inner),
        );
        done.get().cloned().unwrap_or_else(|| Err(shutting_down()))
    }

    /// Git of `op` is at `step`.
    fn moved(&self, shared: &Shared, op: &OpId, step: CloneStep, percent: Option<u8>) {
        let mut state = self.lock();
        if let Some(run) = state.running.iter_mut().find(|run| run.state.op == *op) {
            (run.state.step, run.state.percent) = (step, percent);
            if run.told {
                Self::tell(shared, &state);
            }
        }
    }

    /// From now on the clone of `ticket` cannot be cancelled; false when it was.
    fn placing(&self, ticket: &Ticket) -> bool {
        let mut state = self.lock();
        if ticket.cancelled.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire) {
            return false;
        }
        if let Some(run) = state.running.iter_mut().find(|run| run.state.op == ticket.op) {
            run.placing = true;
        }
        true
    }

    /// `project.clone_cancel`.
    pub(crate) fn cancel(&self, params: &CloneCancel) -> CloneCancelled {
        let state = self.lock();
        let run = state.running.iter().find(|run| run.ops.contains(&params.op));
        let cancelled = run.is_some_and(|run| {
            if !run.placing {
                run.cancelled.store(true, Ordering::Release);
            }
            !run.placing
        });
        CloneCancelled { cancelled }
    }

    /// A window has read the snapshot, with the failures of when there was none.
    pub(crate) fn told(&self, shared: &Shared) {
        let mut state = self.lock();
        if !state.failed.is_empty() {
            state.failed.clear();
            Self::tell(shared, &state);
        }
    }

    /// The core ends: every clone stops, and none begins.
    pub(crate) fn stop(&self) {
        let _state = self.lock();
        self.stop.store(true, Ordering::Release);
    }

    /// Returns once nothing is left of the stopped clones, or after [`STOP_GRACE`].
    pub(crate) fn close(&self) {
        self.stop();
        let state = self.lock();
        let waited = self
            .ended
            .wait_timeout_while(state, STOP_GRACE, |state| !state.running.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        if waited.1.timed_out() {
            tracing::warn!("a clone still ends at the core's end; the next core deletes what is left of it");
        }
    }

    /// Takes `clones.json` in the state directory `state`, and deletes what the core before this one left, on a thread of
    /// its own: ending a git can take a while.
    pub(crate) fn open(shared: &Arc<Shared>, env: &Env, state: &Path) {
        let journal = &shared.projects.clones.journal;
        journal.open(env, &state.join(journal::FILE));
        let left = journal.left();
        if left.is_empty() {
            return;
        }
        let shared = Arc::clone(shared);
        let spawned = thread::Builder::new().name("zk-clones-left".to_owned()).spawn(move || {
            let boot = super::platform::sys_boot_facts().id;
            for entry in &left {
                if sys::recover(entry, boot.as_deref()) {
                    tracing::info!("deleted what a clone of the core before this one left");
                    shared.projects.clones.journal.forget(entry);
                } else {
                    tracing::warn!(folder = %entry.work, "cannot delete what a clone left");
                }
            }
        });
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot delete what an earlier clone left");
        }
    }
}

fn style(shared: &Shared) -> Result<PathStyle, ErrorBody> {
    let guard = shared.projects.lock();
    Ok(guard.as_ref().ok_or_else(|| shared.no_model())?.workspace().style())
}

/// What is at `path` for a clone of `address`, and what will be.
fn look(shared: &Shared, style: PathStyle, address: &Address, path: &str) -> Place {
    let key = dedupe_key(style, path);
    let running = shared.projects.clones.runs(&key);
    let running = running.map(|other| other.same_repository(address));
    match running {
        Some(true) => Place::Free,
        Some(false) => Place::Taken,
        None => sys::look(Path::new(path), address, || {
            let listed = (shared.git.runner())(git::remotes_request(path)).ok()?;
            Some(listed.stdout)
        }),
    }
}

/// The folder a person typed, whole.
fn folder(shared: &Shared, typed: &str) -> Result<String, ErrorBody> {
    if let Some(refused) = resolve::refuse_wsl_unc(typed) {
        return Err(refused);
    }
    let guard = shared.projects.lock();
    let folder = guard.as_ref().ok_or_else(|| shared.no_model())?.resolve_path(typed)?;
    Ok(folder.0)
}

/// `address` at `first`, or at the next free name after it.
fn placed(shared: &Shared, address: &Address, first: &str) -> Result<ClonePlanned, ErrorBody> {
    let style = style(shared)?;
    let (path, exists) = target::free(first, |path| look(shared, style, address, path)).ok_or_else(|| {
        ErrorBody::new(ErrorCode::PathExists, format!("There is no free name like {first}.")).with_detail(FOLDER)
    })?;
    if !exists && sys::in_git_dir(Path::new(first)) {
        return Err(in_git_dir(first));
    }
    Ok(ClonePlanned {
        address: address.url.clone(),
        name: address.name.clone(),
        path: EnvPath(path),
        exists,
    })
}

/// The folder of `address` in the folder `parent`.
fn inside(shared: &Shared, address: &Address, parent: &str) -> Result<String, ErrorBody> {
    let style = style(shared)?;
    Ok(target::join(style, parent, &target::folder_name(style, &address.name)))
}

/// `project.clone_plan`: into the folder the user chose, unless that is the very checkout already or is not there yet.
pub(crate) fn plan(shared: &Shared, params: &ClonePlan) -> Result<ClonePlanned, ErrorBody> {
    let address = read(&params.address)?;
    let chosen = folder(shared, &params.path)?;
    let around = Path::new(&chosen).is_dir() && look(shared, style(shared)?, &address, &chosen) != Place::Same;
    let first = if around {
        inside(shared, &address, &chosen)?
    } else {
        chosen
    };
    placed(shared, &address, &first)
}

/// Where a clone goes that was asked for: exactly there, or it is refused.
fn asked(shared: &Shared, address: &Address, params: &CloneStart) -> Result<ClonePlanned, ErrorBody> {
    let mut first = folder(shared, &params.path)?;
    if params.into {
        first = inside(shared, address, &first)?;
    }
    let plan = placed(shared, address, &first)?;
    if plan.path.as_str() == first {
        return Ok(plan);
    }
    if shared
        .projects
        .clones
        .runs(&dedupe_key(style(shared)?, &first))
        .is_some()
    {
        return Err(taken(&first));
    }
    Err(ErrorBody::new(
        ErrorCode::PathExists,
        format!("{first} is there already and is not empty."),
    )
    .with_hint(format!("{} is free", plan.path.as_str()))
    .with_detail(FOLDER))
}

/// `project.clone` as operation `op`, asked for by a window (`app`) or a command.
pub(crate) fn clone(shared: &Arc<Shared>, op: &OpId, params: &CloneStart, app: bool) -> Result<Value, ErrorBody> {
    let address = read(&params.address)?;
    let plan = asked(shared, &address, params)?;
    let clones = &shared.projects.clones;
    let path = if plan.exists {
        plan.path.0
    } else {
        match clones.begin(shared, &address, plan.path.as_str(), op, app)? {
            Begun::Join(done) => clones.wait(&done)?,
            Begun::Run(ticket) => {
                let outcome = carry_out(shared, &ticket);
                clones.end(shared, &ticket, &outcome);
                outcome?
            }
        }
    };
    let added = shared.git.add(shared, &path, None)?;
    let mut value = shown(added, params.focus, shared)?;
    value["cloned"] = Value::Bool(!plan.exists);
    Ok(value)
}

/// Clones into a folder of its own and puts that in its place; whatever happens, nothing else is left.
fn carry_out(shared: &Arc<Shared>, ticket: &Ticket) -> Result<String, ErrorBody> {
    let journal = &shared.projects.clones.journal;
    let bits = crate::model::random_ids()();
    let mut entry = sys::planned(Path::new(&ticket.target), bits);
    journal.note(&entry).map_err(|err| {
        tracing::warn!(%err, "cannot note a clone in clones.json");
        internal("zookeepr cannot write clones.json, where it notes what to clean up.")
    })?;
    let outcome = sys::make(&entry)
        .map_err(|err| cannot(&ticket.address, &ticket.target, &err))
        .and_then(|()| fetch(shared, ticket, &mut entry))
        .and_then(|checkout| put(shared, ticket, &mut entry, &checkout));
    if sys::clean(&entry) {
        journal.forget(&entry);
    } else {
        tracing::warn!(folder = %entry.work, "what is left of a clone is deleted at the core's next start");
    }
    outcome.map(|()| ticket.target.clone())
}

/// Moves the finished `checkout` to the target.
fn put(shared: &Shared, ticket: &Ticket, entry: &mut Entry, checkout: &Path) -> Result<(), ErrorBody> {
    if !shared.projects.clones.placing(ticket) {
        return Err(given_up(ticket));
    }
    let to = Path::new(&ticket.target);
    entry.process = None;
    entry.filling = to.is_dir();
    shared.projects.clones.journal.note(entry).map_err(internal)?;
    sys::place(entry, checkout).map_err(|err| match err.kind() {
        std::io::ErrorKind::AlreadyExists => ErrorBody::new(
            ErrorCode::PathExists,
            format!(
                "{} is not empty any more, so {} was not put there.",
                ticket.target, ticket.address.name
            ),
        )
        .with_detail(FOLDER),
        _ => cannot(&ticket.address, &ticket.target, &err),
    })
}

/// Why a clone ends that git did not end.
fn given_up(ticket: &Ticket) -> ErrorBody {
    if ticket.cancelled.load(Ordering::Acquire) {
        failure::cancelled(&ticket.address.name)
    } else {
        failure::stopped(&ticket.address.name)
    }
}

/// Runs git, over SSH too when the server wants a sign-in that git does not have; the checkout in the working folder.
fn fetch(shared: &Arc<Shared>, ticket: &Ticket, entry: &mut Entry) -> Result<PathBuf, ErrorBody> {
    match attempt(shared, ticket, &ticket.address, entry)? {
        Ok(checkout) => return Ok(checkout),
        Err(Why::SignIn) => {}
        Err(why) => return Err(failure::error(why, &ticket.address)),
    }
    let Some(ssh) = ticket.address.over_ssh() else {
        return Err(failure::error(Why::SignIn, &ticket.address));
    };
    sys::again(entry).map_err(|err| cannot(&ticket.address, &ticket.target, &err))?;
    shared
        .projects
        .clones
        .moved(shared, &ticket.op, CloneStep::Connecting, None);
    attempt(shared, ticket, &ssh, entry)?.map_err(|why| {
        // The first way got as far as the server: where SSH does not, a sign-in is what is missing.
        let why = if matches!(why, Why::NoConnection | Why::Other) {
            Why::SignIn
        } else {
            why
        };
        failure::error(why, &ssh)
    })
}

/// One `git clone` of `address`: the checkout, why git gave none, or an error that ends the clone.
fn attempt(
    shared: &Arc<Shared>,
    ticket: &Ticket,
    address: &Address,
    entry: &mut Entry,
) -> Result<Result<PathBuf, Why>, ErrorBody> {
    let mut env = shared.terminals.tool_env();
    for (name, value) in shared.git.search().login_vars() {
        env.retain(|(key, _)| key.to_str() != Some(name));
        env.push((name.into(), value.into()));
    }
    let work = Path::new(&entry.work).to_owned();
    let own_ssh = has_own_ssh(shared, &env, address, &work)?;
    let checkout = work.join(journal::CHECKOUT);
    let request = git::clone_request(address, &checkout.to_string_lossy(), own_ssh);

    let clones = &shared.projects.clones;
    let now = || shared.clock.mono_ms();
    let progress = Arc::new(Mutex::new(Progress::default()));
    let tail = Arc::new(Mutex::new(Tail::default()));
    let heard = Arc::new(AtomicU64::new(now()));
    let output: Output = {
        let (shared, op) = (Arc::clone(shared), ticket.op.clone());
        let (progress, tail, heard) = (Arc::clone(&progress), Arc::clone(&tail), Arc::clone(&heard));
        let told = AtomicU64::new(0);
        Arc::new(move |pipe, chunk| {
            let now = shared.clock.mono_ms();
            heard.store(now, Ordering::Release);
            tail.lock().unwrap_or_else(PoisonError::into_inner).push(pipe, chunk);
            let mut progress = progress.lock().unwrap_or_else(PoisonError::into_inner);
            let before = progress.step;
            if progress.push(chunk) && tells(told.load(Ordering::Relaxed), now, progress.step != before) {
                told.store(now, Ordering::Relaxed);
                shared
                    .projects
                    .clones
                    .moved(&shared, &op, progress.step, progress.percent);
            }
        })
    };
    let quiet = AtomicBool::new(false);
    let stop = || {
        let limit = progress.lock().unwrap_or_else(PoisonError::into_inner).quiet_limit();
        let silent = now().saturating_sub(heard.load(Ordering::Acquire));
        if u128::from(silent) >= limit.as_millis() {
            quiet.store(true, Ordering::Release);
        }
        quiet.load(Ordering::Acquire) || ticket.cancelled.load(Ordering::Acquire) || clones.stop.load(Ordering::Acquire)
    };
    let noted = Mutex::new(&mut *entry);
    let note = |pid| {
        let mut entry = noted.lock().unwrap_or_else(PoisonError::into_inner);
        entry.process = Some(sys::process(pid)?);
        clones.journal.note(&entry)
    };
    let home = PathBuf::from(&shared.info.env.home);
    let ended = OnceLock::new();
    let ran = shared.git.search().run(request, |request| {
        let ran = sys::run(&request, &env, &home, &stop, &note, &output)?;
        let output = ran.output();
        let _ = ended.set(ran.end);
        Ok(output)
    });
    entry.process = None;
    let said = {
        let mut tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
        tail.lines(&shared.info.env.home, &[]).join("\n")
    };
    match (ran, ended.get()) {
        (_, Some(End::Stopped | End::TimedOut)) if quiet.load(Ordering::Acquire) => {
            let progress = progress.lock().unwrap_or_else(PoisonError::into_inner);
            let minutes = progress.quiet_limit().as_secs() / 60;
            tracing::warn!(%said, "a clone was silent for too long");
            Err(failure::quiet(address, minutes))
        }
        (_, Some(End::Stopped | End::TimedOut)) => Err(given_up(ticket)),
        (Ok(out), _) if out.code == Some(0) => Ok(Ok(checkout)),
        (Ok(out), _) => {
            let why = progress.lock().unwrap_or_else(PoisonError::into_inner).why;
            let ssh = address.scheme == Scheme::Ssh;
            tracing::warn!(code = ?out.code, ?why, ssh, detail = %said, "git did not clone");
            Ok(Err(why))
        }
        (Err(err @ (ExecError::NoProgram | ExecError::Spawn(_))), _) => {
            tracing::warn!(%err, "git did not start");
            Err(failure::no_git())
        }
        (Err(err), _) => {
            tracing::warn!(%err, "git broke off");
            Ok(Err(Why::Other))
        }
    }
}

/// Whether the user says which `ssh` git runs, in `env` or in the configuration that counts for a clone in `work`.
fn has_own_ssh(
    shared: &Shared,
    env: &[(std::ffi::OsString, std::ffi::OsString)],
    address: &Address,
    work: &Path,
) -> Result<bool, ErrorBody> {
    let dir = work.join(journal::PROBE);
    let dir = dir.to_string_lossy();
    let run = |req| shared.git.search().run(req, exec::run_first);
    match run(git::probe_request(&dir)) {
        Err(err @ (ExecError::NoProgram | ExecError::Spawn(_))) => {
            tracing::warn!(%err, "git did not start to say how it is configured");
            return Err(failure::no_git());
        }
        Err(err) => tracing::warn!(%err, "cannot read git's configuration for a clone"),
        Ok(_) => {}
    }
    let set = |name: &str| env.iter().any(|(key, value)| key == name && !value.is_empty());
    if git::SSH_VARS.iter().any(|name| set(name)) {
        return Ok(true);
    }
    let own = run(git::ssh_command_request(&dir, address));
    Ok(own.is_ok_and(|out| out.code == Some(0) && !out.stdout.trim().is_empty()))
}
