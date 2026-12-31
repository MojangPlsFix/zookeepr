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
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{
    AgentStatus, Creator, EnvPath, StatusView, Style, TermKind, TermState, TerminalRec, TypedAgent,
};
use zookeepr_proto::msg::{
    Display, EventBody, RecordKind, Settings, TerminalInfo, TerminalKind, TerminalNew, TerminalRead, TerminalText,
};
use zookeepr_proto::terminal::CommandState;
use zookeepr_proto::variables::Named;
use zookeepr_vt::{Colors, Hooks, ProgramStatus, Rgb};

use self::told::Told;
use super::attach::Key;
use super::session::{Session, Sink, VtEvent};
use super::spawn::{self, Lookup, Os, Program};
use super::uploads::Uploads;
use super::{Facts, Host, Records, Watch};
use crate::agent::harness::{Harness, captures_session, resumes_latest};
use crate::core::settings;
use crate::env::shell_integration;
use crate::ipc::holder::link::Holders;
use crate::model::random_ids;
use crate::pty::{Exit, Processes, Size, Spawn, win_plan};
use crate::status::attention::Marks;
use crate::status::{self, Event};

/// Where the foreground process is read (unused on Windows).
const PROC: &str = "/proc";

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
    /// The PTY holders programs run in (`core serve`; set once, before any terminal starts); without them programs
    /// run on the daemon's own PTYs.
    holders: OnceLock<Arc<Holders>>,
    /// Held from a start's record write until its entry is in place, and by every end (kill, close, discard,
    /// hang-up): an end sees either the record before the start (and the start then refuses) or the started entry.
    /// `true` once the drain closed starts ([`Terminals::close_starts`]).
    lifecycle: Mutex<bool>,
    /// Which programs end with the core.
    told: Arc<Told>,
    /// The files still coming in parts, by connection and terminal (`terminal.put_part`).
    uploads: Mutex<Uploads>,
}

/// Where a terminal's program comes from.
enum Origin {
    /// A new terminal created by `by`, recorded as `agent` when it is one.
    New {
        by: Creator,
        agent: Option<TermKind>,
        quiet: bool,
    },
    /// The record of an earlier run comes back (auto-resume, `terminal.resume`), first showing `note`; `rec` is the
    /// record the resume was decided on, and carries the retry state and ambiguity label the record takes.
    Resume {
        rec: Box<TerminalRec>,
        note: Option<String>,
        run: Resumed,
    },
}

/// What a resumed terminal runs besides its program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resumed {
    /// A shell that then runs `argv` (program first): the table resume of its hand-typed agent, or the command an
    /// OSC 7577 record reported; with the harness the tab shows, if known.
    pub inside: Option<(Option<Harness>, Vec<String>)>,
    /// The start resumes an OSC 7577 record: a loss before its early window ends resumes no 7577 record.
    pub reported: bool,
    /// The harness folders its agent finds its conversation by ([`TerminalRec::folders`]); `None`: those of now.
    pub folders: Option<Named>,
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
    /// Its OSC 7577 records, when it has a token.
    program: Option<Arc<program::Watch>>,
    seen: compress::Seen,
}

struct Info {
    /// `terminal.new --title`: shown instead of the program's title.
    user_title: Option<String>,
    pinned: bool,
    style: Style,
    /// The command its shell ran last, for the app's strip.
    command: Option<CommandState>,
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
    /// Its record's state once the program ended (`exited`, `backoff` after a failed resume attempt,
    /// `stopped{…}`): what its `upsert`s say from then on.
    state: Option<TermState>,
    /// `terminal.close` removed it: its end publishes nothing.
    removed: bool,
    /// Its program is being ended to come back later ([`Terminals::suspend`]): what it still reports changes nothing.
    suspended: bool,
    /// When the session asked for its coalesced reports to be flushed.
    flush: Option<Instant>,
    /// The agent status (M3.A1), mirrored in the record.
    status: AgentStatus,
    /// The record's `quiet` and `unread_hold`, and when this terminal last raised attention.
    marks: Marks,
    /// The daemon's wall clock at the last PTY output, else at the start (`TerminalInfo::last_active_ms`).
    last_active_ms: u64,
    /// A shell tab's hand-typed agent as its record holds it (D41).
    typed: Option<TypedAgent>,
    /// How many sessions its record has named so far ([`records::record`] tells it).
    sessions: u32,
    /// The prompt returned since the latest root report ([`report::returned`]).
    prompt_back: bool,
    /// Who sent the messages that wait for the user's line.
    held: Vec<String>,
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
            holders: OnceLock::new(),
            lifecycle: Mutex::default(),
            told: Arc::default(),
            uploads: Mutex::default(),
        }
    }

    /// Runs every program from now on in a PTY holder of `holders`; only the first call counts.
    pub fn set_holders(&self, holders: Arc<Holders>) {
        let _ = self.holders.set(holders);
    }

    /// The drain: no program starts from now on (`busy`). Returns once a start under way has its entry in place,
    /// so the hang-up ends it.
    pub fn close_starts(&self) {
        *lock(&self.lifecycle) = true;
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

    /// Whether terminal `id`'s program runs in this daemon now, or its end is still being recorded.
    pub fn is_live(&self, id: &TerminalId) -> bool {
        self.find(id).is_ok_and(|entry| lock(&entry.info).exit.is_none())
    }

    /// The persisted record of `id`, if any.
    pub fn rec(&self, id: &TerminalId) -> Option<TerminalRec> {
        self.persisted(id)
    }

    /// The OSC 7577 records saved for terminal `id`, if any.
    pub fn program_records(&self, id: &TerminalId) -> Option<crate::resume::program::Programs> {
        program::load(&self.facts, id)
    }

    /// Starts the program `params.argv` (a shell when empty) under the record `rec` of an earlier run (or of an
    /// earlier program of this run, whose ended tab it replaces): the record keeps its id, tab and history and is
    /// `running` again (durably, [`Taken::take`]) before the program starts; `note` is shown first. Refused with
    /// `conflict` while the terminal is live, and when its record is no longer in the state `rec` was read in (a
    /// stop or close came first); `terminal_not_found` once it is forgotten. A failed start is undone
    /// ([`Taken::undo`]).
    pub fn respawn(
        &self,
        rec: TerminalRec,
        params: TerminalNew,
        note: Option<String>,
        run: Resumed,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let origin = Origin::Resume {
            rec: Box::new(rec),
            note,
            run,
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
        let origin = Origin::New {
            by,
            agent: None,
            quiet: false,
        };
        self.start(params, origin, settings, display)
    }

    /// `agent.spawn`: [`Terminals::create`] of the launch argv in `params` (the agent is the PTY's direct program
    /// behind its wrapper, M3.A4), recorded as `agent` (`TermKind::Agent`) so the session id is durable before the
    /// program starts. `quiet`: its finished turns raise no notification.
    pub fn create_agent(
        &self,
        params: TerminalNew,
        agent: TermKind,
        quiet: bool,
        by: Creator,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let origin = Origin::New {
            by,
            agent: Some(agent),
            quiet,
        };
        self.start(params, origin, settings, display)
    }

    fn start(
        &self,
        params: TerminalNew,
        origin: Origin,
        settings: &Settings,
        display: Option<&Display>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let spawn_failed = |message: String| ErrorBody::new(ErrorCode::SpawnFailed, message);
        let id = match &origin {
            Origin::New { .. } => self.fresh_id(),
            Origin::Resume { rec, .. } => rec.id.clone(),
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
        let inside = matches!(&origin, Origin::Resume { run, .. } if run.inside.is_some());
        // One that comes back is where it is listed: its tab may have moved.
        let folder = match &origin {
            Origin::New { .. } => cwd.to_string_lossy().into_owned(),
            Origin::Resume { rec, .. } => rec.worktree.as_str().to_owned(),
        };
        let kept = match &origin {
            Origin::New { .. } => None,
            Origin::Resume { run, .. } => run.folders.as_ref(),
        };
        let mut launched = self.launch(program, &id, &folder, settings, kept)?;
        if !inside {
            launched.plain_env = None;
        }
        let typed::Launched {
            mut launch,
            plain_env,
            mut env,
            integrated,
            folders,
        } = launched;
        let shell = typed::Shell {
            launch: &mut launch,
            plain_env,
            env: &mut env,
            integrated,
        };
        let typed = typed::start(&self.facts, &origin, agent.as_ref(), program, shell, (&id, &cwd));
        let captures = matches!(&agent, Some(TermKind::Agent { harness, .. }) if captures_session(harness));
        let reported = matches!(&origin, Origin::Resume { run, .. } if run.reported);
        let resume_watch = program::arm(&self.facts, &id, captures, reported, &mut env);
        let command = launch.argv.first().cloned().unwrap_or_default();
        let resolved = spawn::resolve(Os::HOST, &command, &env, &crate::pty::executable)
            .ok_or_else(|| spawn_failed(format!("{}: command not found", command.to_string_lossy())))?;
        if let Some(first) = launch.argv.first_mut() {
            *first = resolved.into_os_string();
        }
        let sessions = u32::from(agent.as_ref().is_some_and(records::holds_session) || typed.typed.is_some());
        // An agent is named by its harness, never by the login shell that wraps it.
        let program = match &agent {
            Some(_) => typed.harness.clone().unwrap_or_default(),
            None => program_name(&launch.argv),
        };
        let fallback = match agent {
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
        let closed = lock(&self.lifecycle);
        if *closed {
            return Err(ErrorBody::new(ErrorCode::Busy, "the daemon is shutting down"));
        }
        // A resume's transition of its record, undone when the program does not start.
        let mut taken = None;
        // A resume's status: an agent's harness reports again; a fresh shell's program starts with none.
        let mut status = AgentStatus::default();
        let now = self.host.wall_ms();
        let mut marks = Marks::default();
        // The record's as it is now, not as it was when the resume was decided on.
        let mut pinned = false;
        let mut style = records::chosen(params.icon, params.color);
        let mut title = params.title;
        let (worktree, note) = match origin {
            Origin::New { by, quiet, .. } => {
                marks.quiet = quiet;
                let worktree = self.records.add(TerminalRec {
                    id: id.clone(),
                    worktree: start_cwd.clone(),
                    kind: match (agent, kind) {
                        (Some(agent), _) => agent,
                        (None, TerminalKind::Shell) => TermKind::Shell,
                        (None, TerminalKind::Command) => TermKind::Command { argv: params.argv },
                        (None, TerminalKind::Unknown) => TermKind::Unknown,
                    },
                    argv: launched,
                    start_cwd,
                    last_cwd: None,
                    title_user: title.clone(),
                    size: (cols, rows),
                    state: TermState::Running,
                    status: Default::default(),
                    created_by: by,
                    pid_start: None,
                    retry: None,
                    session_ambiguous: false,
                    quiet,
                    unread_hold: false,
                    pinned: false,
                    pinned_here: false,
                    folders: Some(folders),
                    style: style.clone(),
                    typed_agent: None,
                    input_left: None,
                })?;
                (worktree, None)
            }
            Origin::Resume { rec, note, .. } => {
                if self.is_live(&id) {
                    return Err(ErrorBody::new(ErrorCode::Conflict, format!("terminal {id} is running")));
                }
                let runs = match agent {
                    Some(_) => Runs::Agent,
                    None if typed.inside => Runs::Inside,
                    None => Runs::Shell,
                };
                self.records.update(&id, &mut |stored| {
                    taken = Taken::take(stored, &rec, (&launched, &folders), (cols, rows), runs, now);
                })?;
                let Some(taken) = &taken else {
                    return Err(ErrorBody::new(
                        ErrorCode::Conflict,
                        format!("terminal {id} was stopped while it was being resumed"),
                    ));
                };
                status.clone_from(&taken.after.status);
                marks.quiet = taken.after.quiet;
                marks.unread_hold = taken.after.unread_hold;
                pinned = taken.after.pinned;
                title.clone_from(&taken.after.title_user);
                style = taken.after.style.clone();
                (taken.after.worktree.clone(), note)
            }
        };
        let spec = Spawn {
            argv: launch.argv,
            cwd: cwd.clone(),
            env,
            size: Size::new(cols, rows).with_cell(settings::cell_px(display)),
        };
        let info = Arc::new(Mutex::new(Info {
            user_title: title,
            pinned,
            style,
            vt_title: String::new(),
            program,
            cwd: cwd.to_string_lossy().into_owned(),
            worktree: worktree.0,
            kind,
            harness: typed.harness,
            exit: None,
            state: None,
            removed: false,
            suspended: false,
            flush: None,
            status,
            marks,
            last_active_ms: self.host.wall_ms(),
            typed: typed.typed,
            sessions,
            prompt_back: false,
            held: Vec::new(),
            command: None,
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
            program: resume_watch.clone(),
            told: Arc::clone(&self.told),
            signals: OnceLock::new(),
            own_marks: Default::default(),
        });
        // Counted before the spawn: a program that exits at once is uncounted by its sink.
        self.running.fetch_add(1, Ordering::AcqRel);
        let hooks = Hooks::new().on_program_status({
            let (sink, id) = (Arc::clone(&sink), id.clone());
            move |status| sink.event(&id, VtEvent::Status(owned(status)))
        });
        let hooks = match &resume_watch {
            Some(watch) => watch.hooks(hooks, Arc::clone(&sink), id.clone(), None),
            None => hooks,
        };
        let session = Session::spawn_managed(
            id.clone(),
            &spec,
            settings.scrollback,
            hooks,
            Arc::clone(&sink) as Arc<dyn Sink>,
            self.holders.get().map(Arc::as_ref),
            note.as_deref(),
        );
        let session = session.map_err(|err| {
            self.running.fetch_sub(1, Ordering::AcqRel);
            // Another terminal's change may have recorded the count with this one in it.
            self.host.set_live(&self.running);
            let undone = match &taken {
                None => self.records.remove(&id),
                Some(taken) => self.records.update(&id, &mut |stored| taken.undo(stored)),
            };
            if let Err(undo) = undone {
                tracing::error!(terminal = %id, error = %undo.message, "cannot undo the record of a terminal that never started");
            }
            spawn_failed(format!("{}: {err}", command.to_string_lossy()))
        })?;
        let _ = sink.signals.set(Arc::clone(session.signals()));
        // This run's identity (the duplicate guard's, and whose OSC 7577 records resume): durable before anyone can
        // crash on it, and before those records are saved under it.
        if let Some(pid_start) = program::run(session.pid())
            && let Err(err) = self
                .records
                .update(&id, &mut |stored| stored.pid_start = Some(pid_start))
        {
            tracing::warn!(terminal = %id, error = %err.message, "cannot record the process identity");
        }
        if let Some(watch) = &resume_watch {
            watch.started(session.pid());
        }
        self.host.set_live(&self.running);
        if let Some(display) = display
            && let Err(err) = session.vt().set_colors(&colors(display))
        {
            tracing::warn!(terminal = %id, %err, "cannot apply the display colours");
        }
        let entry = Arc::new(Entry {
            key,
            id,
            session,
            info,
            program: resume_watch,
            seen: compress::Seen::default(),
        });
        // Before the new one is told: a change of the old one is told before that or not at all.
        if let Some(old) = self.insert(Arc::clone(&entry)) {
            lock(&old.info).removed = true;
        }
        let record = report::publish(&*self.host, &entry.id, &lock(&entry.info), &self.facts);
        // A title whose window ended before the listing was left pending by the timer: it follows the record.
        flush_due(&entry, Some(Instant::now()));
        Ok(record)
    }

    /// Adds `entry` to the tabs, in the place of an ended entry with its id (a resume of this run's terminal),
    /// whose streams are dropped; returns that one.
    fn insert(&self, entry: Arc<Entry>) -> Option<Arc<Entry>> {
        let mut inner = self.lock();
        let Some(at) = inner.entries.iter().position(|other| other.id == entry.id) else {
            inner.entries.push(entry);
            let first = inner.entries.len() == 1;
            drop(inner);
            if first {
                self.look_for_quiet();
            }
            return None;
        };
        let old = std::mem::replace(&mut inner.entries[at], entry);
        inner.streams.retain(|_, other| !Arc::ptr_eq(other, &old));
        Some(old)
    }

    /// An id no live terminal and no record has.
    pub(crate) fn fresh_id(&self) -> TerminalId {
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
    /// order), each running one with the program in front and its resume record read now, each ended one with its
    /// stored state.
    pub fn list(&self) -> Vec<TerminalInfo> {
        self.list_among(&Processes::default())
    }

    fn list_among(&self, seen: &Processes) -> Vec<TerminalInfo> {
        self.rows(|entry| with_programs(self.record(entry), entry, seen))
    }

    /// [`Terminals::list`] with no `foreground`: looks at no process.
    pub fn list_without_foreground(&self) -> Vec<TerminalInfo> {
        self.rows(|entry| self.record(entry))
    }

    /// The rows of [`Terminals::list`], a live terminal's as `live` makes it.
    fn rows(&self, live: impl Fn(&Entry) -> TerminalInfo) -> Vec<TerminalInfo> {
        let mut entries = self.lock().entries.clone();
        let records = self.records.terminals();
        let mut list = Vec::with_capacity(records.len() + entries.len());
        for rec in &records {
            match entries.iter().position(|entry| entry.id == rec.id) {
                Some(at) => {
                    let mut info = live(&entries.remove(at));
                    if !info.running {
                        info.state = Some(rec.state.clone());
                    }
                    list.push(info);
                }
                None => list.push(dormant(rec, &self.facts)),
            }
        }
        list.extend(entries.iter().map(|entry| live(entry)));
        list
    }

    /// `terminal.read`: the last lines of the daemon VT, its size, screen and cursor. Never resizes.
    pub fn read(&self, params: &TerminalRead) -> Result<TerminalText, ErrorBody> {
        let entry = self.shown_entry(&params.id)?;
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

    /// The timer reached the coalescing deadline terminal `key` asked for: its reports due then go out.
    pub fn flush(&self, key: u64) {
        if key == compress::QUIET_KEY {
            return self.compress_quiet();
        }
        let entry = self.lock().entries.iter().find(|entry| entry.key == key).cloned();
        if let Some(entry) = entry {
            flush_due(&entry, None);
            if let Some(watch) = &entry.program {
                let pending = lock(&entry.info).flush;
                program::check(watch, &*self.host, key, pending);
            }
        }
    }
}

/// Emits the coalesced changes `entry`'s session asked to flush for: always, or (`now`) only once their window has
/// ended.
fn flush_due(entry: &Entry, now: Option<Instant>) {
    let due = {
        let mut info = lock(&entry.info);
        match info.flush {
            Some(at) if now.is_none_or(|now| at <= now) => info.flush.take(),
            _ => None,
        }
    };
    if let Some(at) = due {
        entry.session.flush(at);
    }
}

/// The wire records: live, dormant, and their `upsert` event.
#[path = "registry_compress.rs"]
mod compress;
#[path = "registry_resume.rs"]
mod resume;
use resume::{Runs, Taken};

/// Seen results and the "unread" mark (D39).
#[path = "registry_marks.rs"]
mod marks;

#[path = "registry_records.rs"]
mod records;
use records::{dormant, record, upsert, with_programs};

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

/// The name of the program `argv` runs, as every place in the app shows it: without its folder and `.exe`.
fn program_name(argv: &[OsString]) -> String {
    let image = argv.first().map(|program| program.to_string_lossy());
    image
        .map(|image| win_plan::program_name(&image).to_owned())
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
#[path = "registry_told.rs"]
mod told;
use report::{Report, status_changed};

/// Every terminal's OSC 7577 records.
#[path = "registry_program.rs"]
mod program;

#[path = "registry_typed.rs"]
mod typed;

/// `terminal.send|send_key|wait` and the guarded `terminal.close` (M3.C2).
#[path = "registry_send.rs"]
mod send;
pub use send::Wait;

#[path = "registry_agent.rs"]
mod agent;
pub use agent::AgentState;

#[path = "registry_files.rs"]
mod files_put;

/// `terminal.kill`, `terminal.close`, discards and the hang-up.
#[path = "registry_end.rs"]
mod end;

/// `terminal.attach` and the stream frames.
#[path = "registry_attach.rs"]
mod attach_ops;

/// Terminals a PTY holder kept across a core restart: adoption, holder loss, handover.
#[path = "registry_held.rs"]
mod held;

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
