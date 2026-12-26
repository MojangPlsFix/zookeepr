//! The incoming side of one environment's link: link items and their end, replies to the pending requests, the
//! `op.done` of long operations, and the event stream folded into the cached terminals, projects and worktrees.

use serde_json::{Value, json};
use zookeepr_proto::agent::AgentSpawned;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::ErrorsList;
use zookeepr_proto::handshake::{PROTO, Persistence};
use zookeepr_proto::mgmt::{CORE_RESTART, CoreStatus};
use zookeepr_proto::model::{ProjectView, TermState, Worktree};
use zookeepr_proto::msg::{
    CORE_RESUME_ALL, CoreEvent, DaemonMsg, EventBody, RecordKind, Reply, TERMINAL_ATTACH, TERMINAL_CLOSE,
    TERMINAL_LIST, TerminalInfo,
};
use zookeepr_proto::terminal::TerminalFilePut;
use zookeepr_proto::usage::USAGE_REFRESH;
use zookeepr_proto::workspace::{PROJECT_LIST, WORKTREE_HIDE, WORKTREE_LIST, WorktreeList};
use zookeepr_proto::worktree::{WORKTREE_BRANCHES, WorktreeCreated, WorktreeRemoved};

use super::features;
use super::refusal::{log_refusal, refused};
use super::{EnvConn, Item, Pending, StreamFrame, TAB_UPDATE_IDS, Update, params};
use crate::vm::close::StopResult;
use crate::vm::palette::completion_answer;
use crate::vm::server::End;
use crate::vm::server_state::Linger;
use crate::vm::status_pace::Offer;
use crate::vm::tabs::Harness;
use crate::vm::upgrade::{Upgrade, Welcomed};

/// Why a request has no answer: its link is gone.
const LINK_ENDED: &str = "the connection ended";
/// Why a tab that was attached shows nothing.
const NO_STREAM: &str = "the core opened no stream";

impl EnvConn {
    /// One item from the reader thread at `now`.
    pub fn on_item(&mut self, link_no: u64, item: Item, now: u64) -> Vec<Update> {
        if link_no != self.link_no || self.link.is_none() {
            return Vec::new();
        }
        match item {
            Item::Msg(msg) => self.on_msg(msg, now),
            Item::BadEvent { ev, why } => {
                self.skipped.note(&format!("`{ev}` event"), &why);
                Vec::new()
            }
            Item::Stream { stream, frame } => {
                let Some(terminal) = self.streams.get(&stream).cloned() else {
                    return Vec::new();
                };
                if let StreamFrame::Close(reason) = frame {
                    self.streams.remove(&stream);
                    self.stream_closed(&terminal, reason.as_ref());
                    return vec![Update::Closed { terminal, reason }];
                }
                vec![Update::Stream { terminal, frame }]
            }
            Item::Installing(percent) => {
                self.installing = Some(percent);
                vec![Update::Phase]
            }
            Item::Why(end) => {
                self.state.ended_by(end);
                Vec::new()
            }
            Item::Ended(_) => self.end_link(now),
            Item::Build(build) => {
                self.link_build = Some(build);
                self.installing = None;
                Vec::new()
            }
            // Dropping the link closes the bridge's stdin, which ends it; its late `Ended` is stale. A `welcome` queued
            // before the deadline item cleared the deadline: nothing ends.
            Item::NoWelcome if self.state.timed_out(now) => self.end_link(now),
            Item::NoWelcome => Vec::new(),
        }
    }

    /// The current link is over: every stream and request with it.
    pub(super) fn end_link(&mut self, now: u64) -> Vec<Update> {
        let unanswered: Vec<Update> = self
            .pending
            .values()
            .filter_map(|p| match p {
                Pending::Stop => Some(Update::Stopped(StopResult::Unreachable)),
                Pending::QuitCheck => Some(Update::QuitChecked),
                Pending::PutFile { terminal } => Some(Update::FilePut {
                    terminal: terminal.clone(),
                    result: Err(LINK_ENDED.to_owned()),
                }),
                Pending::PutPart { terminal } => Some(Update::PartPut {
                    terminal: terminal.clone(),
                    result: Err(LINK_ENDED.to_owned()),
                }),
                // The new-worktree step holds a Create until this answer.
                Pending::Branches { project } => Some(Update::BranchesFailed {
                    project: project.clone(),
                    message: LINK_ENDED.to_owned(),
                }),
                Pending::Setup(call) => Some(Update::Setup {
                    call: call.clone(),
                    result: Err(LINK_ENDED.to_owned()),
                    void: false,
                }),
                _ => None,
            })
            .collect();
        self.watchdog = None;
        self.link = None;
        self.answered = false;
        self.terminals_listed = false;
        self.tab_move = None;
        self.welcome = None;
        self.refused_build = None;
        self.setup = None;
        self.upgrade = Upgrade::Current;
        self.held_view = None;
        self.link_build = None;
        self.installing = None;
        self.linger = Linger::Untold;
        self.pending.clear();
        self.ops.clear();
        self.streams.clear();
        self.attaching.clear();
        self.versions.lost();
        self.state.lost(now);
        let mut updates = vec![
            Update::Lost {
                freed: self.plan.lost(),
            },
            Update::Phase,
        ];
        updates.extend(unanswered);
        updates
    }

    /// The reply to attach `request` of `terminal` came: whether it is the tab's latest attach (which is then no
    /// longer awaited) rather than one superseded by a later attach.
    fn attach_answered(&mut self, terminal: &str, request: u64) -> bool {
        let current = self.attaching.get(terminal) == Some(&request);
        if current {
            self.attaching.remove(terminal);
        }
        current
    }

    fn on_msg(&mut self, msg: DaemonMsg, now: u64) -> Vec<Update> {
        match msg {
            DaemonMsg::Welcome(welcome) => {
                self.watchdog = None;
                self.answered = true;
                self.state.welcomed(welcome.persistence != Persistence::Durable);
                self.state.set_warnings(&welcome.warnings);
                self.state.set_safe_mode(welcome.safe_mode);
                self.state.set_features(&welcome.features);
                let (upgrade, next) = if self.on_server() {
                    Upgrade::server_welcome(&welcome.build, self.link_build.as_deref())
                } else {
                    Upgrade::welcome(&welcome.build, self.link_build.as_deref())
                };
                self.upgrade = upgrade;
                Harness::describe(&welcome.harness_descriptors);
                self.lead_to(&welcome);
                self.welcome = Some(*welcome);
                match next {
                    Welcomed::Connect => self.connect_sequence(),
                    // Update pending (D11): the core decides, atomically, whether it can restart silently.
                    Welcomed::RestartIfIdle => {
                        self.request(CORE_RESTART, json!({ "if_idle": true }), Pending::RestartIfIdle);
                    }
                }
                vec![Update::Phase]
            }
            DaemonMsg::Refused(refused) if self.on_server() && refused.have > PROTO => {
                // Nothing here may restart it into this app's older build.
                self.state.ended_by(End::NewerCore);
                self.end_link(now)
            }
            DaemonMsg::Refused(refused) => {
                self.watchdog = None;
                self.answered = true;
                self.upgrade = Upgrade::Mismatch;
                self.refused_build = Some(refused.build);
                self.state.set_features(&refused.features);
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
                    self.on_reply(response.id, pending, reply)
                }
                (None, reply) if response.id >= TAB_UPDATE_IDS => self.tab_answered(response.id, &reply),
                (None, _) => Vec::new(),
            },
            DaemonMsg::Event(event) => self.on_event(event.body, now),
        }
    }

    /// The answer `reply` to request `id`.
    fn on_reply(&mut self, id: u64, pending: Pending, reply: Reply) -> Vec<Update> {
        let value = match reply {
            Reply::Ok(value) => value,
            Reply::Op(_) => return Vec::new(),
            Reply::Err(err) => {
                log_refusal(&pending, &err);
                return match pending {
                    Pending::RestartIfIdle => self.guarded_answer(Err(&err)),
                    // The guard's refusal names the way past it; a core that is stopping is `busy` without one.
                    Pending::Close { terminal } if err.code == ErrorCode::Busy && err.hint.is_some() => {
                        vec![Update::CloseRefused(terminal)]
                    }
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
                    Pending::Attach { terminal, request } => {
                        if !self.attach_answered(&terminal, request) {
                            // A later attach of the tab is on its way: its reply decides.
                            return Vec::new();
                        }
                        self.plan.forget(&terminal);
                        if err.code == ErrorCode::TerminalNotFound {
                            // Nothing runs in the tab: its own bar says so, or it attaches again once its terminal is back.
                            return Vec::new();
                        }
                        refused(TERMINAL_ATTACH, &err)
                    }
                    Pending::Stop => vec![Update::Stopped(StopResult::Failed(err.message))],
                    Pending::QuitCheck => vec![Update::QuitChecked],
                    Pending::TerminalNew { request } | Pending::AgentSpawn { request } => {
                        vec![Update::TerminalNewFailed {
                            request,
                            message: err.message,
                        }]
                    }
                    Pending::WorktreeCreate { branch } => vec![Update::WorktreeCreateFailed {
                        branch,
                        message: err.message,
                    }],
                    Pending::WorktreeRemove(request) => vec![Update::WorktreeRemoveFailed {
                        request,
                        code: err.code,
                        message: err.message,
                    }],
                    Pending::Hide { name, .. } => vec![Update::WorktreeHideFailed {
                        name,
                        code: err.code,
                        message: err.message,
                    }],
                    Pending::ProjectRemove { name } => vec![Update::ProjectRemoveFailed {
                        name,
                        message: err.message,
                    }],
                    Pending::Harness(call) => self.harness_answer(call, Err(err.message)),
                    Pending::Setup(call) => self.setup_answered(id, call, Err(err.message)),
                    Pending::PutFile { terminal } => vec![Update::FilePut {
                        terminal,
                        result: Err(err.message),
                    }],
                    Pending::PutPart { terminal } => vec![Update::PartPut {
                        terminal,
                        result: Err(err.message),
                    }],
                    Pending::Picture { key } => vec![Update::Picture { key, part: None }],
                    Pending::UsageRefresh => {
                        self.usage.answered(None);
                        let mut updates = vec![Update::Usage];
                        updates.extend(refused(USAGE_REFRESH, &err));
                        updates
                    }
                    // The project list waited for this one: the tree shows the projects without their worktrees.
                    Pending::WorktreeList { project: None } => vec![Update::Projects],
                    Pending::Close { .. } => refused(TERMINAL_CLOSE, &err),
                    Pending::ResumeAll => refused(CORE_RESUME_ALL, &err),
                    Pending::Linger => self.lingers(Err(&err)),
                    Pending::Fire(CORE_RESTART) => self.restart_refused(&err),
                    Pending::Fire(method) => refused(method, &err),
                    _ => Vec::new(),
                };
            }
        };
        match pending {
            Pending::Subscribe => {
                let mut updates = vec![Update::Subscribed, Update::Phase];
                if let Some(core) = value
                    .get("core")
                    .and_then(|c| serde_json::from_value::<CoreEvent>(c.clone()).ok())
                {
                    // The list that follows is the first one: nothing to read again.
                    self.apply_core(&core, false);
                    updates.extend(self.sessions_told(&core.updates));
                } else if let Some(degraded) = value.pointer("/core/persistence").and_then(Value::as_str) {
                    self.state.set_degraded(degraded != "durable");
                }
                self.request(TERMINAL_LIST, json!({}), Pending::TerminalList);
                self.request(PROJECT_LIST, json!({}), Pending::ProjectList);
                self.read_errors();
                // The cached readings (AC-USE-21): absent from an older core, which has none to show.
                if value.get("usage").is_some_and(|usage| self.set_usage(usage.clone())) {
                    updates.push(Update::Usage);
                }
                updates
            }
            Pending::RestartIfIdle => self.guarded_answer(Ok(())),
            Pending::TerminalList => {
                self.set_terminals(value);
                self.mark_resuming();
                vec![Update::Terminals]
            }
            Pending::CoreStatus => {
                if let (Ok(status), Some(welcome)) =
                    (serde_json::from_value::<CoreStatus>(value), self.welcome.as_mut())
                {
                    Harness::describe(&status.harness_descriptors);
                    // Not its `safe_mode`: a `core` event newer than this reply may have come first.
                    welcome.harnesses = status.harnesses;
                }
                vec![Update::Harnesses, Update::Phase]
            }
            Pending::ResumeAll => {
                self.request(TERMINAL_LIST, json!({}), Pending::TerminalList);
                vec![Update::Phase]
            }
            Pending::RemovalCheck(removal) => {
                self.set_terminals(value);
                vec![Update::Terminals, Update::RemovalChecked(removal)]
            }
            Pending::Hide { hidden, .. } => match self.read::<Worktree>(value) {
                Ok(worktree) => {
                    let id = worktree.id.as_str().to_owned();
                    self.upsert_worktree(worktree);
                    let shown = (!hidden).then_some(Update::WorktreeShown(id));
                    [Update::Projects].into_iter().chain(shown).collect()
                }
                Err(err) => {
                    tracing::error!(%err, "answer to {WORKTREE_HIDE}");
                    Vec::new()
                }
            },
            Pending::QuitCheck => {
                self.set_terminals(value);
                vec![Update::Terminals, Update::QuitChecked]
            }
            Pending::CloseCheck { terminal } => {
                self.set_terminals(value);
                vec![Update::Terminals, Update::CloseChecked(terminal)]
            }
            Pending::UsageRefresh => {
                self.usage.answered(serde_json::from_value(value).ok());
                vec![Update::Usage]
            }
            Pending::PutFile { terminal } => {
                let put = serde_json::from_value::<TerminalFilePut>(value);
                vec![Update::FilePut {
                    terminal,
                    result: put.map(|put| put.path).map_err(|err| err.to_string()),
                }]
            }
            Pending::PutPart { terminal } => vec![features::part_put(terminal, value)],
            Pending::Picture { key } => vec![Update::Picture {
                key,
                part: serde_json::from_value(value).ok(),
            }],
            // The tree follows once the worktrees are listed too: projects without their worktrees have no current
            // worktree, so the strip would drop every tab (and the visible one) until the worktree list arrives.
            Pending::ProjectList => {
                if let Some(projects) = self.records("project", value) {
                    self.projects = projects;
                    self.projects.sort_by_key(|p| p.project.order);
                }
                self.request(WORKTREE_LIST, json!({}), Pending::WorktreeList { project: None });
                Vec::new()
            }
            Pending::WorktreeList { project } => {
                if let Some(listed) = self.records::<Worktree>("worktree", value) {
                    match project {
                        Some(id) => {
                            self.worktrees.retain(|w| w.project.as_str() != id);
                            self.worktrees.extend(listed);
                        }
                        None => self.worktrees = listed,
                    }
                }
                self.sort_worktrees();
                vec![Update::Projects]
            }
            Pending::TerminalNew { request } => match self.read::<TerminalInfo>(value) {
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
            Pending::AgentSpawn { request } => match self.read::<AgentSpawned>(value) {
                Ok(spawned) => {
                    let terminal = spawned.terminal.id.as_str().to_owned();
                    self.upsert_terminal(spawned.terminal);
                    vec![Update::Terminals, Update::TerminalCreated { request, terminal }]
                }
                Err(err) => vec![Update::TerminalNewFailed {
                    request,
                    message: err.to_string(),
                }],
            },
            Pending::Attach { terminal, request } => {
                let current = self.attach_answered(&terminal, request);
                let Some(stream) = value.get("stream").and_then(Value::as_u64) else {
                    tracing::error!("the answer to terminal.attach names no stream");
                    return refused(TERMINAL_ATTACH, &ErrorBody::new(ErrorCode::Internal, NO_STREAM));
                };
                let stream = u32::try_from(stream).unwrap_or(0);
                if !current || !self.plan.is_attached(&terminal) {
                    // Detached before the attach completed, or attached again since (that attach's own stream
                    // feeds the mirror): two streams must never feed one mirror.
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
                if let Some(view) = self.record::<ProjectView>("project", value) {
                    let id = view.project.id.as_str().to_owned();
                    let project = Some(id.clone());
                    let refresh = false;
                    let list = params(WorktreeList {
                        project: project.clone(),
                        refresh,
                    });
                    self.request(WORKTREE_LIST, list, Pending::WorktreeList { project });
                    updates.push(Update::ProjectAdded(id));
                    updates.extend(crate::vm::drvfs::warning(&view.env, &view.project).map(Update::ProjectNotice));
                    self.upsert_project(view);
                }
                updates
            }
            Pending::Branches { project } => match serde_json::from_value(value) {
                Ok(branches) => vec![Update::Branches { project, branches }],
                Err(err) => {
                    tracing::error!(%err, "the answer to {WORKTREE_BRANCHES} cannot be read");
                    Vec::new()
                }
            },
            Pending::FsComplete { typed, routed } => {
                let answers: Vec<String> = serde_json::from_value(value).unwrap_or_default();
                let paths = answers.iter().map(|a| completion_answer(&typed, &routed, a)).collect();
                vec![Update::Completed { prefix: typed, paths }]
            }
            Pending::Stop => vec![Update::Stopped(StopResult::Stopped)],
            Pending::Linger => self.lingers(Ok(value)),
            Pending::WorktreeCreate { branch } => match self.read::<WorktreeCreated>(value) {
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
            Pending::Harness(call) => self.harness_answer(call, Ok(value)),
            Pending::Setup(call) => self.setup_answered(id, call, Ok(value)),
            Pending::Errors => {
                let errors = serde_json::from_value::<ErrorsList>(value).unwrap_or_default().errors;
                vec![Update::Errors(errors)]
            }
            Pending::ProjectRemove { .. } | Pending::Close { .. } | Pending::Fire(_) => Vec::new(),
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
        self.on_reply(id, pending, reply)
    }

    /// Lists `info`: nothing to tell for a record that arrives equal. A terminal that was not running and now is, under
    /// the same id (a retried or resumed program), is relaunched: the daemon dropped the old program's streams, so
    /// nothing is attached to it.
    fn upsert_terminal(&mut self, mut info: TerminalInfo) -> Vec<Update> {
        // The record is whole and newer than any status held for it.
        self.pace.forget(info.id.as_str());
        let mut updates = vec![Update::Terminals];
        let known = self.terminals.iter_mut().find(|t| t.id == info.id);
        // An event does not tell the program in front: what the last list said of it holds until the next one.
        if let Some(slot) = known.as_ref().filter(|slot| slot.running && info.running) {
            info.foreground = info.foreground.or_else(|| slot.foreground.clone());
            info.resumable |= slot.resumable;
        }
        match known {
            Some(slot) if *slot == info => return Vec::new(),
            Some(slot) => {
                if !slot.running && info.running {
                    updates.push(Update::Relaunched(info.id.as_str().to_owned()));
                }
                *slot = info;
            }
            None => self.terminals.push(info),
        }
        updates
    }

    /// The terminals as the core listed them: nothing held for the old list applies any more.
    pub(super) fn set_terminals(&mut self, list: Value) {
        self.pace.clear();
        if let Some(terminals) = self.records("terminal", list) {
            self.terminals = terminals;
            self.terminals_listed = true;
        }
    }

    /// The readable rows of a readings list; true when they changed.
    fn set_usage(&mut self, readings: Value) -> bool {
        self.records("usage reading", readings)
            .is_some_and(|readings| self.usage.set(readings))
    }

    fn on_event(&mut self, body: EventBody, now: u64) -> Vec<Update> {
        match body {
            EventBody::Upsert {
                kind: RecordKind::Terminal,
                value,
            } => match self.record::<TerminalInfo>("terminal", value) {
                Some(info) => self.upsert_terminal(info),
                None => Vec::new(),
            },
            EventBody::Remove {
                kind: RecordKind::Terminal,
                id,
            } => {
                self.terminals.retain(|t| t.id.as_str() != id);
                self.pace.forget(&id);
                if let Some(stream) = self.stream_of(&id) {
                    self.streams.remove(&stream);
                }
                self.plan.forget(&id);
                vec![Update::Terminals]
            }
            EventBody::Upsert {
                kind: RecordKind::Project,
                value,
            } => {
                let view = self.record::<ProjectView>("project", value);
                view.map_or_else(Vec::new, |view| self.upsert_project(view))
            }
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
            } => {
                let worktree = self.record::<Worktree>("worktree", value);
                let changed = worktree.is_some_and(|worktree| self.upsert_worktree(worktree));
                changed.then_some(Update::Projects).into_iter().collect()
            }
            EventBody::Remove {
                kind: RecordKind::Worktree,
                id,
            } => {
                self.worktrees.retain(|w| w.id.as_str() != id);
                vec![Update::Projects]
            }
            EventBody::Status { terminal, status } => {
                let view = self.skipped.row("status", status);
                // Said before, shown or held.
                if view.is_some() && self.status_now(terminal.as_str()) == view.as_ref() {
                    return Vec::new();
                }
                match (self.terminals.iter_mut().find(|t| t.id == terminal), view) {
                    (Some(info), Some(view)) => match self.pace.offer(terminal.as_str(), now, view) {
                        Offer::Apply(view) => {
                            info.status = Some(view);
                            vec![Update::Terminals]
                        }
                        Offer::Hold { due_ms } => vec![Update::StatusDue(due_ms)],
                        Offer::Held => Vec::new(),
                    },
                    _ => Vec::new(),
                }
            }
            EventBody::Core(core) => {
                let before = self.state.clone();
                let marked = self.apply_core(&core, true);
                let mut updates = Vec::new();
                if self.state != before {
                    updates.push(Update::Phase);
                }
                if marked {
                    updates.push(Update::Terminals);
                }
                updates.extend(self.sessions_told(&core.updates));
                updates
            }
            EventBody::AppActivate(target) => vec![Update::Activate(target)],
            EventBody::FocusRequested(target) => vec![Update::FocusRequested(target)],
            EventBody::AppAsked(asked) => self.app_asked(asked),
            EventBody::Notify(notify) => vec![Update::Notify(notify)],
            EventBody::Attention(attention) => vec![Update::Attention(attention)],
            EventBody::CoreStopped { removed } => self.stopped_elsewhere(removed),
            EventBody::OpDone(done) => self.on_op_done(done),
            EventBody::Errors(changed) => {
                self.read_errors();
                if changed.cleared {
                    vec![Update::ErrorsCleared]
                } else {
                    Vec::new()
                }
            }
            EventBody::UsageChanged { readings, .. } if self.set_usage(readings.clone()) => vec![Update::Usage],
            _ => Vec::new(),
        }
    }

    /// A `core` banner state: persistence, warnings, safe mode and the terminals waiting to resume. When that
    /// set moves, the records are read again (`relist`) (a terminal that left it is running, exited or `stopped`); true
    /// when the cached ones were marked resuming meanwhile.
    fn apply_core(&mut self, core: &CoreEvent, relist: bool) -> bool {
        self.state.set_degraded(core.persistence != Persistence::Durable);
        self.state.set_warnings(&core.warnings);
        self.state.set_safe_mode(core.safe_mode);
        if self.resuming == core.resuming {
            return false;
        }
        self.resuming.clone_from(&core.resuming);
        if relist {
            self.request(TERMINAL_LIST, json!({}), Pending::TerminalList);
        }
        self.mark_resuming()
    }

    /// The terminals the core says wait to resume show their state as `pending` until the list says more.
    fn mark_resuming(&mut self) -> bool {
        let mut marked = false;
        for t in self.terminals.iter_mut().filter(|t| !t.running) {
            if self.resuming.contains(&t.id) && !crate::vm::resume::resuming(t.state.as_ref()) {
                t.state = Some(TermState::Pending);
                marked = true;
            }
        }
        marked
    }
}
