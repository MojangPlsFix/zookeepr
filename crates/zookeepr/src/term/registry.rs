//! The daemon's terminals (M1.T9 wiring): `terminal.new|list|read|kill|close`, `terminal.attach`, and the attach
//! frames of every connection routed to the terminal's [`Session`].
//!
//! Every terminal has a record in `workspace.json` ([`Records`], M1.D7): written before its program starts, ended
//! (exit, kill) and forgotten (close) durably before anyone hears of it, its last cwd, title and order debounced.
//! Records of earlier runs are listed (not running) until they are closed; resuming them is M3's. Lock order: the
//! registry lock is never held while a session or the records are called (sessions take their VT lock, and their
//! sink runs under it and calls the records), so every call clones the entry out first.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{CloseReason, Frame, Kind, Payload};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, Creator, EnvPath, StatusView, TermKind, TermState, TerminalRec};
use zookeepr_proto::msg::{
    AttachResult, Display, EventBody, RecordKind, Settings, TerminalAttach, TerminalClosed, TerminalInfo, TerminalKind,
    TerminalNew, TerminalRead, TerminalTarget, TerminalText,
};
use zookeepr_vt::{Colors, Hooks, ProgramStatus, Rgb};

use super::attach::{Key, Outlet};
use super::session::{Session, Sink, VtEvent};
use super::spawn::{self, EnvFacts, Lookup, Os, Program, ShellFacts};
use super::{ExitWait, Facts, Host, Records, Watch, owner};
use crate::core::dispatch::TerminalUpdate;
use crate::core::lifecycle::STOPPED_BY_USER;
use crate::core::settings;
use crate::env::shell_integration;
use crate::model::random_ids;
use crate::pty::{Exit, Size, Spawn};
use crate::status::{self, Event};

/// Where the foreground process is read (unused on Windows).
const PROC: &str = "/proc";

/// How often [`Terminals::discard`] looks whether the killed programs have exited.
const DISCARD_POLL: Duration = Duration::from_millis(10);

/// Every terminal of this daemon.
pub struct Terminals {
    host: Arc<dyn Host>,
    facts: Facts,
    records: Arc<dyn Records>,
    inner: Mutex<Inner>,
    /// Terminals whose program runs.
    running: Arc<AtomicU32>,
    /// The shell-integration dir once its scripts were written (first shell of the run).
    scripts: OnceLock<Option<PathBuf>>,
    /// The auto-resume engine, told about output, exits and user ends (set once, before any terminal starts).
    watch: OnceLock<Arc<dyn Watch>>,
}

/// Where a terminal's program comes from.
enum Origin {
    /// A new terminal created by `by`, recorded as `agent` when it is one.
    New { by: Creator, agent: Option<TermKind> },
    /// The record of an earlier run comes back (auto-resume, `terminal.resume`), first showing `note`.
    Resume {
        rec: Box<TerminalRec>,
        note: Option<String>,
    },
}

#[derive(Default)]
struct Inner {
    /// In tab (creation) order.
    entries: Vec<Arc<Entry>>,
    /// Attach streams of every connection.
    streams: HashMap<Key, Arc<Entry>>,
    /// The last stream id given out on each connection.
    last_stream: HashMap<u64, u32>,
    last_key: u64,
}

struct Entry {
    /// The terminal's timer key.
    key: u64,
    id: TerminalId,
    session: Session,
    info: Arc<Mutex<Info>>,
}

struct Info {
    /// `terminal.new --title`: shown instead of the program's title.
    user_title: Option<String>,
    /// The title the program set (OSC 0/2); empty when none or after a reset.
    vt_title: String,
    /// The program's file name, shown when there is no other title.
    program: String,
    cwd: String,
    /// The worktree its record joined at the start (the project worktree, else the start cwd).
    worktree: String,
    kind: TerminalKind,
    /// The harness of an agent terminal.
    harness: Option<String>,
    exit: Option<Exit>,
    /// `terminal.close` removed it: its end publishes nothing.
    removed: bool,
    /// When the session asked for its coalesced reports to be flushed.
    flush: Option<Instant>,
    /// The agent status (M3.A1), mirrored in the record.
    status: AgentStatus,
    /// When this terminal last raised attention (M3.A11 rate limit), on the daemon's wall clock.
    attention_ms: Option<u64>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn not_found(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}"))
}

fn not_running(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(ErrorCode::NotRunning, format!("terminal {id} is not running"))
}

impl Terminals {
    pub fn new(host: Arc<dyn Host>, facts: Facts, records: Arc<dyn Records>) -> Terminals {
        Terminals {
            host,
            facts,
            records,
            inner: Mutex::default(),
            running: Arc::new(AtomicU32::new(0)),
            scripts: OnceLock::new(),
            watch: OnceLock::new(),
        }
    }

    /// Connects the auto-resume engine; only the first call counts.
    pub fn set_watch(&self, watch: Arc<dyn Watch>) {
        let _ = self.watch.set(watch);
    }

    fn cancel_retry(&self, id: &TerminalId) {
        if let Some(watch) = self.watch.get() {
            watch.cancel(id);
        }
    }

    /// Whether terminal `id`'s program runs in this daemon now.
    pub fn is_live(&self, id: &TerminalId) -> bool {
        self.find(id).is_ok_and(|entry| entry.session.exit().is_none())
    }

    /// The persisted record of `id`, if any.
    pub fn rec(&self, id: &TerminalId) -> Option<TerminalRec> {
        self.persisted(id)
    }

    /// Starts the program `params.argv` (a shell when empty) under the record `rec` of an earlier run: the record
    /// keeps its id, tab and history and is `running` again (durably) before the program starts; `note` is shown
    /// first. A record that is live in this daemon is refused (`conflict`). On a failed start the record keeps
    /// the state it had.
    pub fn respawn(
        &self,
        rec: TerminalRec,
        params: TerminalNew,
        note: Option<String>,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        if self.find(&rec.id).is_ok() {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                format!("terminal {} is running", rec.id),
            ));
        }
        let origin = Origin::Resume {
            rec: Box::new(rec),
            note,
        };
        self.start(params, origin, settings, display)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    fn find(&self, id: &TerminalId) -> Result<Arc<Entry>, ErrorBody> {
        self.lock()
            .entries
            .iter()
            .find(|entry| entry.id == *id)
            .cloned()
            .ok_or_else(|| not_found(id))
    }

    fn record(&self, entry: &Entry) -> TerminalInfo {
        record(&entry.id, &lock(&entry.info), &self.facts)
    }

    /// The persisted record of `id`, if any.
    fn persisted(&self, id: &TerminalId) -> Option<TerminalRec> {
        self.records.terminals().into_iter().find(|rec| rec.id == *id)
    }

    /// `terminal.new`: records the terminal (durably), then starts the program (no argv: the default or
    /// configured shell, with shell integration when it is on) at the app's last grid, with its display colours.
    pub fn create(
        &self,
        params: TerminalNew,
        by: Creator,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        self.start(params, Origin::New { by, agent: None }, settings, display)
    }

    /// `agent.spawn`: [`Terminals::create`] of the launch argv in `params` (the agent is the PTY's direct program
    /// behind its wrapper, M3.A4), recorded as `agent` (`TermKind::Agent`) so the session id is durable before the
    /// program starts.
    pub fn create_agent(
        &self,
        params: TerminalNew,
        agent: TermKind,
        by: Creator,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let origin = Origin::New { by, agent: Some(agent) };
        self.start(params, origin, settings, display)
    }

    fn start(
        &self,
        mut params: TerminalNew,
        origin: Origin,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let spawn_failed = |message: String| ErrorBody::new(ErrorCode::SpawnFailed, message);
        let id = match &origin {
            Origin::New { .. } => self.fresh_id(),
            Origin::Resume { rec, .. } => {
                params.title = rec.title_user.clone();
                rec.id.clone()
            }
        };
        let agent = match &origin {
            Origin::New { agent, .. } => agent.clone(),
            Origin::Resume { rec, .. } => matches!(rec.kind, TermKind::Agent { .. }).then(|| rec.kind.clone()),
        };
        let cwd = params.cwd.map_or_else(|| self.facts.home.clone(), PathBuf::from);
        let argv: Vec<OsString> = params.argv.iter().map(OsString::from).collect();
        let (program, kind) = if argv.is_empty() {
            (Program::Shell, TerminalKind::Shell)
        } else {
            (Program::Argv(&argv), TerminalKind::Command)
        };
        if !cwd.is_dir() {
            return Err(spawn_failed(format!(
                "the working directory {} does not exist",
                cwd.display()
            )));
        }
        let passwd = passwd_shell();
        let shell = ShellFacts {
            os: Os::HOST,
            configured: settings::configured_shell(settings),
            passwd_shell: passwd.as_deref(),
        };
        let login_path = self.facts.probe.as_deref().and_then(|probe| probe.login_path());
        let base = spawn::with_login_path(Os::HOST, crate::pty::base_env(), login_path.map(OsStr::new));
        let mut env = spawn::env(
            base,
            &EnvFacts {
                os: Os::HOST,
                terminal: &id,
                env: &self.facts.env,
                socket: &self.facts.socket,
                bin_dir: &self.facts.bin_dir,
            },
        );
        let shell_dir = if settings.shell_integration {
            self.scripts()
        } else {
            None
        };
        let mut launch = spawn::launch_integrated(program, &shell, &Files, shell_dir, &mut env)
            .map_err(|err| spawn_failed(err.to_string()))?;
        let codex = codex::arm(agent.as_ref(), &mut env);
        let command = launch.argv.first().cloned().unwrap_or_default();
        let resolved = spawn::resolve(Os::HOST, &command, &env, &executable)
            .ok_or_else(|| spawn_failed(format!("{}: command not found", command.to_string_lossy())))?;
        if let Some(first) = launch.argv.first_mut() {
            *first = resolved.into_os_string();
        }
        let harness = match &agent {
            Some(TermKind::Agent { harness, .. }) => Some(harness.clone()),
            _ => None,
        };
        // An agent is named by its harness, never by the login shell that wraps it.
        let program = harness.clone().unwrap_or_else(|| program_name(&launch.argv));
        let fallback = match harness {
            Some(_) => settings::AGENT_GRID,
            None => settings::DEFAULT_GRID,
        };
        let (cols, rows) = settings::new_grid((params.cols, params.rows), display, fallback);
        let start_cwd = EnvPath(cwd.to_string_lossy().into_owned());
        let launched: Vec<String> = launch
            .argv
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let (worktree, resumed, note) = match origin {
            Origin::New { by, .. } => {
                let worktree = self.records.add(TerminalRec {
                    id: id.clone(),
                    worktree: start_cwd.clone(),
                    kind: match (agent, kind) {
                        (Some(agent), _) => agent,
                        (None, TerminalKind::Shell) => TermKind::Shell,
                        (None, TerminalKind::Command) => TermKind::Command {
                            argv: params.argv.clone(),
                        },
                    },
                    argv: launched,
                    start_cwd,
                    last_cwd: None,
                    title_user: params.title.clone(),
                    size: (cols, rows),
                    state: TermState::Running,
                    status: Default::default(),
                    created_by: by,
                    pid_start: None,
                    retry: None,
                    session_ambiguous: false,
                })?;
                (worktree, None, None)
            }
            Origin::Resume { rec, note } => {
                self.records.update(&id, &mut |stored| {
                    stored.argv.clone_from(&launched);
                    stored.size = (cols, rows);
                    stored.state = TermState::Running;
                    stored.pid_start = None;
                })?;
                (rec.worktree.clone(), Some(rec), note)
            }
        };
        let spec = Spawn {
            argv: launch.argv,
            cwd: cwd.clone(),
            env,
            size: Size { cols, rows },
        };
        let info = Arc::new(Mutex::new(Info {
            user_title: params.title,
            vt_title: String::new(),
            program,
            cwd: cwd.to_string_lossy().into_owned(),
            worktree: worktree.0,
            kind,
            harness,
            exit: None,
            removed: false,
            flush: None,
            status: resumed.as_ref().map(|rec| rec.status.clone()).unwrap_or_default(),
            attention_ms: None,
        }));
        let key = {
            let mut inner = self.lock();
            inner.last_key += 1;
            inner.last_key
        };
        let sink = Arc::new(Report {
            key,
            info: Arc::clone(&info),
            host: Arc::clone(&self.host),
            records: Arc::clone(&self.records),
            running: Arc::clone(&self.running),
            facts: self.facts.clone(),
            watch: self.watch.get().cloned(),
        });
        // Counted before the spawn: a program that exits at once is uncounted by its sink.
        self.running.fetch_add(1, Ordering::AcqRel);
        let hooks = Hooks::new().on_program_status({
            let (sink, id) = (Arc::clone(&sink), id.clone());
            move |status| sink.event(&id, VtEvent::Status(owned(status)))
        });
        let hooks = match &codex {
            Some(watch) => watch.hooks(hooks, Arc::clone(&sink), id.clone()),
            None => hooks,
        };
        let session = Session::spawn(id.clone(), &spec, settings.scrollback, hooks, sink).map_err(|err| {
            self.running.fetch_sub(1, Ordering::AcqRel);
            let undone = match &resumed {
                None => self.records.remove(&id),
                Some(rec) => self.records.update(&id, &mut |stored| stored.state = rec.state.clone()),
            };
            if let Err(undo) = undone {
                tracing::error!(terminal = %id, error = %undo.message, "cannot undo the record of a terminal that never started");
            }
            spawn_failed(format!("{}: {err}", command.to_string_lossy()))
        })?;
        if let Some(watch) = &codex {
            watch.started(session.pid());
        }
        self.host.set_live(self.running.load(Ordering::Acquire));
        if let Some(note) = note {
            session.vt().write(note.as_bytes());
        }
        // The duplicate guard's identity of the direct child (Unix), durable before anyone can crash on it.
        if let Some(pid_start) = crate::resume::pid::pid_start(session.pid())
            && let Err(err) = self
                .records
                .update(&id, &mut |stored| stored.pid_start = Some(pid_start))
        {
            tracing::warn!(terminal = %id, error = %err.message, "cannot record the process identity");
        }
        if let Some(display) = display
            && let Err(err) = session.vt().set_colors(&colors(display))
        {
            tracing::warn!(terminal = %id, %err, "cannot apply the display colours");
        }
        let entry = Arc::new(Entry { key, id, session, info });
        let record = self.record(&entry);
        self.lock().entries.push(entry);
        self.host.publish(&upsert(&record));
        Ok(record)
    }

    /// An id no live terminal and no record has.
    fn fresh_id(&self) -> TerminalId {
        let records = self.records.terminals();
        let mut ids = random_ids();
        loop {
            let id = TerminalId::from_u32(ids());
            if self.find(&id).is_err() && records.iter().all(|rec| rec.id != id) {
                return id;
            }
        }
    }

    fn scripts(&self) -> Option<&Path> {
        self.scripts
            .get_or_init(|| {
                let dir = self.facts.shell_dir.clone()?;
                shell_integration::ensure(&dir)
                    .inspect_err(|err| tracing::warn!(%err, dir = %dir.display(), "shell integration disabled"))
                    .ok()
                    .map(|()| dir)
            })
            .as_deref()
    }

    /// Runs `read` on terminal `id`'s VT under its lock: what the daemon shows (tests compare mirrors with it).
    pub fn with_vt<R>(&self, id: &TerminalId, read: impl FnOnce(&zookeepr_vt::Terminal) -> R) -> Option<R> {
        let entry = self.find(id).ok()?;
        let vt = entry.session.vt();
        Some(read(&vt))
    }

    /// `terminal.list`: every terminal in the records' order (live ones without a record follow in creation
    /// order), each running one with the program in front read now.
    pub fn list(&self) -> Vec<TerminalInfo> {
        let mut entries = self.lock().entries.clone();
        let records = self.records.terminals();
        let mut list = Vec::with_capacity(records.len() + entries.len());
        for rec in &records {
            match entries.iter().position(|entry| entry.id == rec.id) {
                Some(at) => list.push(self.listed(&entries.remove(at))),
                None => list.push(dormant(rec, &self.facts)),
            }
        }
        list.extend(entries.iter().map(|entry| self.listed(entry)));
        list
    }

    /// A live terminal's record with its foreground program.
    fn listed(&self, entry: &Entry) -> TerminalInfo {
        TerminalInfo {
            foreground: entry.session.foreground(Path::new(PROC)),
            ..self.record(entry)
        }
    }

    /// `terminal.read`: the last lines of the daemon VT, its size, screen and cursor. Never resizes.
    pub fn read(&self, params: &TerminalRead) -> Result<TerminalText, ErrorBody> {
        let entry = self.find(&params.id)?;
        let vt = entry.session.vt();
        let internal = |err: zookeepr_vt::Error| ErrorBody::new(ErrorCode::Internal, err.to_string());
        let (cols, rows) = vt.size().map_err(internal)?;
        let (x, y) = vt.cursor().map_err(internal)?;
        Ok(TerminalText {
            terminal: entry.id.clone(),
            cols,
            rows,
            alt_screen: vt.is_alt_screen().map_err(internal)?,
            cursor: [x, y],
            text: vt.read_text(params.line_count()).map_err(internal)?,
        })
    }

    /// `terminal.kill`: the record is `stopped{user}` (durably, so it is never resumed), then hangup now and
    /// `SIGKILL` after the grace; the tab stays and its streams close `killed`.
    pub fn kill(&self, params: &TerminalTarget) -> Result<(), ErrorBody> {
        self.cancel_retry(&params.id);
        let entry = match self.find(&params.id) {
            Ok(entry) => entry,
            Err(err) => {
                return match self.persisted(&params.id) {
                    Some(rec) if matches!(rec.state, TermState::Backoff | TermState::Pending) => {
                        self.stop_retrying(&params.id)
                    }
                    Some(_) => Err(not_running(&params.id)),
                    None => Err(err),
                };
            }
        };
        if entry.session.exit().is_some() {
            return Err(not_running(&entry.id));
        }
        self.records.end(
            &entry.id,
            TermState::Stopped {
                reason: STOPPED_BY_USER.to_owned(),
            },
        )?;
        kill(&entry.session);
        Ok(())
    }

    /// A user stop of a terminal waiting to be resumed: no more attempts, and it is `exited` (durably).
    fn stop_retrying(&self, id: &TerminalId) -> Result<(), ErrorBody> {
        self.records.update(id, &mut |stored| {
            stored.state = TermState::Exited { code: None };
            stored.retry = None;
        })?;
        if let Some(rec) = self.persisted(id) {
            self.host.publish(&upsert(&dormant(&rec, &self.facts)));
        }
        Ok(())
    }

    /// `terminal.close`: forgets the record (durably), kills the program and removes the tab; its streams close
    /// `killed` now. A record of an earlier run is only forgotten.
    pub fn close(&self, params: &TerminalTarget) -> Result<TerminalClosed, ErrorBody> {
        self.cancel_retry(&params.id);
        if self.find(&params.id).is_err() && self.persisted(&params.id).is_some() {
            self.records.remove(&params.id)?;
            self.publish_removed(&params.id);
            return Ok(TerminalClosed { closed: true });
        }
        self.find(&params.id)?;
        self.records.remove(&params.id)?;
        let entry = {
            let mut inner = self.lock();
            let at = inner
                .entries
                .iter()
                .position(|entry| entry.id == params.id)
                .ok_or_else(|| not_found(&params.id))?;
            let entry = inner.entries.remove(at);
            inner.streams.retain(|_, other| !Arc::ptr_eq(other, &entry));
            entry
        };
        lock(&entry.info).removed = true;
        entry.session.close_streams(&CloseReason::Killed);
        if entry.session.exit().is_none() {
            kill(&entry.session);
        }
        self.publish_removed(&entry.id);
        Ok(TerminalClosed { closed: true })
    }

    /// Ends the terminals whose records the workspace already forgot (a removed project, a vanished worktree):
    /// each tab is removed, a live program is killed and its streams close `killed`. Returns once the programs
    /// have exited or `wait` has passed: whether every program exited.
    pub fn discard(&self, ids: &[TerminalId], wait: ExitWait<'_>) -> bool {
        if ids.is_empty() {
            return true;
        }
        for id in ids {
            self.cancel_retry(id);
        }
        let ended: Vec<Arc<Entry>> = {
            let mut inner = self.lock();
            let mut ended = Vec::new();
            inner.entries.retain(|entry| {
                let gone = ids.contains(&entry.id);
                if gone {
                    ended.push(Arc::clone(entry));
                }
                !gone
            });
            inner
                .streams
                .retain(|_, other| !ended.iter().any(|entry| Arc::ptr_eq(other, entry)));
            ended
        };
        for entry in &ended {
            lock(&entry.info).removed = true;
            entry.session.close_streams(&CloseReason::Killed);
            if entry.session.exit().is_none() {
                kill(&entry.session);
            }
        }
        for id in ids {
            self.publish_removed(id);
        }
        let started = Instant::now();
        let start = wait.clock.map(|now| now());
        loop {
            let running =
                wait.held.is_some_and(|held| held()) || ended.iter().any(|entry| entry.session.exit().is_none());
            let elapsed = match (wait.clock, start) {
                (Some(now), Some(start)) => Duration::from_millis(now().saturating_sub(start)),
                _ => started.elapsed(),
            };
            if !running || elapsed >= wait.within {
                return !running;
            }
            thread::sleep(DISCARD_POLL);
        }
    }

    fn publish_removed(&self, id: &TerminalId) {
        self.host.publish(&EventBody::Remove {
            kind: RecordKind::Terminal,
            id: id.to_string(),
        });
    }

    /// `terminal.update`: the user's title (an empty one clears it) shows at once and is upserted; the title and
    /// the new order persist (debounced).
    pub fn update(&self, params: &TerminalUpdate) -> Result<(), ErrorBody> {
        let entry = self.find(&params.id).ok();
        if entry.is_none() && self.persisted(&params.id).is_none() {
            return Err(not_found(&params.id));
        }
        if let Some(order) = params.order {
            self.records.move_to(&params.id, order as usize)?;
        }
        if params.seen == Some(true) {
            self.seen(&params.id);
        }
        let Some(title) = &params.title else {
            return Ok(());
        };
        let title = Some(title.as_str()).filter(|title| !title.is_empty());
        self.records.set_title(&params.id, title)?;
        let record = match &entry {
            Some(entry) => {
                let mut info = lock(&entry.info);
                info.user_title = title.map(str::to_owned);
                (!info.removed).then(|| record(&entry.id, &info, &self.facts))
            }
            None => self.persisted(&params.id).map(|rec| dormant(&rec, &self.facts)),
        };
        if let Some(record) = record {
            self.host.publish(&upsert(&record));
        }
        Ok(())
    }

    /// Terminal `id` was looked at: its latest result is seen (D39), live or a record of an earlier run.
    pub fn seen(&self, id: &TerminalId) {
        if let Ok(entry) = self.find(id) {
            let mut info = lock(&entry.info);
            if !info.removed && status::apply(&mut info.status, Event::Seen, true, 0) {
                status_changed(id, &info.status, &*self.host, &*self.records);
            }
        } else if let Some(mut rec) = self.persisted(id)
            && status::apply(&mut rec.status, Event::Seen, true, 0)
        {
            status_changed(id, &rec.status, &*self.host, &*self.records);
        }
    }

    /// `terminal.attach` from connection `conn`: `reply` gets the new stream id first, then the stream's frames
    /// follow it. Only an app's `owner:true` sets the size.
    pub fn attach(
        &self,
        conn: u64,
        role: Option<Role>,
        outlet: Arc<dyn Outlet>,
        params: &TerminalAttach,
        cell: (u32, u32),
        reply: impl FnOnce(AttachResult) -> bool,
    ) -> Result<(), ErrorBody> {
        let entry = self.find(&params.id)?;
        let key = {
            let mut inner = self.lock();
            let last = inner.last_stream.entry(conn).or_insert(0);
            let stream = last
                .checked_add(1)
                .ok_or_else(|| ErrorBody::new(ErrorCode::Internal, "this connection used every stream id"))?;
            *last = stream;
            let key = Key { conn, stream };
            inner.streams.insert(key, Arc::clone(&entry));
            key
        };
        if reply(AttachResult { stream: key.stream }) {
            let size = Size {
                cols: params.cols,
                rows: params.rows,
            };
            entry
                .session
                .attach(key, outlet, owner::is_owner(role, params.owner), size, cell);
        }
        Ok(())
    }

    /// A stream frame from connection `conn`. Frames on a stream that is not (or no longer) attached are dropped.
    pub fn frame(&self, conn: u64, frame: Frame, cell: (u32, u32)) {
        let key = Key {
            conn,
            stream: frame.stream(),
        };
        let Some(entry) = self.lock().streams.get(&key).cloned() else {
            return;
        };
        let session = &entry.session;
        if frame.kind() == Kind::Data {
            if session.attached(key).is_some() {
                // A refusal is reported by the session as `input_rejected`.
                let _ = session.input(key.stream, frame.into_payload());
            }
            return;
        }
        match frame.parse_payload() {
            Ok(Payload::Credit(n)) => session.credit(key, n),
            Ok(Payload::Resize(size)) => {
                session.resize(key, size, cell);
            }
            Ok(Payload::Focus(focused)) if session.attached(key).is_some() => session.focus(focused),
            Ok(Payload::Close(_)) => {
                session.detach(key);
                self.lock().streams.remove(&key);
            }
            _ => {}
        }
    }

    /// Connection `conn` is gone: its streams end.
    pub fn disconnect(&self, conn: u64) {
        let mut ended: Vec<Arc<Entry>> = Vec::new();
        {
            let mut inner = self.lock();
            inner.last_stream.remove(&conn);
            inner.streams.retain(|key, entry| {
                if key.conn == conn && !ended.iter().any(|seen| Arc::ptr_eq(seen, entry)) {
                    ended.push(Arc::clone(entry));
                }
                key.conn != conn
            });
        }
        for entry in ended {
            entry.session.detach_conn(conn);
        }
    }

    /// The timer reached the coalescing deadline terminal `key` asked for: its reports due then go out.
    pub fn flush(&self, key: u64) {
        let entry = self.lock().entries.iter().find(|entry| entry.key == key).cloned();
        if let Some(entry) = entry {
            let due = lock(&entry.info).flush.take();
            if let Some(at) = due {
                entry.session.flush(at);
            }
        }
    }

    /// The daemon stops: every stream closes with `reason` and every terminal is hung up.
    pub fn hang_up(&self, reason: &CloseReason) {
        let entries = {
            let mut inner = self.lock();
            inner.streams.clear();
            std::mem::take(&mut inner.entries)
        };
        for entry in &entries {
            lock(&entry.info).removed = true;
            entry.session.close_streams(reason);
        }
        // Dropping the sessions hangs their programs up.
        drop(entries);
    }
}

/// Starts killing `session`'s program; a helper thread sends `SIGKILL` once the grace has passed.
fn kill(session: &Session) {
    let mut kill = session.kill(Instant::now());
    let spawned = thread::Builder::new()
        .name(format!("zk-kill-{}", session.pid()))
        .stack_size(64 << 10)
        .spawn(move || {
            if let Some(wait) = kill.deadline().checked_duration_since(Instant::now()) {
                thread::sleep(wait);
            }
            kill.poll(Instant::now());
        });
    if let Err(err) = spawned {
        tracing::warn!(%err, "cannot start the kill timer; the program got only the hangup");
    }
}

fn record(id: &TerminalId, info: &Info, facts: &Facts) -> TerminalInfo {
    let title = info
        .user_title
        .as_deref()
        .or(Some(info.vt_title.as_str()).filter(|title| !title.is_empty()))
        .unwrap_or(&info.program);
    TerminalInfo {
        id: id.clone(),
        title: title.to_owned(),
        env: facts.env.to_string(),
        cwd: info.cwd.clone(),
        worktree: info.worktree.clone(),
        kind: info.kind,
        harness: info.harness.clone(),
        running: info.exit.is_none(),
        exit_code: info.exit.and_then(|exit| exit.code),
        persistence: facts.persistence.get(),
        foreground: None,
        status: status_view(&info.status),
    }
}

/// A record of an earlier run (not running in this one): titled like a live terminal, at its last cwd.
fn dormant(rec: &TerminalRec, facts: &Facts) -> TerminalInfo {
    let (kind, harness) = match &rec.kind {
        TermKind::Shell => (TerminalKind::Shell, None),
        TermKind::Agent { harness, .. } => (TerminalKind::Command, Some(harness.clone())),
        TermKind::Command { .. } => (TerminalKind::Command, None),
    };
    let program = harness.clone().unwrap_or_else(|| {
        let argv: Vec<OsString> = rec.argv.iter().take(1).map(OsString::from).collect();
        program_name(&argv)
    });
    TerminalInfo {
        id: rec.id.clone(),
        title: rec.title_user.clone().unwrap_or(program),
        env: facts.env.to_string(),
        cwd: rec.last_cwd.as_ref().unwrap_or(&rec.start_cwd).as_str().to_owned(),
        worktree: rec.worktree.as_str().to_owned(),
        kind,
        harness,
        running: false,
        exit_code: match rec.state {
            TermState::Exited { code } => code,
            _ => None,
        },
        persistence: facts.persistence.get(),
        foreground: None,
        status: status_view(&rec.status),
    }
}

/// The record's status: none until the program first reported one.
fn status_view(status: &AgentStatus) -> Option<StatusView> {
    (status.seq > 0).then(|| status::view(status))
}

fn upsert(record: &TerminalInfo) -> EventBody {
    EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: serde_json::to_value(record).unwrap_or_default(),
    }
}

/// A program-status report that outlives the VT's parse buffer.
fn owned(status: ProgramStatus<'_>) -> ProgramStatus<'static> {
    let own = |text: Cow<'_, str>| Cow::Owned(text.into_owned());
    ProgramStatus {
        state: status.state,
        kind: status.kind,
        progress: status.progress,
        id: own(status.id),
        app: own(status.app),
        title: own(status.title),
        message: own(status.message),
    }
}

/// The file name of the program `argv` runs.
fn program_name(argv: &[OsString]) -> String {
    argv.first()
        .map(Path::new)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The display facts as VT colours; palette entries the app did not send keep their defaults.
fn colors(display: &Display) -> Colors {
    let rgb = |c: &zookeepr_proto::msg::Rgb| Rgb {
        r: c.0[0],
        g: c.0[1],
        b: c.0[2],
    };
    let mut colors = Colors {
        foreground: rgb(&display.fg),
        background: rgb(&display.bg),
        cursor: rgb(&display.cursor),
        ..Colors::ZOOKEEPR_OLED
    };
    for (slot, color) in colors.ansi.iter_mut().zip(&display.palette) {
        *slot = rgb(color);
    }
    colors
}

/// Whether `path` is a file someone may execute.
#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Whether `path` is a file (Windows runs any file; [`spawn::resolve`] picks the `PATHEXT` ones).
#[cfg(windows)]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// The login shell in the user's passwd entry.
#[cfg(unix)]
fn passwd_shell() -> Option<PathBuf> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    crate::env::probe::parse_passwd_shell(&passwd, rustix::process::getuid().as_raw()).map(PathBuf::from)
}

/// Windows has no passwd shell.
#[cfg(windows)]
fn passwd_shell() -> Option<PathBuf> {
    None
}

/// The real file system for the shell choice.
struct Files;

impl Lookup for Files {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        std::env::var("PATH")
            .ok()
            .and_then(|path| crate::env::sys::find_in_path(&path, name))
            .or_else(|| spawn::standard_install(name, &|key| std::env::var_os(key)).filter(|path| path.is_file()))
    }
}

/// The session's sink: record updates, status and events.
#[path = "registry_report.rs"]
mod report;
use report::{Report, status_changed};

/// Codex panes' session ids (M3.A7).
#[path = "registry_codex.rs"]
mod codex;

/// `terminal.send` and the guarded `terminal.close` (M3.C2).
#[path = "registry_send.rs"]
mod send;

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
