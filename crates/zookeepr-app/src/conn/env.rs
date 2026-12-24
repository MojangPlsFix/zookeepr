//! One environment's connection on the UI thread (M1.U12, M1.U15): the link to its bridge, the handshake and
//! connect sequence, requests and their replies, the event stream, and the attach streams of its tabs.
//!
//! Connect sequence (AC-PROTO-41): `hello` (role `app`); after `welcome`: `core.settings`, `display.set`, then
//! `events.subscribe`; after the snapshot: `terminal.list`, `project.list` then `worktree.list`, and the visible
//! tab is attached again (full resync). Projects and worktrees then follow the `upsert`/`remove` events. The attach
//! plan (`vm/attach_plan.rs`) decides what is attached; this file sends it. GPUI-free: the root view turns
//! [`Update`]s into views.

use std::collections::HashMap;
use std::sync::mpsc::Sender;

use serde_json::{Value, json};
use zookeepr_proto::agent::{AGENT_SPAWN, AgentSpawn};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::errors::KeptError;
use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::handshake::Welcome;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::mgmt::{CORE_STATUS, CORE_STOP};
use zookeepr_proto::model::{ProjectView, StatusView, Worktree};
use zookeepr_proto::msg::{
    APP_VIEW, Activate, CORE_RESUME_ALL, DISPLAY_SET, Display, FocusRequested, Settings, TERMINAL_ATTACH,
    TERMINAL_CLOSE, TERMINAL_LIST, TERMINAL_NEW, TERMINAL_RESUME, TerminalInfo,
};
use zookeepr_proto::notify::{Attention, Notify};
use zookeepr_proto::setup::SetupStatus;
use zookeepr_proto::usage::USAGE_REFRESH;
use zookeepr_proto::worktree::{Branches, WorktreeRemoved};

use super::{Item, Launch, Link, StreamFrame, Wire};
use crate::vm::attach_plan::AttachPlan;
use crate::vm::close::{Action, StopResult};
use crate::vm::conn_state::{ConnState, EnvView};
use crate::vm::harness_versions::HarnessVersions;
use crate::vm::remove::{Notice, RemoveWorktree};
use crate::vm::server_state::Linger;
use crate::vm::setup::SetupCall;
use crate::vm::status_pace::StatusPacer;
use crate::vm::trust::Shows;
use crate::vm::upgrade::Upgrade;
use crate::vm::usage::UsageStore;

/// `events.subscribe`.
pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
/// `project.list`.
pub const PROJECT_LIST: &str = "project.list";
/// `project.add`.
pub const PROJECT_ADD: &str = "project.add";
/// `worktree.list`.
pub const WORKTREE_LIST: &str = "worktree.list";
/// `project.update`, `worktree.update`.
pub const PROJECT_UPDATE: &str = "project.update";
pub const WORKTREE_UPDATE: &str = "worktree.update";
/// `fs.complete`.
pub const FS_COMPLETE: &str = "fs.complete";
/// `worktree.create`.
pub const WORKTREE_CREATE: &str = "worktree.create";
/// `project.remove`.
pub const PROJECT_REMOVE: &str = "project.remove";
/// `worktree.hide`.
pub const WORKTREE_HIDE: &str = "worktree.hide";
/// `terminal.update {id, title?, order?}`: the tab strip's rename and move.
pub const TERMINAL_UPDATE: &str = "terminal.update";
/// `terminal.update` ids start here, apart from the connection's own request ids: only a refusal is heard.
pub const TAB_UPDATE_IDS: u64 = 1 << 48;

mod exited;
mod features;
mod harnesses;
mod incoming;
mod kept;
mod lenient;
mod limits;
mod link;
mod projects;
mod records;
mod refusal;
mod restart;
mod server;
mod settings;
mod setup;
mod statuses;

/// What an environment is and how to reach it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvSpec {
    /// `native` or `wsl:<distro>`.
    pub id: String,
    /// The name banners and tooltips use.
    pub name: String,
    /// `None` while the environment's core is not deployed (WSL before M1.W2).
    pub launch: Option<Launch>,
}

/// Where `agent.spawn` starts an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place<'a> {
    /// A worktree the core lists, by id.
    Worktree(&'a str),
    /// A directory outside every worktree.
    Cwd(&'a str),
}

/// What a sent request is waiting for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pending {
    /// The guarded `core.restart {if_idle:true}` of a core of another build (D11).
    RestartIfIdle,
    Subscribe,
    TerminalList,
    ProjectList,
    /// Every project's worktrees (`project` none), or one project's.
    WorktreeList {
        project: Option<String>,
    },
    /// `terminal.new`, answered as [`Update::TerminalCreated`] or [`Update::TerminalNewFailed`] for `request`.
    TerminalNew {
        request: u64,
    },
    /// `agent.spawn`, answered like `terminal.new` for `request`.
    AgentSpawn {
        request: u64,
    },
    /// `terminal.attach` of `terminal`, sent as request `request`.
    Attach {
        terminal: String,
        request: u64,
    },
    ProjectAdd {
        path: String,
        /// Sent with `folder:true` (after the core found no repository).
        folder: bool,
    },
    /// `worktree.branches {project}` of the new-worktree step.
    Branches {
        project: String,
    },
    /// `fs.complete {prefix: routed}` of the add-project step's `typed` text.
    FsComplete {
        typed: String,
        routed: String,
    },
    /// `terminal.list` read before closing `terminal`, for its foreground program.
    CloseCheck {
        terminal: String,
    },
    /// An unforced `terminal.close` of `terminal`: `busy` ends in [`Update::CloseRefused`].
    Close {
        terminal: String,
    },
    /// `core.stop` of "Quit and stop all terminals".
    Stop,
    /// `worktree.create` of the new-worktree step (a long operation).
    WorktreeCreate {
        branch: String,
    },
    /// `worktree.remove` (a long operation).
    WorktreeRemove(RemoveWorktree),
    /// `project.remove` of project `name`.
    ProjectRemove {
        name: String,
    },
    /// `terminal.list` read before hiding or deleting a worktree (an unconfirmed `HideWorktree` or
    /// `RemoveWorktree`), for the programs and agents in its tabs.
    RemovalCheck(Action),
    /// `worktree.hide {id, hidden}` of worktree `name`.
    Hide {
        name: String,
        hidden: bool,
    },
    /// `core.status`, read for the harnesses on PATH (the new-tab chooser).
    CoreStatus,
    /// `core.linger`.
    Linger,
    /// `core.resume_all`: its terminals come back as they are listed again.
    ResumeAll,
    /// `agent.versions` or `agent.update`, answered as [`Update::Versions`].
    Harness(harnesses::HarnessCall),
    /// A request about the agents' setup, answered as [`Update::Setup`].
    Setup(SetupCall),
    /// `usage.refresh {}` (a long operation), answered as [`Update::Usage`].
    UsageRefresh,
    /// `terminal.put_file` of an image pasted into `terminal`, answered as [`Update::FilePut`].
    PutFile {
        terminal: String,
    },
    /// `terminal.put_part` for `terminal`, answered as [`Update::PartPut`].
    PutPart {
        terminal: String,
    },
    /// The list of kept errors (`errors.list`), answered as [`Update::Errors`].
    Errors,
    /// The named method, whose result is not used.
    Fire(&'static str),
}

/// What changed, for the root view.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// The phase, banner or persistence marker may have changed.
    Phase,
    /// The harnesses on PATH were read again (`core.status`).
    Harnesses,
    /// The usage readings changed, or a `usage.refresh` was answered ([`EnvConn::usage`]).
    Usage,
    /// Subscribed on a new connection: push `app.view` and attach the visible tab again.
    Subscribed,
    Terminals,
    /// A terminal's status was held to pace its glyph (AC-STAT-13): call [`EnvConn::release_statuses`] at this
    /// time (ms on the clock `on_item` runs on).
    StatusDue(u64),
    /// A listed terminal that was not running runs again under its id: its old streams are gone, so the visible
    /// tab has to attach it afresh.
    Relaunched(String),
    Projects,
    /// `terminal.new` `request` created `terminal`.
    TerminalCreated {
        request: u64,
        terminal: String,
    },
    /// `terminal.new` `request` created nothing.
    TerminalNewFailed {
        request: u64,
        message: String,
    },
    ProjectAdded(String),
    /// A note on the project just added (`copy.notice_drvfs`): the notice bar shows it.
    ProjectNotice(Notice),
    ProjectAddFailed {
        path: String,
        message: String,
    },
    /// `fs.complete`'s answer for `prefix`.
    Completed {
        prefix: String,
        paths: Vec<String>,
    },
    /// `worktree.branches`' answer for `project` (M2.P9).
    Branches {
        project: String,
        branches: Branches,
    },
    /// `worktree.branches` for `project` was refused (a folder project, a git failure).
    BranchesFailed {
        project: String,
        message: String,
    },
    /// `terminal` is attached on `stream` of the current link; its frames follow.
    Attached {
        terminal: String,
        stream: u32,
    },
    Stream {
        terminal: String,
        frame: StreamFrame,
    },
    /// The core ended the stream (exited, killed, lost, superseded).
    Closed {
        terminal: String,
        reason: Option<CloseReason>,
    },
    /// The link ended: every stream is gone; these hidden tabs' mirrors are freed.
    Lost {
        freed: Vec<String>,
    },
    Activate(Activate),
    FocusRequested(FocusRequested),
    /// The `notify` event (OSC 9/777, `zookeepr notify`): a desktop notification to show.
    Notify(Notify),
    /// The `attention` event: an agent in an unwatched tab asks for the user.
    Attention(Attention),
    /// The core answered `core.stop` (or was gone).
    Stopped(StopResult),
    /// The terminals were read again for closing this tab: its `foreground` is current.
    CloseChecked(String),
    /// The core kept the tab: its agent is busy, so closing it takes a confirmation.
    CloseRefused(String),
    /// `worktree.create` ended: `worktree` was created (or, `created:false`, an existing checkout was reused).
    WorktreeCreated {
        worktree: Worktree,
        created: bool,
    },
    WorktreeCreateFailed {
        branch: String,
        message: String,
    },
    /// `worktree.remove` `request` ended.
    WorktreeRemoved {
        request: RemoveWorktree,
        result: WorktreeRemoved,
    },
    WorktreeRemoveFailed {
        request: RemoveWorktree,
        code: ErrorCode,
        message: String,
    },
    ProjectRemoveFailed {
        name: String,
        message: String,
    },
    /// The terminals were read again before hiding or deleting a worktree (the removal `Action`): their
    /// `foreground` and status are current.
    RemovalChecked(Action),
    /// `worktree.hide {hidden:false}` listed `id` again (a hidden checkout picked in the new-worktree step).
    WorktreeShown(String),
    WorktreeHideFailed {
        name: String,
        code: ErrorCode,
        message: String,
    },
    /// `call` ended: what is set up, or why not; also when the link ended before the answer. `void`: `harness_hooks`
    /// changed since it was asked, so it tells what the call did but not what is set up now.
    Setup {
        call: SetupCall,
        result: Result<SetupStatus, String>,
        void: bool,
    },
    /// [`EnvConn::versions`] changed.
    Versions,
    /// The image pasted into `terminal` was written on its machine (the path), or not (why); also when the link
    /// ended before the answer.
    FilePut {
        terminal: String,
        result: Result<String, String>,
    },
    /// A part of files for `terminal` was taken (the paths once all are there), or not (why); also when the link ended
    /// before the answer.
    PartPut {
        terminal: String,
        result: Result<Vec<String>, String>,
    },
    /// What the user asked for was refused or failed; the notice says why.
    Refused(Notice),
    /// The core's kept errors.
    Errors(Vec<KeptError>),
    /// `zookeepr errors --clear` ran in this environment: the app's own errors go too.
    ErrorsCleared,
}

/// One environment's connection.
pub struct EnvConn {
    pub index: usize,
    pub spec: EnvSpec,
    pub state: ConnState,
    pub plan: AttachPlan,
    /// When a program there last showed its tab.
    pub shows: Shows,
    link: Option<Link>,
    link_no: u64,
    /// The core answered the current link's `hello` (`welcome` or `refused`). Until then nothing but `hello` goes
    /// out: the bridge sends what it got before the core's first byte again to the core that replaces one that
    /// closed unanswered, so a request sent early could run twice.
    answered: bool,
    /// Dropping it stops the running attempt's deadline thread: the attempt was answered or is over.
    watchdog: Option<Sender<()>>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    /// Long operations still running: op id → the request id whose final reply (or `op.done`) ends them.
    ops: HashMap<String, u64>,
    /// Stream → terminal, on the current link.
    streams: HashMap<u32, String>,
    /// Terminal → the request id of its latest `terminal.attach` still unanswered: the reply of an earlier one
    /// (detached and attached again before it came) is superseded, and its stream is closed.
    attaching: HashMap<String, u64>,
    /// Tabs in order.
    pub terminals: Vec<TerminalInfo>,
    /// The current link's core listed them; before, they are a snapshot's or an earlier link's.
    terminals_listed: bool,
    /// Projects in the user order.
    projects: Vec<ProjectView>,
    /// Every project's worktrees, by project order, then worktree order.
    worktrees: Vec<Worktree>,
    pub welcome: Option<Welcome>,
    /// The current link's core against the build its bridge starts: what may be sent, and the update banner (M5.D1).
    upgrade: Upgrade,
    /// The view to tell the core of once it takes requests ([`EnvConn::push_view`]).
    held_view: Option<EnvView>,
    /// The build the current link's bridge starts ([`Item::Build`]); `None` until known.
    link_build: Option<String>,
    /// How much of the program was sent to a server that had none, in percent; `None` while nothing is sent.
    pub installing: Option<u8>,
    linger: Linger,
    /// Status events paced per terminal (AC-STAT-13): what is held waits for [`EnvConn::release_statuses`].
    pace: StatusPacer<StatusView>,
    /// The terminals the core's last `core` event said were waiting to resume.
    resuming: Vec<TerminalId>,
    /// Exited tabs already sent `terminal.close` ([`EnvConn::close_exited`]).
    closing: Vec<String>,
    /// What a server may still make the app do and keep.
    limits: limits::Limits,
    /// What this core sent that could not be read.
    skipped: lenient::Skipped,
    /// The `core.settings` pushed on every connect; `None` while there are none of the user's (an unusable
    /// `config.toml` since the app's start), when the core keeps its last ones (AC-CONFIG-03).
    pub settings: Option<Settings>,
    pub display: Display,
    /// The core's usage readings (M4.U2).
    pub usage: UsageStore,
    /// The harnesses' versions, once asked for ([`EnvConn::read_versions`]).
    pub versions: HarnessVersions,
    /// What the core told of its agents' setup on this connection; `Err`: it could not.
    setup: Option<Result<SetupStatus, String>>,
    /// The first request id under the `harness_hooks` of now: an answer about the setup to an older one is void.
    setup_from: u64,
}

impl EnvConn {
    pub fn new(index: usize, spec: EnvSpec, settings: impl Into<Option<Settings>>, display: Display) -> EnvConn {
        let state = ConnState::new(spec.launch.is_some());
        EnvConn {
            index,
            spec,
            state,
            plan: AttachPlan::default(),
            shows: Shows::default(),
            link: None,
            link_no: 0,
            answered: false,
            watchdog: None,
            next_id: 1,
            pending: HashMap::new(),
            ops: HashMap::new(),
            streams: HashMap::new(),
            attaching: HashMap::new(),
            terminals: Vec::new(),
            terminals_listed: false,
            projects: Vec::new(),
            worktrees: Vec::new(),
            welcome: None,
            upgrade: Upgrade::Current,
            held_view: None,
            link_build: None,
            installing: None,
            linger: Linger::Untold,
            pace: StatusPacer::default(),
            resuming: Vec::new(),
            closing: Vec::new(),
            limits: Default::default(),
            skipped: Default::default(),
            settings: settings.into(),
            display,
            usage: UsageStore::default(),
            versions: HarnessVersions::default(),
            setup: None,
            setup_from: 0,
        }
    }

    /// The environment stops being connected (`None`) or may be again (`launch`): the current link ends as a lost
    /// one does, and the next attempt starts fresh. The lists stay as the cache.
    pub fn set_launch(&mut self, launch: Option<Launch>, now: u64) -> Vec<Update> {
        let updates = if self.link.is_some() {
            self.end_link(now)
        } else {
            Vec::new()
        };
        self.state = ConnState::new(launch.is_some());
        self.spec.launch = launch;
        updates
    }

    /// The environment left (its distro was unregistered): none of its lists or readings stay, so a distro
    /// registered under the same name starts empty. The link number stays, so what an old link still queued is
    /// never read as a new one's.
    pub fn forget(&mut self) {
        let link_no = self.link_no;
        let spec = EnvSpec {
            launch: None,
            ..self.spec.clone()
        };
        *self = EnvConn::new(self.index, spec, self.settings.clone(), self.display.clone());
        self.link_no = link_no;
    }

    /// The number of the current link: what its items carry, so older links' are dropped.
    pub fn link_no(&self) -> u64 {
        self.link_no
    }

    /// Where the current link's core stands against this app's build.
    pub fn upgrade(&self) -> Upgrade {
        self.upgrade
    }

    /// The core's pid, while connected.
    pub fn core_pid(&self) -> Option<u32> {
        self.welcome.as_ref().map(|w| w.pid)
    }

    /// The projects in the user order.
    pub fn projects(&self) -> &[ProjectView] {
        &self.projects
    }

    /// Every project's worktrees, by project order, then worktree order (the main checkout first).
    pub fn worktrees(&self) -> &[Worktree] {
        &self.worktrees
    }

    /// The lists of the environment's cached snapshot (M2.D2), shown until the core's own replace them.
    pub fn seed(&mut self, projects: Vec<ProjectView>, worktrees: Vec<Worktree>, terminals: Vec<TerminalInfo>) {
        self.projects = projects;
        self.worktrees = worktrees;
        self.terminals = terminals;
    }

    /// Whether a request sent on the current link is still unanswered.
    #[cfg(feature = "ui-test")]
    pub fn requests_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Sends `worktree.list {refresh: true}`, a read the core answers once every git project is refreshed (the
    /// refresh in flight, then one rerun, each applied) and after everything it queued for this link before, so
    /// once no request is pending the app has read all of that, the refreshes' worktrees included (the UI
    /// harness's barrier).
    #[cfg(feature = "ui-test")]
    pub fn sync(&mut self) -> bool {
        self.request(WORKTREE_LIST, json!({ "refresh": true }), Pending::Fire(WORKTREE_LIST))
    }

    /// Whether a tab close waits for its `terminal.list` read ([`Self::check_close`]).
    pub fn close_checking(&self) -> bool {
        self.pending.values().any(|p| matches!(p, Pending::CloseCheck { .. }))
    }

    pub fn stream_of(&self, terminal: &str) -> Option<u32> {
        self.streams.iter().find(|(_, t)| *t == terminal).map(|(s, _)| *s)
    }

    /// The pid of the current link's bridge (`core connect` or `wsl.exe`).
    pub fn bridge_pid(&self) -> Option<u32> {
        self.link.as_ref().and_then(Link::pid)
    }

    /// The wire of the current link.
    pub fn wire(&self) -> Option<&Wire> {
        self.link.as_ref().map(|l| &l.wire)
    }

<<<<<<< HEAD
=======
    /// Spawns the bridge (one attempt at `now`) and says `hello`. A spawn failure is a lost link; the caller
    /// schedules the next attempt with [`ConnState::retry_at`].
    pub fn connect(&mut self, inbox: &Inbox, now: u64) -> Result<(), String> {
        let Some(launch) = self.spec.launch.clone() else {
            return Err(format!("{} is not deployed", self.spec.id));
        };
        self.link_no += 1;
        self.answered = false;
        self.link_build = None;
        self.state.attempt(now);
        match Link::spawn(&launch, inbox, self.index, self.link_no) {
            Ok(link) => {
                link.wire.hello_app(&self.spec.id);
                self.link = Some(link);
                if !launch.times_itself() {
                    self.watch(inbox, now);
                }
                Ok(())
            }
            Err(err) => {
                self.state.lost(now);
                Err(format!("cannot start {}: {err}", launch.program.display()))
            }
        }
    }

    /// Queues [`Item::NoWelcome`] for the current link at the attempt's connect deadline, unless the attempt is
    /// answered or over first (then the thread ends at once). A thread rather than a UI timer: a cancelled timer
    /// still wakes the idle app once it elapses (AC-BUD idle wakeups).
    fn watch(&mut self, inbox: &Inbox, now: u64) {
        let Some(at) = self.state.welcome_deadline() else {
            return;
        };
        let (tx, rx) = mpsc::channel::<()>();
        let wait = Duration::from_millis(at.saturating_sub(now));
        let item = Incoming {
            env: self.index,
            link: self.link_no,
            item: Item::NoWelcome,
        };
        let inbox = inbox.clone();
        let spawned = thread::Builder::new()
            .name(format!("zk-conn-d{}", self.index))
            .stack_size(THREAD_STACK)
            .spawn(move || {
                if rx.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                    inbox.push(item);
                }
            });
        match spawned {
            Ok(_) => self.watchdog = Some(tx),
            Err(err) => tracing::error!(%err, "a connection has no deadline"),
        }
    }

    /// Uses an already running link (tests drive the wire directly).
    pub fn adopt(&mut self, wire: Wire, now: u64) -> u64 {
        self.link_no += 1;
        self.answered = false;
        self.link_build = None;
        self.state.attempt(now);
        wire.hello_app(&self.spec.id);
        self.link = Some(Link::adopted(wire));
        self.link_no
    }

>>>>>>> agent/s2
    /// Sends a request on the current link once its `hello` was answered and its core takes it (only the
    /// management envelope while the core refused the handshake or is being restarted); false (nothing sent)
    /// otherwise.
    fn request(&mut self, method: &str, params: Value, pending: Pending) -> bool {
        let Some(link) = self
            .link
            .as_ref()
            .filter(|_| self.answered && self.upgrade.sends(method))
        else {
            return false;
        };
        let id = self.next_id;
        self.next_id += 1;
        link.wire.request(id, method, params);
        self.pending.insert(id, pending);
        true
    }

    /// Whether the core takes the app's requests: connected, and not being restarted into this app's build.
    pub fn admits(&self) -> bool {
        self.state.accepts_input() && self.upgrade.connects()
    }

    /// A request that needs a live connection; false (nothing sent) when there is none.
    fn live_request(&mut self, method: &str, params: Value, pending: Pending) -> bool {
        self.state.accepts_input() && self.request(method, params, pending)
    }

    /// `terminal.new` (the default shell) in `cwd`, started at `grid` (cols, rows: the terminal area it will show
    /// in, so the shell never starts at a default size and is resized at once); the request id its answer names,
    /// `None` when nothing was sent.
    pub fn new_terminal(&mut self, cwd: Option<&str>, grid: Option<(u16, u16)>) -> Option<u64> {
        let mut params = json!({});
        if let Some(cwd) = cwd {
            params["cwd"] = json!(cwd);
        }
        if let Some((cols, rows)) = grid {
            params["cols"] = json!(cols);
            params["rows"] = json!(rows);
        }
        let request = self.next_id;
        self.live_request(TERMINAL_NEW, params, Pending::TerminalNew { request })
            .then_some(request)
    }

    /// `terminal.list` before closing tab `id`: the answer refreshes every tab's foreground program and ends in
    /// [`Update::CloseChecked`], where the close confirmation is decided.
    pub fn check_close(&mut self, id: &str) -> bool {
        let pending = Pending::CloseCheck {
            terminal: id.to_owned(),
        };
        self.live_request(TERMINAL_LIST, json!({}), pending)
    }

    /// `terminal.close` as the user confirmed it (or for a program that ended): forced past the daemon's
    /// busy-agent guard (D44, AC-CLI-25). Kills the program and removes the tab.
    pub fn close_terminal(&mut self, id: &str) -> bool {
        self.live_request(
            TERMINAL_CLOSE,
            json!({ "id": id, "force": true }),
            Pending::Fire(TERMINAL_CLOSE),
        )
    }

    /// An unconfirmed `terminal.close`: the daemon refuses it while the tab's agent is busy.
    pub fn try_close(&mut self, id: &str) -> bool {
        let pending = Pending::Close {
            terminal: id.to_owned(),
        };
        self.live_request(TERMINAL_CLOSE, json!({ "id": id, "force": false }), pending)
    }

    /// `core.status {}`: the harnesses on PATH are read again; the answer comes as [`Update::Harnesses`].
    pub fn core_status(&mut self) -> bool {
        self.live_request(CORE_STATUS, json!({}), Pending::CoreStatus)
    }

    /// The harness keys (`claude`, `codex`, `omp`, `pi`) the core last reported on PATH (`welcome`, `core.status`).
    pub fn harnesses(&self) -> &[String] {
        self.welcome.as_ref().map_or(&[], |w| w.harnesses.as_slice())
    }

    /// `core.resume_all {}` (the safe-mode banner's action): the core leaves safe mode and resumes every lost
    /// terminal; the list is read again after its answer.
    pub fn resume_all(&mut self) -> bool {
        self.live_request(CORE_RESUME_ALL, json!({}), Pending::ResumeAll)
    }

    /// `terminal.resume {id}`: the terminal's program starts again; its record follows as an upsert.
    pub fn resume_terminal(&mut self, id: &str) -> bool {
        self.live_request(TERMINAL_RESUME, json!({ "id": id }), Pending::Fire(TERMINAL_RESUME))
    }

    /// `agent.spawn` of `harness` in `place` (the core's default without one): a new agent tab the app shows
    /// itself, behind a pending tab; the request id its answer ([`Update::TerminalCreated`] or
    /// [`Update::TerminalNewFailed`]) names, `None` when nothing was sent.
    pub fn spawn_agent(&mut self, harness: &str, place: Option<Place<'_>>) -> Option<u64> {
        let mut params = AgentSpawn {
            harness: harness.to_owned(),
            ..AgentSpawn::default()
        };
        match place {
            Some(Place::Worktree(id)) => params.worktree = Some(id.to_owned()),
            Some(Place::Cwd(cwd)) => params.cwd = Some(cwd.to_owned()),
            None => {}
        }
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        let request = self.next_id;
        self.live_request(AGENT_SPAWN, params, Pending::AgentSpawn { request })
            .then_some(request)
    }

    /// `usage.refresh {}` (↻, palette `Reload usage`): every provider; false without a live connection.
    pub fn usage_refresh(&mut self) -> bool {
        self.live_request(USAGE_REFRESH, json!({}), Pending::UsageRefresh)
    }

    /// `core.stop {resume}`: the core stops every terminal, to come back at the next start
    /// ([`EnvConn::resumes_stopped`]), and exits; the answer comes as [`Update::Stopped`].
    pub fn stop_core(&mut self) -> bool {
        self.request(CORE_STOP, json!({ "resume": true }), Pending::Stop)
    }

    /// `app.view`, when it differs from the last one on this connection.
    pub fn push_view(&mut self, view: EnvView) {
        if !self.upgrade.connects() {
            self.held_view = Some(view);
            return;
        }
        if let Some(view) = self.state.view_push(view) {
            let mut params = json!({ "visible": view.visible, "focused": view.focused });
            for (key, value) in [
                ("selected_project", view.selected_project),
                ("visible_terminal", view.visible_terminal),
            ] {
                if let Some(value) = value {
                    params[key] = Value::String(value);
                }
            }
            self.request(APP_VIEW, params, Pending::Fire(APP_VIEW));
        }
    }

    /// Makes `terminal` the visible tab (or none): attaches it as the size owner at `grid`, detaches the LRU's
    /// overflow. Returns the tabs whose mirrors are to be dropped.
    pub fn show(&mut self, terminal: Option<&str>, grid: (u16, u16)) -> Vec<String> {
        let step = match terminal {
            Some(id) => self.plan.show(id),
            None => self.plan.hide(),
        };
        for id in &step.detach {
            if let Some(stream) = self.stream_of(id) {
                self.streams.remove(&stream);
                if let Some(wire) = self.wire() {
                    wire.close(stream);
                }
            }
        }
        if let Some(id) = step.attach {
            self.attach(&id, grid);
        }
        step.detach
    }

    /// The window no longer shows this environment (another one is selected, or the window closed): every attached
    /// tab is detached (`CLOSE`) and forgotten, so the next [`EnvConn::show`] attaches it again and its paint fills
    /// a fresh mirror (D8: the app attaches only to the terminals it shows). Returns the tabs whose mirrors are to
    /// be dropped.
    pub fn detach_all(&mut self) -> Vec<String> {
        let attached: Vec<String> = self.plan.attached().map(str::to_owned).collect();
        for id in &attached {
            if let Some(stream) = self.stream_of(id) {
                self.streams.remove(&stream);
                if let Some(wire) = self.wire() {
                    wire.close(stream);
                }
            }
            self.plan.forget(id);
        }
        attached
    }

    fn attach(&mut self, id: &str, grid: (u16, u16)) {
        self.sync_grid(grid);
        let params = json!({ "id": id, "cols": grid.0, "rows": grid.1, "owner": true });
        let request = self.next_id;
        let pending = Pending::Attach {
            terminal: id.to_owned(),
            request,
        };
        if self.live_request(TERMINAL_ATTACH, params, pending) {
            self.attaching.insert(id.to_owned(), request);
        }
    }

    /// The grid the app shows terminals at is the one `display.set` reports, so a spawn with no app attached
    /// starts at it (AC-AGENT-34): a changed grid is sent before the attach that uses it. Without a live
    /// connection it goes out with the next `welcome`.
    fn sync_grid(&mut self, grid: (u16, u16)) {
        let grid = [grid.0, grid.1];
        if self.display.grid == grid {
            return;
        }
        self.display.grid = grid;
        let display = serde_json::to_value(&self.display).unwrap_or(Value::Null);
        self.live_request(DISPLAY_SET, display, Pending::Fire(DISPLAY_SET));
    }

    /// A new connection is subscribed: the visible tab is attached again (its paint replaces the frozen mirror).
    pub fn resync(&mut self, grid: (u16, u16)) -> Vec<String> {
        let step = self.plan.resync();
        if let Some(id) = step.attach {
            self.attach(&id, grid);
        }
        step.detach
    }
}

/// A stand-in for the theme's `display.set` values: the engine takes them from its caller.
#[cfg(test)]
pub(crate) fn display(cell: (u16, u16), grid: (u16, u16)) -> Display {
    use zookeepr_proto::msg::Rgb;
    Display {
        fg: Rgb([0xd0; 3]),
        bg: Rgb([0; 3]),
        cursor: Rgb([0xf0; 3]),
        palette: Vec::new(),
        cell: [cell.0, cell.1],
        grid: [grid.0, grid.1],
    }
}

#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod request_tests;
#[cfg(test)]
mod resume_tests;
#[cfg(test)]
mod skip_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;
