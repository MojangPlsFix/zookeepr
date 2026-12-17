//! One environment's connection on the UI thread (M1.U12, M1.U15): the link to its bridge, the handshake and
//! connect sequence, requests and their replies, the event stream, and the attach streams of its tabs.
//!
//! Connect sequence (AC-PROTO-41): `hello` (role `app`); after `welcome`: `core.settings`, `display.set`, then
//! `events.subscribe`; after the snapshot: `terminal.list`, `project.list` then `worktree.list`, and the visible
//! tab is attached again (full resync). Projects and worktrees then follow the `upsert`/`remove` events. The attach
//! plan (`vm/attach_plan.rs`) decides what is attached; this file sends it. GPUI-free: the root view turns
//! [`Update`]s into views.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::agent::{AGENT_SPAWN, AgentSpawn};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::handshake::{Role, Welcome};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STATUS, CORE_STOP};
use zookeepr_proto::model::{ProjectView, StatusView, Worktree};
use zookeepr_proto::msg::{
    APP_VIEW, Activate, CORE_RESUME_ALL, CORE_SETTINGS, DISPLAY_SET, Display, FocusRequested, Rgb, Settings,
    TERMINAL_ATTACH, TERMINAL_CLOSE, TERMINAL_LIST, TERMINAL_NEW, TERMINAL_RESUME, TerminalInfo,
};
use zookeepr_proto::notify::{Attention, Notify};
use zookeepr_proto::skill::{SKILL_INSTALL, SKILL_REMOVE, SKILL_STATUS, SkillParams, SkillStatus, SkillTarget};
use zookeepr_proto::usage::USAGE_REFRESH;
use zookeepr_proto::worktree::{Branches, WORKTREE_BRANCHES, WORKTREE_REMOVE, WorktreeRemoved};

use super::{Inbox, Incoming, Item, Launch, Link, StreamFrame, THREAD_STACK, Wire};
use crate::vm::attach_plan::AttachPlan;
use crate::vm::close::{Action, StopResult};
use crate::vm::conn_state::{ConnState, EnvView};
use crate::vm::remove::RemoveWorktree;
use crate::vm::status_pace::StatusPacer;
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

mod incoming;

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
    /// `core.resume_all`: its terminals come back as they are listed again.
    ResumeAll,
    /// `skill.*` of the Agent skills page, answered as [`Update::Skill`].
    Skill(SkillCall),
    /// `usage.refresh {}` (a long operation), answered as [`Update::Usage`].
    UsageRefresh,
    /// The result is not used; an error is reported.
    Fire,
}

/// A `skill.*` request of the Agent skills page (D47).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillCall {
    /// `skill.status {}`.
    Status,
    /// `skill.install {target}`: Install and Update.
    Install(SkillTarget),
    /// `skill.remove {target}`.
    Remove(SkillTarget),
}

impl SkillCall {
    /// The target a write names; none for a status read.
    pub const fn target(self) -> Option<SkillTarget> {
        match self {
            SkillCall::Status => None,
            SkillCall::Install(target) | SkillCall::Remove(target) => Some(target),
        }
    }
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
    /// `skill.*` `call` ended: the targets' states, or why not.
    Skill {
        call: SkillCall,
        result: Result<SkillStatus, String>,
    },
    /// A request failed; shown in the log only.
    Failed(String),
}

/// The colours, cell and grid the app paints with (`display.set`), for query replies while no app is attached.
pub fn display(cell: (u16, u16), grid: (u16, u16)) -> Display {
    use crate::ui::theme::{Color, ZOOKEEPR_OLED as P};
    let rgb = |c: Color| Rgb(c.rgb());
    Display {
        fg: rgb(P.fg),
        bg: rgb(P.bg),
        cursor: rgb(P.cursor),
        palette: P.ansi.iter().map(|&c| rgb(c)).collect(),
        cell: [cell.0, cell.1],
        grid: [grid.0, grid.1],
    }
}

fn skill_params(target: SkillTarget) -> Value {
    serde_json::to_value(SkillParams { target: Some(target) }).unwrap_or(Value::Null)
}

fn project_view(value: Value) -> Option<ProjectView> {
    serde_json::from_value(value).ok()
}

/// One environment's connection.
pub struct EnvConn {
    pub index: usize,
    pub spec: EnvSpec,
    pub state: ConnState,
    pub plan: AttachPlan,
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
    /// Projects in the user order.
    projects: Vec<ProjectView>,
    /// Every project's worktrees, by project order, then worktree order.
    worktrees: Vec<Worktree>,
    pub welcome: Option<Welcome>,
    /// Status events paced per terminal (AC-STAT-13): what is held waits for [`EnvConn::release_statuses`].
    pace: StatusPacer<StatusView>,
    /// The terminals the core's last `core` event said were waiting to resume.
    resuming: Vec<TerminalId>,
    pub settings: Settings,
    pub display: Display,
    /// The core's usage readings (M4.U2).
    pub usage: UsageStore,
}

impl EnvConn {
    pub fn new(index: usize, spec: EnvSpec, settings: Settings, display: Display) -> EnvConn {
        let state = ConnState::new(spec.launch.is_some());
        EnvConn {
            index,
            spec,
            state,
            plan: AttachPlan::default(),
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
            projects: Vec::new(),
            worktrees: Vec::new(),
            welcome: None,
            pace: StatusPacer::default(),
            resuming: Vec::new(),
            settings,
            display,
            usage: UsageStore::default(),
        }
    }

    /// The number of the current link: what its items carry, so older links' are dropped.
    #[cfg(feature = "ui-test")]
    pub fn link_no(&self) -> u64 {
        self.link_no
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

    /// Spawns the bridge (one attempt at `now`) and says `hello`. A spawn failure is a lost link; the caller
    /// schedules the next attempt with [`ConnState::retry_at`].
    pub fn connect(&mut self, inbox: &Inbox, now: u64) -> Result<(), String> {
        let Some(launch) = self.spec.launch.clone() else {
            return Err(format!("{} is not deployed", self.spec.id));
        };
        self.link_no += 1;
        self.answered = false;
        self.state.attempt(now);
        match Link::spawn(&launch, inbox, self.index, self.link_no) {
            Ok(link) => {
                link.wire.hello(Role::App);
                self.link = Some(link);
                self.watch(inbox, now);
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
            Err(err) => eprintln!("zookeepr-app: ERROR no connect deadline for {}: {err}", self.spec.id),
        }
    }

    /// Uses an already running link (tests drive the wire directly).
    pub fn adopt(&mut self, wire: Wire, now: u64) -> u64 {
        self.link_no += 1;
        self.answered = false;
        self.state.attempt(now);
        wire.hello(Role::App);
        self.link = Some(Link::adopted(wire));
        self.link_no
    }

    /// Sends a request on the current link once its `hello` was answered; false (nothing sent) otherwise.
    fn request(&mut self, method: &str, params: Value, pending: Pending) -> bool {
        let Some(link) = self.link.as_ref().filter(|_| self.answered) else {
            return false;
        };
        let id = self.next_id;
        self.next_id += 1;
        link.wire.request(id, method, params);
        self.pending.insert(id, pending);
        true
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

    /// `terminal.close`: kills the program and removes the tab. The user already confirmed (or nothing needed
    /// confirming), so it is forced past the daemon's busy-agent guard (D44, AC-CLI-25).
    pub fn close_terminal(&mut self, id: &str) -> bool {
        self.live_request(TERMINAL_CLOSE, json!({ "id": id, "force": true }), Pending::Fire)
    }

    /// `project.add`: a repository becomes a git project (M2.G2); a directory the core finds no repository in
    /// (`not_a_repo`) is added again as a plain folder (D37).
    pub fn add_project(&mut self, path: &str) -> bool {
        self.send_add(path, false)
    }

    fn send_add(&mut self, path: &str, folder: bool) -> bool {
        self.live_request(
            PROJECT_ADD,
            json!({ "path": path, "folder": folder }),
            Pending::ProjectAdd {
                path: path.to_owned(),
                folder,
            },
        )
    }

    /// `project.update {id, order}`: moves a project in the user order (AC-TREE-17).
    pub fn update_project_order(&mut self, id: &str, order: u32) -> bool {
        self.live_request(PROJECT_UPDATE, json!({ "id": id, "order": order }), Pending::Fire)
    }

    /// `worktree.update {id, order}`: moves a linked worktree among its project's (AC-TREE-17).
    pub fn update_worktree_order(&mut self, id: &str, order: u32) -> bool {
        self.live_request(WORKTREE_UPDATE, json!({ "id": id, "order": order }), Pending::Fire)
    }

    /// An Edit modal's save (M2.U5): `project.rename`, `group.rename`, `group.create` or `worktree.rename` with
    /// the modal's params; the tree follows the core's events.
    pub fn edit(&mut self, method: &str, params: Value) -> bool {
        self.live_request(method, params, Pending::Fire)
    }

    /// `worktree.branches {project}`: the answer comes as [`Update::Branches`], a refusal as
    /// [`Update::BranchesFailed`].
    pub fn worktree_branches(&mut self, project: &str) -> bool {
        let pending = Pending::Branches {
            project: project.to_owned(),
        };
        self.live_request(WORKTREE_BRANCHES, json!({ "project": project }), pending)
    }

    /// `fs.complete {prefix: routed}` for the add-project text `typed` (`routed` is `typed` in this environment's
    /// spelling, [`crate::vm::palette::routed_prefix`]): the answer comes as [`Update::Completed`] keyed by
    /// `typed`, its paths in the typed spelling (none when refused).
    pub fn fs_complete(&mut self, typed: &str, routed: &str) -> bool {
        let pending = Pending::FsComplete {
            typed: typed.to_owned(),
            routed: routed.to_owned(),
        };
        self.live_request(FS_COMPLETE, json!({ "prefix": routed }), pending)
    }

    /// `worktree.create` from the palette's new-worktree step: a new `branch` from `from`, or the existing branch
    /// `existing` (a remote one checks out its tracking branch); UI creates focus (PLAN §Create flow).
    pub fn create_worktree(&mut self, project: &str, branch: &str, from: Option<&str>, existing: bool) -> bool {
        let mut params = json!({ "name": branch, "project": project, "focus": true });
        if existing {
            params["existing"] = json!(branch);
        } else {
            params["branch"] = json!(branch);
            if let Some(from) = from {
                params["from"] = json!(from);
            }
        }
        let pending = Pending::WorktreeCreate {
            branch: branch.to_owned(),
        };
        self.live_request(WORKTREE_CREATE, params, pending)
    }

    /// `worktree.remove {id, force, stop_busy, delete_branch}`: the end comes as [`Update::WorktreeRemoved`] or
    /// [`Update::WorktreeRemoveFailed`].
    pub fn remove_worktree(&mut self, request: &RemoveWorktree) -> bool {
        let params = json!({
            "id": request.id,
            "force": request.force,
            "stop_busy": request.stop_busy,
            "delete_branch": request.delete_branch,
        });
        self.live_request(WORKTREE_REMOVE, params, Pending::WorktreeRemove(request.clone()))
    }

    /// `terminal.list` before hiding or deleting a worktree (`removal`); the answer ends in
    /// [`Update::RemovalChecked`].
    pub fn check_removal(&mut self, removal: &Action) -> bool {
        self.live_request(TERMINAL_LIST, json!({}), Pending::RemovalCheck(removal.clone()))
    }

    /// `worktree.hide {id, hidden, force}`: "Remove from list", or back; `force` once the user confirmed stopping
    /// a busy agent in its tabs (the core refuses `busy` otherwise). The tree follows the core's events, a refusal
    /// comes as [`Update::WorktreeHideFailed`] and showing one again as [`Update::WorktreeShown`].
    pub fn hide_worktree(&mut self, id: &str, name: &str, hidden: bool, force: bool) -> bool {
        let pending = Pending::Hide {
            name: name.to_owned(),
            hidden,
        };
        self.live_request(
            WORKTREE_HIDE,
            json!({ "id": id, "hidden": hidden, "force": force }),
            pending,
        )
    }

    /// The worktrees the tree and the palette list: every one not removed from the list.
    pub fn listed_worktrees(&self) -> Vec<Worktree> {
        self.worktrees.iter().filter(|w| !w.hidden).cloned().collect()
    }

    /// `project.remove {id}`: the project leaves through the core's `remove` event; a refusal comes as
    /// [`Update::ProjectRemoveFailed`].
    pub fn remove_project(&mut self, id: &str, name: &str) -> bool {
        let pending = Pending::ProjectRemove { name: name.to_owned() };
        self.live_request(PROJECT_REMOVE, json!({ "id": id }), pending)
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
        self.live_request(TERMINAL_RESUME, json!({ "id": id }), Pending::Fire)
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

    /// `skill.status {}`, `skill.install {target}` or `skill.remove {target}`; the answer comes as
    /// [`Update::Skill`]. False (nothing sent) without a live connection.
    pub fn skill(&mut self, call: SkillCall) -> bool {
        let (method, params) = match call {
            SkillCall::Status => (SKILL_STATUS, json!({})),
            SkillCall::Install(target) => (SKILL_INSTALL, skill_params(target)),
            SkillCall::Remove(target) => (SKILL_REMOVE, skill_params(target)),
        };
        self.live_request(method, params, Pending::Skill(call))
    }

    /// `usage.refresh {}` (↻, palette `Reload usage`): every provider; false without a live connection.
    pub fn usage_refresh(&mut self) -> bool {
        self.live_request(USAGE_REFRESH, json!({}), Pending::UsageRefresh)
    }

    /// `core.stop {}`: the core stops every terminal and exits; the answer comes as [`Update::Stopped`].
    pub fn stop_core(&mut self) -> bool {
        self.request(CORE_STOP, json!({}), Pending::Stop)
    }

    /// `core.restart {if_idle:false}` (the update banner's action).
    pub fn restart_core(&mut self) -> bool {
        self.request(CORE_RESTART, json!({ "if_idle": false }), Pending::Fire)
    }

    /// `core.settings` with `settings` (on connect and after a config reload).
    pub fn push_settings(&mut self, settings: Settings) {
        self.settings = settings;
        if self.state.accepts_input() {
            let params = serde_json::to_value(&self.settings).unwrap_or(Value::Null);
            self.request(CORE_SETTINGS, params, Pending::Fire);
        }
    }

    /// `app.view`, when it differs from the last one on this connection.
    pub fn push_view(&mut self, view: EnvView) {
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
            self.request(APP_VIEW, params, Pending::Fire);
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
        self.live_request(DISPLAY_SET, display, Pending::Fire);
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

#[cfg(test)]
mod resume_tests;
#[cfg(test)]
mod skill_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;
