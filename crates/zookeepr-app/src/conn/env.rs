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
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::handshake::{Persistence, Role, Welcome};
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STOP};
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::{
    APP_VIEW, Activate, CORE_SETTINGS, DISPLAY_SET, DaemonMsg, Display, EventBody, FocusRequested, RecordKind, Reply,
    Rgb, Settings, TERMINAL_ATTACH, TERMINAL_CLOSE, TERMINAL_LIST, TERMINAL_NEW, TerminalInfo,
};
use zookeepr_proto::worktree::{Branches, WORKTREE_BRANCHES, WORKTREE_REMOVE, WorktreeCreated, WorktreeRemoved};

use super::{Inbox, Incoming, Item, Launch, Link, StreamFrame, THREAD_STACK, Wire};
use crate::vm::attach_plan::AttachPlan;
use crate::vm::close::StopResult;
use crate::vm::conn_state::{ConnState, EnvView};
use crate::vm::palette::completion_answer;
use crate::vm::remove::RemoveWorktree;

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
    Attach {
        terminal: String,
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
    /// The result is not used; an error is reported.
    Fire,
}

/// What changed, for the root view.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// The phase, banner or persistence marker may have changed.
    Phase,
    /// Subscribed on a new connection: push `app.view` and attach the visible tab again.
    Subscribed,
    Terminals,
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
    /// Dropping it stops the running attempt's deadline thread: the attempt was answered or is over.
    watchdog: Option<Sender<()>>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    /// Long operations still running: op id → the request id whose final reply (or `op.done`) ends them.
    ops: HashMap<String, u64>,
    /// Stream → terminal, on the current link.
    streams: HashMap<u32, String>,
    /// Tabs in order.
    pub terminals: Vec<TerminalInfo>,
    /// Projects in the user order.
    projects: Vec<ProjectView>,
    /// Every project's worktrees, by project order, then worktree order.
    worktrees: Vec<Worktree>,
    pub welcome: Option<Welcome>,
    pub settings: Settings,
    pub display: Display,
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
            watchdog: None,
            next_id: 1,
            pending: HashMap::new(),
            ops: HashMap::new(),
            streams: HashMap::new(),
            terminals: Vec::new(),
            projects: Vec::new(),
            worktrees: Vec::new(),
            welcome: None,
            settings,
            display,
        }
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
        self.state.attempt(now);
        wire.hello(Role::App);
        self.link = Some(Link::adopted(wire));
        self.link_no
    }

    fn request(&mut self, method: &str, params: Value, pending: Pending) -> bool {
        let Some(link) = &self.link else { return false };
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

    /// `terminal.new` (the default shell) in `cwd`; the request id its answer names, `None` when nothing was sent.
    pub fn new_terminal(&mut self, cwd: Option<&str>) -> Option<u64> {
        let params = match cwd {
            Some(cwd) => json!({ "cwd": cwd }),
            None => json!({}),
        };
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

    /// `terminal.close`: kills the program and removes the tab.
    pub fn close_terminal(&mut self, id: &str) -> bool {
        self.live_request(TERMINAL_CLOSE, json!({ "id": id }), Pending::Fire)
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

    /// `worktree.remove {id, force, delete_branch}`: the end comes as [`Update::WorktreeRemoved`] or
    /// [`Update::WorktreeRemoveFailed`].
    pub fn remove_worktree(&mut self, request: &RemoveWorktree) -> bool {
        let params = json!({ "id": request.id, "force": request.force, "delete_branch": request.delete_branch });
        self.live_request(WORKTREE_REMOVE, params, Pending::WorktreeRemove(request.clone()))
    }

    /// `project.remove {id}`: the project leaves through the core's `remove` event; a refusal comes as
    /// [`Update::ProjectRemoveFailed`].
    pub fn remove_project(&mut self, id: &str, name: &str) -> bool {
        let pending = Pending::ProjectRemove { name: name.to_owned() };
        self.live_request(PROJECT_REMOVE, json!({ "id": id }), pending)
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

    fn attach(&mut self, id: &str, grid: (u16, u16)) {
        let params = json!({ "id": id, "cols": grid.0, "rows": grid.1, "owner": true });
        self.live_request(
            TERMINAL_ATTACH,
            params,
            Pending::Attach {
                terminal: id.to_owned(),
            },
        );
    }

    /// A new connection is subscribed: the visible tab is attached again (its paint replaces the frozen mirror).
    pub fn resync(&mut self, grid: (u16, u16)) -> Vec<String> {
        let step = self.plan.resync();
        if let Some(id) = step.attach {
            self.attach(&id, grid);
        }
        step.detach
    }

    /// One item from the reader thread at `now`.
    pub fn on_item(&mut self, link_no: u64, item: Item, now: u64) -> Vec<Update> {
        if link_no != self.link_no || self.link.is_none() {
            return Vec::new();
        }
        match item {
            Item::Msg(msg) => self.on_msg(msg),
            Item::Stream { stream, frame } => {
                let Some(terminal) = self.streams.get(&stream).cloned() else {
                    return Vec::new();
                };
                if let StreamFrame::Close(reason) = frame {
                    self.streams.remove(&stream);
                    self.plan.forget(&terminal);
                    return vec![Update::Closed { terminal, reason }];
                }
                vec![Update::Stream { terminal, frame }]
            }
            Item::Ended(_) => self.end_link(now),
            // Dropping the link closes the bridge's stdin, which ends it; its reader's late `Ended` is stale. A
            // `welcome` queued before the deadline item cleared the deadline: then nothing ends.
            Item::NoWelcome if self.state.timed_out(now) => self.end_link(now),
            Item::NoWelcome => Vec::new(),
        }
    }

    /// The current link is over: every stream and request with it.
    fn end_link(&mut self, now: u64) -> Vec<Update> {
        let stopping = self.pending.values().any(|p| *p == Pending::Stop);
        self.watchdog = None;
        self.link = None;
        self.welcome = None;
        self.pending.clear();
        self.ops.clear();
        self.streams.clear();
        self.state.lost(now);
        let mut updates = vec![
            Update::Lost {
                freed: self.plan.lost(),
            },
            Update::Phase,
        ];
        if stopping {
            updates.push(Update::Stopped(StopResult::Unreachable));
        }
        updates
    }

    fn on_msg(&mut self, msg: DaemonMsg) -> Vec<Update> {
        match msg {
            DaemonMsg::Welcome(welcome) => {
                self.watchdog = None;
                self.state.welcomed(welcome.persistence == Persistence::Degraded);
                self.welcome = Some(*welcome);
                let settings = serde_json::to_value(&self.settings).unwrap_or(Value::Null);
                let display = serde_json::to_value(&self.display).unwrap_or(Value::Null);
                self.request(CORE_SETTINGS, settings, Pending::Fire);
                self.request(DISPLAY_SET, display, Pending::Fire);
                self.request(EVENTS_SUBSCRIBE, json!({}), Pending::Subscribe);
                vec![Update::Phase]
            }
            DaemonMsg::Refused(refused) => {
                self.watchdog = None;
                self.state.refused(refused.live_terminals);
                vec![Update::Phase]
            }
            DaemonMsg::Response(response) => match (self.pending.remove(&response.id), response.reply) {
                // A long operation started: its end comes on the same id or as `op.done`, whichever is first.
                (Some(pending), Reply::Op(op)) => {
                    self.pending.insert(response.id, pending);
                    self.ops.insert(op.as_str().to_owned(), response.id);
                    Vec::new()
                }
                (Some(pending), reply) => {
                    self.ops.retain(|_, id| *id != response.id);
                    self.on_reply(pending, reply)
                }
                (None, _) => Vec::new(),
            },
            DaemonMsg::Event(event) => self.on_event(event.body),
        }
    }

    fn on_reply(&mut self, pending: Pending, reply: Reply) -> Vec<Update> {
        let value = match reply {
            Reply::Ok(value) => value,
            Reply::Op(_) => return Vec::new(),
            Reply::Err(err) => {
                return match pending {
                    Pending::ProjectAdd { path, folder: false }
                        if err.code == ErrorCode::NotARepo && err.detail.is_none() && self.send_add(&path, true) =>
                    {
                        Vec::new()
                    }
                    Pending::ProjectAdd { path, .. } => vec![Update::ProjectAddFailed {
                        path,
                        message: err.message,
                    }],
                    Pending::Branches { project } => vec![Update::BranchesFailed {
                        project,
                        message: err.message,
                    }],
                    Pending::FsComplete { typed, .. } => vec![Update::Completed {
                        prefix: typed,
                        paths: Vec::new(),
                    }],
                    Pending::Attach { terminal } => {
                        self.plan.forget(&terminal);
                        vec![Update::Failed(format!("attach {terminal}: {}", err.message))]
                    }
                    Pending::Stop => vec![Update::Stopped(StopResult::Failed(err.message))],
                    Pending::TerminalNew { request } => vec![Update::TerminalNewFailed {
                        request,
                        message: err.message,
                    }],
                    Pending::WorktreeCreate { branch } => vec![Update::WorktreeCreateFailed {
                        branch,
                        message: err.message,
                    }],
                    Pending::WorktreeRemove(request) => vec![Update::WorktreeRemoveFailed {
                        request,
                        code: err.code,
                        message: err.message,
                    }],
                    Pending::ProjectRemove { name } => vec![Update::ProjectRemoveFailed {
                        name,
                        message: err.message,
                    }],
                    _ => vec![Update::Failed(err.message)],
                };
            }
        };
        match pending {
            Pending::Subscribe => {
                if let Some(degraded) = value.pointer("/core/persistence").and_then(Value::as_str) {
                    self.state.set_degraded(degraded == "degraded");
                }
                self.request(TERMINAL_LIST, json!({}), Pending::TerminalList);
                self.request(PROJECT_LIST, json!({}), Pending::ProjectList);
                vec![Update::Subscribed, Update::Phase]
            }
            Pending::TerminalList => {
                self.terminals = serde_json::from_value(value).unwrap_or_default();
                vec![Update::Terminals]
            }
            Pending::CloseCheck { terminal } => {
                self.terminals = serde_json::from_value(value).unwrap_or_default();
                vec![Update::Terminals, Update::CloseChecked(terminal)]
            }
            Pending::ProjectList => {
                self.projects = serde_json::from_value(value).unwrap_or_default();
                self.projects.sort_by_key(|p| p.project.order);
                self.request(WORKTREE_LIST, json!({}), Pending::WorktreeList { project: None });
                vec![Update::Projects]
            }
            Pending::WorktreeList { project } => {
                let listed: Vec<Worktree> = serde_json::from_value(value).unwrap_or_default();
                match project {
                    Some(id) => {
                        self.worktrees.retain(|w| w.project.as_str() != id);
                        self.worktrees.extend(listed);
                    }
                    None => self.worktrees = listed,
                }
                self.sort_worktrees();
                vec![Update::Projects]
            }
            Pending::TerminalNew { request } => match serde_json::from_value::<TerminalInfo>(value) {
                Ok(info) => {
                    let terminal = info.id.as_str().to_owned();
                    self.upsert_terminal(info);
                    vec![Update::Terminals, Update::TerminalCreated { request, terminal }]
                }
                Err(err) => vec![Update::TerminalNewFailed {
                    request,
                    message: err.to_string(),
                }],
            },
            Pending::Attach { terminal } => {
                let Some(stream) = value.get("stream").and_then(Value::as_u64) else {
                    return vec![Update::Failed(format!("attach {terminal}: no stream"))];
                };
                let stream = u32::try_from(stream).unwrap_or(0);
                if !self.plan.is_attached(&terminal) {
                    // Detached before the attach completed.
                    if let Some(wire) = self.wire() {
                        wire.close(stream);
                    }
                    return Vec::new();
                }
                self.streams.insert(stream, terminal.clone());
                vec![Update::Attached { terminal, stream }]
            }
            Pending::ProjectAdd { .. } => {
                let mut updates = vec![Update::Projects];
                if let Some(view) = project_view(value) {
                    let id = view.project.id.as_str().to_owned();
                    self.request(
                        WORKTREE_LIST,
                        json!({ "project": id }),
                        Pending::WorktreeList {
                            project: Some(id.clone()),
                        },
                    );
                    updates.push(Update::ProjectAdded(id));
                    self.upsert_project(view);
                }
                updates
            }
            Pending::Branches { project } => match serde_json::from_value(value) {
                Ok(branches) => vec![Update::Branches { project, branches }],
                Err(e) => vec![Update::Failed(format!("worktree.branches {project}: {e}"))],
            },
            Pending::FsComplete { typed, routed } => {
                let answers: Vec<String> = serde_json::from_value(value).unwrap_or_default();
                let paths = answers.iter().map(|a| completion_answer(&typed, &routed, a)).collect();
                vec![Update::Completed { prefix: typed, paths }]
            }
            Pending::Stop => vec![Update::Stopped(StopResult::Stopped)],
            Pending::WorktreeCreate { branch } => match serde_json::from_value::<WorktreeCreated>(value) {
                Ok(done) => {
                    self.upsert_worktree(done.worktree.clone());
                    vec![
                        Update::Projects,
                        Update::WorktreeCreated {
                            worktree: done.worktree,
                            created: done.created,
                        },
                    ]
                }
                Err(e) => vec![Update::WorktreeCreateFailed {
                    branch,
                    message: e.to_string(),
                }],
            },
            Pending::WorktreeRemove(request) => match serde_json::from_value::<WorktreeRemoved>(value) {
                Ok(result) => {
                    self.worktrees.retain(|w| w.id.as_str() != request.id);
                    vec![Update::Projects, Update::WorktreeRemoved { request, result }]
                }
                Err(e) => vec![Update::WorktreeRemoveFailed {
                    request,
                    code: ErrorCode::Internal,
                    message: e.to_string(),
                }],
            },
            Pending::ProjectRemove { .. } | Pending::Fire => Vec::new(),
        }
    }

    /// `op.done`: the end of a long operation this connection started, unless its reply came first.
    fn on_op_done(&mut self, done: zookeepr_proto::msg::OpDone) -> Vec<Update> {
        let Some(id) = self.ops.remove(done.op.as_str()) else {
            return Vec::new();
        };
        let Some(pending) = self.pending.remove(&id) else {
            return Vec::new();
        };
        let reply = match done.outcome {
            zookeepr_proto::msg::OpOutcome::Ok(value) => Reply::Ok(value),
            zookeepr_proto::msg::OpOutcome::Err(err) => Reply::Err(err),
        };
        self.on_reply(pending, reply)
    }

    fn upsert_terminal(&mut self, info: TerminalInfo) {
        match self.terminals.iter_mut().find(|t| t.id == info.id) {
            Some(slot) => *slot = info,
            None => self.terminals.push(info),
        }
    }

    fn upsert_project(&mut self, view: ProjectView) {
        self.projects.retain(|p| p.project.id != view.project.id);
        self.projects.push(view);
        self.projects.sort_by_key(|p| p.project.order);
        self.sort_worktrees();
    }

    fn upsert_worktree(&mut self, worktree: Worktree) {
        match self.worktrees.iter_mut().find(|w| w.id == worktree.id) {
            Some(slot) => *slot = worktree,
            None => self.worktrees.push(worktree),
        }
        self.sort_worktrees();
    }

    /// Project order, then worktree order; worktrees of an unknown project last.
    fn sort_worktrees(&mut self) {
        let projects = &self.projects;
        let rank = |w: &Worktree| {
            let project = projects.iter().position(|p| p.project.id == w.project);
            (project.unwrap_or(usize::MAX), w.order)
        };
        self.worktrees.sort_by_key(rank);
    }

    fn on_event(&mut self, body: EventBody) -> Vec<Update> {
        match body {
            EventBody::Upsert {
                kind: RecordKind::Terminal,
                value,
            } => match serde_json::from_value::<TerminalInfo>(value) {
                Ok(info) => {
                    self.upsert_terminal(info);
                    vec![Update::Terminals]
                }
                Err(_) => Vec::new(),
            },
            EventBody::Remove {
                kind: RecordKind::Terminal,
                id,
            } => {
                self.terminals.retain(|t| t.id.as_str() != id);
                if let Some(stream) = self.stream_of(&id) {
                    self.streams.remove(&stream);
                }
                self.plan.forget(&id);
                vec![Update::Terminals]
            }
            EventBody::Upsert {
                kind: RecordKind::Project,
                value,
            } => match project_view(value) {
                Some(view) => {
                    self.upsert_project(view);
                    vec![Update::Projects]
                }
                None => Vec::new(),
            },
            EventBody::Remove {
                kind: RecordKind::Project,
                id,
            } => {
                self.projects.retain(|p| p.project.id.as_str() != id);
                self.worktrees.retain(|w| w.project.as_str() != id);
                vec![Update::Projects]
            }
            EventBody::Upsert {
                kind: RecordKind::Worktree,
                value,
            } => match serde_json::from_value::<Worktree>(value) {
                Ok(worktree) => {
                    self.upsert_worktree(worktree);
                    vec![Update::Projects]
                }
                Err(_) => Vec::new(),
            },
            EventBody::Remove {
                kind: RecordKind::Worktree,
                id,
            } => {
                self.worktrees.retain(|w| w.id.as_str() != id);
                vec![Update::Projects]
            }
            EventBody::Core(core) => {
                self.state.set_degraded(core.persistence == Persistence::Degraded);
                vec![Update::Phase]
            }
            EventBody::AppActivate(target) => vec![Update::Activate(target)],
            EventBody::FocusRequested(target) => vec![Update::FocusRequested(target)],
            EventBody::OpDone(done) => self.on_op_done(done),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver};

    use zookeepr_proto::frame::{Decoder, Frame, Kind, Origin, Payload};
    use zookeepr_proto::handshake::{EnvInfo, EnvKind, PROTO};
    use zookeepr_proto::msg::{ClientMsg, Event, Response, decode_client_msg};

    use super::*;
    use crate::vm::conn_state::{CONNECT_TIMEOUT_MS, Phase};
    use zookeepr_proto::error::ErrorBody;

    fn conn() -> (EnvConn, Receiver<Vec<u8>>, u64) {
        let spec = EnvSpec {
            id: "native".into(),
            name: "Linux".into(),
            launch: Some(Launch::native("/nowhere/zookeepr".into())),
        };
        let mut conn = EnvConn::new(0, spec, Settings::default(), display((8, 17), (80, 24)));
        let (tx, rx) = mpsc::channel();
        let link = conn.adopt(Wire::new(tx), 0);
        (conn, rx, link)
    }

    /// Every client frame sent so far.
    fn sent(rx: &Receiver<Vec<u8>>) -> Vec<Frame> {
        let mut dec = Decoder::new(Origin::Client);
        for bytes in rx.try_iter() {
            dec.feed(&bytes);
        }
        let mut frames = Vec::new();
        while let Ok(Some(frame)) = dec.next_frame() {
            frames.push(frame);
        }
        frames
    }

    /// The methods of the requests among `frames` (`hello` for the handshake), with their ids.
    fn methods(frames: &[Frame]) -> Vec<(u64, String)> {
        frames
            .iter()
            .filter(|f| f.kind() == Kind::Msg)
            .map(|f| match decode_client_msg(f.payload()).expect("client msg") {
                ClientMsg::Hello(h) => {
                    assert_eq!((h.proto, h.client), (PROTO, Role::App));
                    (0, "hello".to_owned())
                }
                ClientMsg::Request(r) => (r.id, r.m),
            })
            .collect()
    }

    fn welcome(persistence: Persistence) -> Item {
        Item::Msg(DaemonMsg::Welcome(Box::new(Welcome {
            proto: PROTO,
            build: "t".into(),
            pid: 42,
            started_ms: 1,
            env: EnvInfo {
                id: "native".into(),
                kind: EnvKind::Native,
                home: "/home/u".into(),
                shell: "/bin/sh".into(),
                uid: Some(1000),
            },
            ghostty: "1.1.0".into(),
            features: Vec::new(),
            safe_mode: false,
            live_terminals: 0,
            persistence,
            warnings: Vec::new(),
        })))
    }

    fn ok(id: u64, value: Value) -> Item {
        Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Ok(value),
        }))
    }

    fn event(body: EventBody) -> Item {
        Item::Msg(DaemonMsg::Event(Event { seq: 1, body }))
    }

    fn op(id: u64, bits: u32) -> Item {
        Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Op(zookeepr_proto::ids::OpId::from_u32(bits)),
        }))
    }

    fn op_done(bits: u32, outcome: zookeepr_proto::msg::OpOutcome) -> Item {
        event(EventBody::OpDone(zookeepr_proto::msg::OpDone {
            op: zookeepr_proto::ids::OpId::from_u32(bits),
            outcome,
        }))
    }

    /// A welcomed and subscribed connection; the frames so far are drained.
    fn live() -> (EnvConn, Receiver<Vec<u8>>, u64) {
        let (mut c, rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        c.on_item(link, ok(3, json!({"seq": 0})), 1);
        sent(&rx);
        (c, rx, link)
    }

    fn last_request(rx: &Receiver<Vec<u8>>) -> zookeepr_proto::msg::Request {
        let frames = sent(rx);
        match frames.last().map(|f| decode_client_msg(f.payload())) {
            Some(Ok(ClientMsg::Request(r))) => r,
            other => panic!("{other:?}"),
        }
    }

    fn created_value() -> Value {
        json!({"created": true, "branch_created": true, "base": "origin/main", "fetched": true,
               "worktree": {"id": "w_00000009", "project": "p_00000001", "env": "native", "name": "login-fix",
                            "path": "/src/z.worktrees/login-fix", "main": false, "order": 1, "branch": "login-fix"},
               "persistence": "durable", "focused": true})
    }

    #[test]
    fn worktree_create_ends_on_op_done_or_the_final_reply_once() {
        let (mut c, rx, link) = live();
        assert!(c.create_worktree("p_00000001", "login-fix", Some("origin/main"), false));
        let req = last_request(&rx);
        assert_eq!(req.m, WORKTREE_CREATE);
        assert_eq!(
            req.p,
            json!({"name": "login-fix", "project": "p_00000001", "focus": true, "branch": "login-fix",
                   "from": "origin/main"})
        );
        // The op reply starts it; `op.done` ends it; the final reply on the same id is then a duplicate.
        assert_eq!(c.on_item(link, op(req.id, 7), 2), []);
        let updates = c.on_item(link, op_done(7, zookeepr_proto::msg::OpOutcome::Ok(created_value())), 3);
        let [
            Update::Projects,
            Update::WorktreeCreated {
                worktree,
                created: true,
            },
        ] = &updates[..]
        else {
            panic!("{updates:?}");
        };
        assert_eq!(worktree.id.as_str(), "w_00000009");
        assert!(c.worktrees().iter().any(|w| w.id.as_str() == "w_00000009"));
        assert_eq!(c.on_item(link, ok(req.id, created_value()), 4), []);
        // The final reply first: a later `op.done` is a duplicate.
        assert!(c.create_worktree("p_00000001", "x", None, true));
        let req = last_request(&rx);
        assert_eq!(
            req.p,
            json!({"name": "x", "project": "p_00000001", "focus": true, "existing": "x"})
        );
        c.on_item(link, op(req.id, 8), 5);
        let err = ErrorBody::new(ErrorCode::PathExists, "taken");
        assert_eq!(
            c.on_item(
                link,
                Item::Msg(DaemonMsg::Response(Response {
                    id: req.id,
                    reply: Reply::Err(err.clone())
                })),
                6
            ),
            [Update::WorktreeCreateFailed {
                branch: "x".into(),
                message: "taken".into()
            }]
        );
        assert_eq!(
            c.on_item(link, op_done(8, zookeepr_proto::msg::OpOutcome::Err(err)), 7),
            []
        );
        // An op of another client is not ours.
        assert_eq!(
            c.on_item(link, op_done(9, zookeepr_proto::msg::OpOutcome::Ok(json!({}))), 8),
            []
        );
    }

    #[test]
    fn worktree_remove_reports_result_and_refusal() {
        let (mut c, rx, link) = live();
        let request = RemoveWorktree {
            id: "w_00000009".into(),
            name: "login-fix".into(),
            force: false,
            delete_branch: true,
        };
        assert!(c.remove_worktree(&request));
        let req = last_request(&rx);
        assert_eq!(req.m, WORKTREE_REMOVE);
        assert_eq!(
            req.p,
            json!({"id": "w_00000009", "force": false, "delete_branch": true})
        );
        c.on_item(link, op(req.id, 1), 2);
        let err = ErrorBody::new(ErrorCode::DirtyWorktree, "dirty");
        assert_eq!(
            c.on_item(link, op_done(1, zookeepr_proto::msg::OpOutcome::Err(err)), 3),
            [Update::WorktreeRemoveFailed {
                request: request.clone(),
                code: ErrorCode::DirtyWorktree,
                message: "dirty".into()
            }]
        );
        assert!(c.remove_worktree(&request));
        let req = last_request(&rx);
        c.on_item(link, op(req.id, 2), 4);
        let removed = json!({"removed": true, "terminals_closed": [], "branch": "login-fix", "branch_deleted": true,
                             "warnings": []});
        let updates = c.on_item(link, ok(req.id, removed), 5);
        assert!(
            matches!(&updates[..], [Update::Projects, Update::WorktreeRemoved { result, .. }] if result.branch_deleted)
        );
        // A lost link forgets the running ops.
        assert!(c.remove_worktree(&request));
        let req = last_request(&rx);
        c.on_item(link, op(req.id, 3), 6);
        c.on_item(link, Item::Ended("gone".into()), 7);
        assert!(c.ops.is_empty());
    }

    #[test]
    fn project_remove_refusal_is_reported() {
        let (mut c, rx, link) = live();
        assert!(c.remove_project("p_00000001", "zookeepr"));
        let req = last_request(&rx);
        assert_eq!(
            (req.m.as_str(), req.p.clone()),
            (PROJECT_REMOVE, json!({"id": "p_00000001"}))
        );
        let err = ErrorBody::new(ErrorCode::Busy, "busy");
        assert_eq!(
            c.on_item(
                link,
                Item::Msg(DaemonMsg::Response(Response {
                    id: req.id,
                    reply: Reply::Err(err)
                })),
                2
            ),
            [Update::ProjectRemoveFailed {
                name: "zookeepr".into(),
                message: "busy".into()
            }]
        );
        assert!(c.remove_project("p_00000001", "zookeepr"));
        let req = last_request(&rx);
        assert_eq!(
            c.on_item(link, ok(req.id, json!({"removed": true, "terminals_closed": []})), 3),
            []
        );
    }

    fn info(id: &str) -> Value {
        json!({"id": id, "title": "sh", "env": "native", "cwd": "/", "kind": "shell", "running": true,
               "persistence": "durable"})
    }

    /// AC-PROTO-41 (app part): `core.settings` and `display.set` precede `events.subscribe` on every connect.
    #[test]
    fn connect_sequence() {
        let (mut c, rx, link) = conn();
        assert_eq!(methods(&sent(&rx)), [(0, "hello".to_owned())]);
        assert_eq!(c.on_item(link, welcome(Persistence::Durable), 1), [Update::Phase]);
        assert_eq!(c.state.phase(), Phase::Connected);
        assert_eq!(c.core_pid(), Some(42));
        let frames = sent(&rx);
        assert_eq!(
            methods(&frames),
            [
                (1, CORE_SETTINGS.to_owned()),
                (2, DISPLAY_SET.to_owned()),
                (3, EVENTS_SUBSCRIBE.to_owned())
            ]
        );
        let Ok(ClientMsg::Request(display)) = decode_client_msg(frames[1].payload()) else {
            panic!()
        };
        assert_eq!(display.p["grid"], json!([80, 24]));
        assert_eq!(display.p["bg"], json!("#000000"));

        let updates = c.on_item(
            link,
            ok(
                3,
                json!({"seq": 0, "core": {"safe_mode": false, "persistence": "degraded"}}),
            ),
            2,
        );
        assert_eq!(updates, [Update::Subscribed, Update::Phase]);
        assert!(
            c.state.banner(2, "Linux").is_some(),
            "degraded marker from the snapshot"
        );
        assert_eq!(
            methods(&sent(&rx)),
            [(4, TERMINAL_LIST.to_owned()), (5, PROJECT_LIST.to_owned())]
        );

        // A new connection repeats the sequence.
        assert_eq!(
            c.on_item(link, Item::Ended("eof".into()), 3),
            [Update::Lost { freed: vec![] }, Update::Phase]
        );
        assert!(c.state.frozen());
        let (tx, rx) = mpsc::channel();
        let link = c.adopt(Wire::new(tx), 4);
        c.on_item(link, welcome(Persistence::Durable), 5);
        let names: Vec<String> = methods(&sent(&rx)).into_iter().map(|(_, m)| m).collect();
        assert_eq!(names, ["hello", CORE_SETTINGS, DISPLAY_SET, EVENTS_SUBSCRIBE]);
    }

    #[test]
    fn stale_links_are_ignored() {
        let (mut c, _rx, link) = conn();
        assert!(c.on_item(link + 1, welcome(Persistence::Durable), 1).is_empty());
        assert_eq!(c.state.phase(), Phase::Starting);
    }

    /// M1.W3: the deadline item ends a link that got no `welcome` within 45 s; the next attempt backs off.
    #[test]
    fn no_welcome_within_45s_ends_attempt() {
        let (mut c, rx, link) = conn();
        let at = c.state.welcome_deadline().expect("the attempt waits for its welcome");
        assert_eq!(at, CONNECT_TIMEOUT_MS);
        assert!(
            c.on_item(link, Item::NoWelcome, at - 1).is_empty(),
            "early timers do nothing"
        );
        assert_eq!(c.state.phase(), Phase::Starting);
        assert_eq!(
            c.on_item(link, Item::NoWelcome, at),
            [Update::Lost { freed: vec![] }, Update::Phase]
        );
        assert!(c.wire().is_none(), "the link is dropped, closing the bridge's stdin");
        assert_eq!(c.state.phase(), Phase::Disconnected { since: at });
        assert_eq!(c.state.retry_at(at), Some(at + 1_000));
        assert!(
            c.on_item(link, Item::Ended("eof".into()), at + 1).is_empty(),
            "the bridge's own end is stale"
        );
        drop(rx);

        // A welcomed attempt ignores its deadline.
        let (tx, _rx) = mpsc::channel();
        let link = c.adopt(Wire::new(tx), 2 * CONNECT_TIMEOUT_MS);
        c.on_item(link, welcome(Persistence::Durable), 2 * CONNECT_TIMEOUT_MS + 1);
        assert!(c.on_item(link, Item::NoWelcome, 4 * CONNECT_TIMEOUT_MS).is_empty());
        assert_eq!(c.state.phase(), Phase::Connected);
    }

    /// The deadline thread of a spawned attempt queues `NoWelcome` for its link once the deadline passes; a
    /// `welcome` stops it, so a connected app keeps no deadline running.
    #[test]
    fn the_deadline_thread_queues_no_welcome_or_stops() {
        let spec = EnvSpec {
            id: "native".into(),
            name: "Linux".into(),
            launch: None,
        };
        let mut c = EnvConn::new(3, spec, Settings::default(), display((8, 17), (80, 24)));
        let inbox = Inbox::default();
        c.state.attempt(0);
        c.link_no = 7;
        c.watch(&inbox, CONNECT_TIMEOUT_MS);
        let got = loop {
            let mut batch = inbox.drain();
            if let Some(got) = batch.pop() {
                break got;
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!((got.env, got.link, got.item), (3, 7, Item::NoWelcome));

        let (mut c, _rx, link) = conn();
        c.watch(&inbox, 0);
        assert!(c.watchdog.is_some());
        c.on_item(link, welcome(Persistence::Durable), 1);
        assert!(c.watchdog.is_none(), "the welcome stops the deadline thread");
    }

    /// Attach with LRU: the plan's steps go out as `terminal.attach` and `CLOSE`; frames are routed by stream.
    #[test]
    fn attach_routes_frames_and_detaches_overflow() {
        let (mut c, rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        sent(&rx);
        assert!(c.show(Some("t_a"), (100, 30)).is_empty());
        let frames = sent(&rx);
        let Ok(ClientMsg::Request(req)) = decode_client_msg(frames[0].payload()) else {
            panic!()
        };
        assert_eq!(req.m, TERMINAL_ATTACH);
        assert_eq!(req.p, json!({"id": "t_a", "cols": 100, "rows": 30, "owner": true}));
        let updates = c.on_item(link, ok(req.id, json!({"stream": 7})), 2);
        assert!(matches!(&updates[..], [Update::Attached { terminal, stream: 7, .. }] if terminal == "t_a"));
        let data = Item::Stream {
            stream: 7,
            frame: StreamFrame::Data(b"x".to_vec()),
        };
        assert_eq!(
            c.on_item(link, data, 3),
            [Update::Stream {
                terminal: "t_a".into(),
                frame: StreamFrame::Data(b"x".to_vec())
            }]
        );
        let unknown = Item::Stream {
            stream: 9,
            frame: StreamFrame::PaintEnd,
        };
        assert!(c.on_item(link, unknown, 3).is_empty());

        for id in ["t_b", "t_c"] {
            c.show(Some(id), (100, 30));
        }
        sent(&rx);
        assert_eq!(c.show(Some("t_d"), (100, 30)), ["t_a"]);
        let frames = sent(&rx);
        let close = frames.iter().find(|f| f.kind() == Kind::Close).expect("CLOSE for t_a");
        assert_eq!(
            (close.stream(), close.parse_payload().unwrap()),
            (7, Payload::Close(None))
        );
        assert_eq!(c.stream_of("t_a"), None);

        let closed = Item::Stream {
            stream: 7,
            frame: StreamFrame::Close(Some(CloseReason::Killed)),
        };
        assert!(c.on_item(link, closed, 4).is_empty(), "already detached");
    }

    #[test]
    fn attach_result_after_detach_closes_the_stream() {
        let (mut c, rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        c.show(Some("t_a"), (80, 24));
        let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
        c.plan.forget("t_a");
        assert!(c.on_item(link, ok(id, json!({"stream": 3})), 2).is_empty());
        let frames = sent(&rx);
        assert_eq!(frames.iter().map(Frame::kind).collect::<Vec<_>>(), [Kind::Close]);
    }

    #[test]
    fn requests_need_a_live_connection() {
        let (mut c, rx, link) = conn();
        sent(&rx);
        assert_eq!(c.new_terminal(None), None, "not welcomed yet");
        c.show(Some("t_a"), (80, 24));
        assert!(sent(&rx).is_empty(), "attach waits for the connection");
        c.on_item(link, welcome(Persistence::Durable), 1);
        c.on_item(link, ok(3, json!({"seq": 0})), 1);
        sent(&rx);
        assert_eq!(c.resync((80, 24)), Vec::<String>::new());
        assert_eq!(
            methods(&sent(&rx)).last().map(|(_, m)| m.clone()),
            Some(TERMINAL_ATTACH.to_owned())
        );
        let request = c.new_terminal(Some("/srv")).expect("sent");
        let frames = sent(&rx);
        let Ok(ClientMsg::Request(req)) = decode_client_msg(frames[0].payload()) else {
            panic!()
        };
        assert_eq!((req.m.as_str(), req.p.clone()), (TERMINAL_NEW, json!({"cwd": "/srv"})));
        assert_eq!(req.id, request, "the answer names the returned request");
        let updates = c.on_item(link, ok(req.id, info("t_new")), 2);
        assert_eq!(
            updates,
            [
                Update::Terminals,
                Update::TerminalCreated {
                    request,
                    terminal: "t_new".into()
                }
            ]
        );
        assert_eq!(c.terminals.len(), 1);
        // A refused `terminal.new` names its request too.
        let request = c.new_terminal(None).expect("sent");
        sent(&rx);
        let refused = DaemonMsg::Response(Response {
            id: request,
            reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("no shell")),
        });
        assert_eq!(
            c.on_item(link, Item::Msg(refused), 3),
            [Update::TerminalNewFailed {
                request,
                message: "no shell".into()
            }]
        );
    }

    #[test]
    fn events_update_tabs_projects_and_banners() {
        let (mut c, rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        c.on_item(link, ok(3, json!({"seq": 0})), 2);
        c.on_item(link, ok(4, json!([info("t_1"), info("t_2")])), 2);
        assert_eq!(c.terminals.len(), 2);
        c.on_item(
            link,
            event(EventBody::Upsert {
                kind: RecordKind::Terminal,
                value: info("t_3"),
            }),
            3,
        );
        c.on_item(
            link,
            event(EventBody::Remove {
                kind: RecordKind::Terminal,
                id: "t_1".into(),
            }),
            3,
        );
        let ids: Vec<&str> = c.terminals.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["t_2", "t_3"]);

        let project = |id: &str, order: u64| json!({"env": "native", "id": id, "name": id, "root": format!("/{id}"), "kind": "git", "order": order});
        let worktree = |id: &str, project: &str, order: u64| {
            json!({"id": id, "project": project, "env": "native", "name": id, "path": format!("/{id}"),
                   "main": order == 0, "order": order})
        };
        c.on_item(link, ok(5, json!([project("p_b", 1), project("p_a", 0)])), 4);
        let ids = |c: &EnvConn| {
            c.projects()
                .iter()
                .map(|p| p.project.id.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&c), ["p_a", "p_b"]);
        // The worktrees of every project follow the project list, in project order then worktree order.
        let list = methods(&sent(&rx)).last().cloned().unwrap();
        assert_eq!(list.1, WORKTREE_LIST);
        let listed = json!([
            worktree("w_b0", "p_b", 0),
            worktree("w_a1", "p_a", 1),
            worktree("w_a0", "p_a", 0)
        ]);
        assert_eq!(c.on_item(link, ok(list.0, listed), 4), [Update::Projects]);
        let wts = |c: &EnvConn| {
            c.worktrees()
                .iter()
                .map(|w| w.id.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(wts(&c), ["w_a0", "w_a1", "w_b0"]);
        let upsert = |value| {
            event(EventBody::Upsert {
                kind: RecordKind::Worktree,
                value,
            })
        };
        assert_eq!(
            c.on_item(link, upsert(worktree("w_b1", "p_b", 1)), 4),
            [Update::Projects]
        );
        assert_eq!(
            c.on_item(link, upsert(worktree("w_a1", "p_a", 2)), 4),
            [Update::Projects]
        );
        assert_eq!(c.on_item(link, upsert(json!({"id": "bad"})), 4), []);
        assert_eq!(wts(&c), ["w_a0", "w_a1", "w_b0", "w_b1"]);
        assert_eq!(c.worktrees()[1].order, 2);
        let remove = |kind, id: &str| event(EventBody::Remove { kind, id: id.into() });
        assert_eq!(
            c.on_item(link, remove(RecordKind::Worktree, "w_a1"), 4),
            [Update::Projects]
        );
        assert_eq!(wts(&c), ["w_a0", "w_b0", "w_b1"]);
        // A project's order change re-sorts its worktrees with it.
        c.on_item(
            link,
            event(EventBody::Upsert {
                kind: RecordKind::Project,
                value: project("p_a", 2),
            }),
            4,
        );
        assert_eq!(ids(&c), ["p_b", "p_a"]);
        assert_eq!(wts(&c), ["w_b0", "w_b1", "w_a0"]);
        c.on_item(link, remove(RecordKind::Project, "p_a"), 4);
        assert_eq!(ids(&c), ["p_b"]);
        assert_eq!(wts(&c), ["w_b0", "w_b1"]);

        // `project.add` lists the new project's worktrees, replacing only that project's.
        assert!(c.add_project("/p_c"));
        let add = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
        assert_eq!(
            c.on_item(link, ok(add, project("p_c", 3)), 4),
            [Update::Projects, Update::ProjectAdded("p_c".into())]
        );
        let (list, method) = methods(&sent(&rx)).last().cloned().unwrap();
        assert_eq!(method, WORKTREE_LIST);
        c.on_item(link, ok(list, json!([worktree("w_c0", "p_c", 0)])), 4);
        assert_eq!(wts(&c), ["w_b0", "w_b1", "w_c0"]);

        assert!(c.add_project("/srv/x"));
        let id = methods(&sent(&rx)).last().map(|(id, _)| *id).unwrap();
        let err = Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Err(zookeepr_proto::error::ErrorBody::bad_request("nope")),
        }));
        assert_eq!(
            c.on_item(link, err, 5),
            [Update::ProjectAddFailed {
                path: "/srv/x".into(),
                message: "nope".into()
            }]
        );

        // No repository: added again as a plain folder; a second refusal is shown.
        let last_add = |rx: &Receiver<Vec<u8>>| {
            let frames = sent(rx);
            let Ok(ClientMsg::Request(req)) = decode_client_msg(frames.last().unwrap().payload()) else {
                panic!("a request")
            };
            assert_eq!(req.m, "project.add");
            (req.id, req.p)
        };
        let refuse = |id, code| {
            Item::Msg(DaemonMsg::Response(Response {
                id,
                reply: Reply::Err(zookeepr_proto::error::ErrorBody::new(code, "no")),
            }))
        };
        // A bare repository or `.git` directory is refused, never added as a folder.
        assert!(c.add_project("/srv/app.git"));
        let (id, _) = last_add(&rx);
        let bare = Item::Msg(DaemonMsg::Response(Response {
            id,
            reply: Reply::Err(
                zookeepr_proto::error::ErrorBody::new(ErrorCode::NotARepo, "bare")
                    .with_detail(zookeepr_proto::error::NO_WORK_TREE),
            ),
        }));
        assert_eq!(
            c.on_item(link, bare, 5),
            [Update::ProjectAddFailed {
                path: "/srv/app.git".into(),
                message: "bare".into()
            }]
        );
        assert!(sent(&rx).is_empty(), "no folder retry");

        assert!(c.add_project("/srv/notes"));
        let (id, p) = last_add(&rx);
        assert_eq!(p, json!({"path": "/srv/notes", "folder": false}));
        assert!(c.on_item(link, refuse(id, ErrorCode::NotARepo), 5).is_empty());
        let (id, p) = last_add(&rx);
        assert_eq!(p, json!({"path": "/srv/notes", "folder": true}));
        assert_eq!(
            c.on_item(link, refuse(id, ErrorCode::NotARepo), 5),
            [Update::ProjectAddFailed {
                path: "/srv/notes".into(),
                message: "no".into()
            }]
        );

        let core = zookeepr_proto::msg::CoreEvent {
            safe_mode: false,
            resuming: Vec::new(),
            persistence: Persistence::Degraded,
            warnings: Vec::new(),
        };
        c.on_item(link, event(EventBody::Core(core)), 6);
        assert_eq!(c.state.banner(6, "Linux").map(|b| b.key()), Some("degraded"));
        let activate = event(EventBody::AppActivate(Activate::default()));
        assert_eq!(c.on_item(link, activate, 7), [Update::Activate(Activate::default())]);
    }

    /// M1.U14: closing a running tab reads the terminals again; the answer carries the program in front.
    #[test]
    fn close_check_refreshes_the_foreground_program() {
        let (mut c, rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        c.on_item(link, ok(3, json!({"seq": 0})), 2);
        c.on_item(link, ok(4, json!([info("t_1")])), 2);
        assert_eq!(c.terminals[0].foreground, None);
        sent(&rx);
        assert!(c.check_close("t_1"));
        let requests = methods(&sent(&rx));
        assert_eq!(
            requests.iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>(),
            [TERMINAL_LIST]
        );
        let mut busy = info("t_1");
        busy["foreground"] = json!("sleep");
        let updates = c.on_item(link, ok(requests[0].0, json!([busy])), 3);
        assert_eq!(updates, [Update::Terminals, Update::CloseChecked("t_1".into())]);
        assert_eq!(c.terminals[0].foreground.as_deref(), Some("sleep"));
    }

    #[test]
    fn app_view_is_pushed_once_per_change() {
        let (mut c, rx, link) = conn();
        c.on_item(link, welcome(Persistence::Durable), 1);
        sent(&rx);
        let view = EnvView {
            visible: true,
            focused: true,
            selected_project: None,
            visible_terminal: Some("t_1".into()),
        };
        c.push_view(view.clone());
        c.push_view(view);
        let frames = sent(&rx);
        assert_eq!(
            methods(&frames).iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>(),
            [APP_VIEW]
        );
        let Ok(ClientMsg::Request(req)) = decode_client_msg(frames[0].payload()) else {
            panic!()
        };
        assert_eq!(
            req.p,
            json!({"visible": true, "focused": true, "visible_terminal": "t_1"})
        );
    }

    #[test]
    fn data_frames_carry_one_logical_input() {
        let (tx, rx) = mpsc::channel();
        let wire = Wire::new(tx);
        wire.data(5, b"\x1b[200~a\nb\x1b[201~");
        wire.credit(5, 10);
        let frames = sent(&rx);
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0].parse_payload().unwrap(),
            Payload::Data(b"\x1b[200~a\nb\x1b[201~")
        );
        assert_eq!(frames[1].parse_payload().unwrap(), Payload::Credit(10));
    }
}
