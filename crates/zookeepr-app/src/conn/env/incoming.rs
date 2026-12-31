//! The incoming side of one environment's link: link items and their end, replies to the pending requests, the
//! `op.done` of long operations, and the event stream folded into the cached terminals, projects and worktrees.

use serde_json::{Value, json};
use zookeepr_proto::agent::AgentSpawned;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::ErrorsList;
use zookeepr_proto::handshake::{PROTO, Persistence};
use zookeepr_proto::json::Json as _;
use zookeepr_proto::mgmt::{CORE_RESTART, CoreStatus};
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::{
    CoreEvent, DaemonMsg, EventBody, RecordKind, Reply, TERMINAL_ATTACH, TERMINAL_LIST, TerminalInfo, TerminalText,
};
use zookeepr_proto::terminal::{Detached, Located, TerminalFilePut};
use zookeepr_proto::usage::RefreshResult;
use zookeepr_proto::workspace::{PROJECT_LIST, WORKTREE_HIDE, WORKTREE_LIST};
use zookeepr_proto::worktree::{Branches, WORKTREE_BRANCHES, WorktreeCreated, WorktreeRemoved};

use super::features;
use super::files;
use super::refusal::{log_refusal, refused};
use super::{EnvConn, Item, Listing, Pending, SetUp, StreamFrame, TAB_UPDATE_IDS, Update};
use crate::vm::close::StopResult;
use crate::vm::network_login;
use crate::vm::palette::completion_answer;
use crate::vm::server::End;
use crate::vm::tabs::Harness;
use crate::vm::tabs::Peek;
use crate::vm::upgrade::{Upgrade, Welcomed};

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
            Item::New => {
                self.set_up.asks = true;
                vec![Update::Phase]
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
                self.set_up = SetUp::default();
                Vec::new()
            }
            // Dropping the link closes the bridge's stdin, which ends it; its late `Ended` is stale. A `welcome` queued
            // before the deadline item cleared the deadline: nothing ends.
            Item::NoWelcome if self.state.timed_out(now) => self.end_link(now),
            Item::NoWelcome => Vec::new(),
        }
    }

    /// The reply to attach `request` of `terminal` came: whether it is the tab's latest attach (which is then no
    /// longer awaited) rather than one superseded by a later attach.
    pub(super) fn attach_answered(&mut self, terminal: &str, request: u64) -> bool {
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
                self.welcome_features(&welcome.features);
                self.moving = false;
                let network = welcome.warnings.iter().any(|w| w == network_login::CODE);
                let windows_server = self.on_server() && welcome.env.uid.is_none();
                let (upgrade, next) = if network_login::is_others(network, windows_server) {
                    Upgrade::others_welcome()
                } else if self.on_server() {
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
                    self.on_reply(response.id, pending, reply, now)
                }
                (None, reply) if response.id >= TAB_UPDATE_IDS => self.tab_answered(response.id, &reply),
                (None, _) => Vec::new(),
            },
            DaemonMsg::Event(event) => self.on_event(event.body, now),
        }
    }

    /// The answer `reply` to request `id`.
    fn on_reply(&mut self, id: u64, pending: Pending, reply: Reply, now: u64) -> Vec<Update> {
        let value = match reply {
            Reply::Ok(value) => value,
            Reply::Op(_) => return Vec::new(),
            Reply::Err(err) => {
                log_refusal(&pending, &err);
                return self.failed(id, pending, err);
            }
        };
        match pending {
            Pending::Subscribe => {
                let mut updates = vec![Update::Subscribed, Update::Phase];
                if let Some(core) = value.get("core").and_then(|c| CoreEvent::from_json(c.clone()).ok()) {
                    // The list that follows is the first one: nothing to read again.
                    self.apply_core(&core, false);
                    updates.extend(self.sessions_told(&core.updates));
                    updates.extend(self.clones_found(core.clones));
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
                let updates = self.set_terminals(value, now);
                self.mark_resuming();
                updates
            }
            Pending::CoreStatus => {
                if matches!(self.listing, Listing::Asked(from) if id >= from) {
                    self.listing = Listing::Whole;
                }
                if let (Ok(status), Some(welcome)) = (CoreStatus::from_json(value), self.welcome.as_mut()) {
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
                let mut updates = self.set_terminals(value, now);
                updates.push(Update::RemovalChecked(removal));
                updates
            }
            Pending::Hide { hidden, name } => match self.read::<Worktree>(value) {
                Ok(worktree) => {
                    let id = worktree.id.as_str().to_owned();
                    self.upsert_worktree(worktree);
                    let told = if hidden {
                        self.off_list(id, name)
                    } else {
                        Some(Update::WorktreeShown(id))
                    };
                    [Update::Projects].into_iter().chain(told).collect()
                }
                Err(err) => {
                    tracing::error!(%err, "answer to {WORKTREE_HIDE}");
                    Vec::new()
                }
            },
            Pending::Detached => {
                self.detached = self.read::<Detached>(value).ok().map(|told| told.programs);
                Vec::new()
            }
            Pending::QuitCheck => {
                let mut updates = self.set_terminals(value, now);
                updates.push(Update::QuitChecked);
                updates
            }
            Pending::Peek(terminal) => {
                let read = self.read::<TerminalText>(value).ok();
                read.map(|read| Update::Peeked(Peek::new(&terminal, &read.text)))
                    .into_iter()
                    .collect()
            }
            Pending::CloseCheck(terminal) => {
                let mut updates = self.set_terminals(value, now);
                updates.push(Update::CloseChecked(terminal));
                updates
            }
            Pending::OthersCheck(beside) => {
                let mut updates = self.set_terminals(value, now);
                updates.push(Update::OthersChecked(beside));
                updates
            }
            Pending::UsageRefresh => {
                self.usage.answered(RefreshResult::from_json(value).ok());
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
            Pending::Files(ask) => vec![files::answered(ask, Ok(value))],
            Pending::Locate { terminal, names } => vec![Update::Located {
                terminal,
                names,
                file: serde_json::from_value::<Located>(value).unwrap_or_default().file,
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
                if let Some(listed) = self.read_worktrees(value) {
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
                    self.upsert_terminal(info, now);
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
                    self.upsert_terminal(spawned.terminal, now);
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
            Pending::ProjectAdd { .. } | Pending::Clone(_) => self.project_added(value),
            Pending::ClonePlan(question) => vec![self.clone_planned(question, Ok(value))],
            Pending::CloneEnd(_, asked) => self.clone_end(asked, Ok(value)),
            Pending::Branches { project } => match Branches::from_json(value) {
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
            Pending::StopReady => self.send_stop(),
            Pending::Stop => vec![Update::Stopped(StopResult::Stopped)],
            Pending::RestartHere => Vec::new(),
            Pending::Linger => self.lingers(Ok(value)),
            Pending::ClosedTabs => self.closed_listed(value),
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
            Pending::WorktreeRemove(request) => match WorktreeRemoved::from_json(value) {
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
                let errors = ErrorsList::from_json(value).unwrap_or_default().errors;
                vec![Update::Errors(errors)]
            }
            Pending::ProjectRemove { id, name } | Pending::GroupRemove { id, name } => self.removed(id, name),
            Pending::UndoRemove { .. } | Pending::Close { .. } | Pending::AgentRestart { .. } | Pending::Fire(_) => {
                Vec::new()
            }
        }
    }

    /// `op.done`: the end of a long operation this connection started, unless its reply came first.
    fn on_op_done(&mut self, done: zookeepr_proto::msg::OpDone, now: u64) -> Vec<Update> {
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
        self.on_reply(id, pending, reply, now)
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
                Some(info) => self.upsert_terminal(info, now),
                None => Vec::new(),
            },
            EventBody::Remove {
                kind: RecordKind::Terminal,
                id,
            } => {
                self.terminals.retain(|t| t.id.as_str() != id);
                self.pace.forget(&id);
                self.commands.forget(&id);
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
            EventBody::Status { terminal, status } => self.status_told(&terminal, status, now),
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
                updates.extend(self.clones_told(core.clones));
                updates
            }
            EventBody::AppActivate(target) => vec![Update::Activate(target)],
            EventBody::FocusRequested(target) => vec![Update::FocusRequested(target)],
            EventBody::AppAsked(asked) => self.app_asked(asked),
            EventBody::Notify(notify) => vec![Update::Notify(notify)],
            EventBody::Attention(attention) => vec![Update::Attention(attention)],
            EventBody::CommandEnded(ended) => vec![Update::CommandEnded(ended)],
            EventBody::Clipboard(write) => vec![Update::Clipboard(write.text)],
            EventBody::CoreStopped { removed } => self.stopped_elsewhere(removed),
            EventBody::OpDone(done) => self.on_op_done(done, now),
            EventBody::Errors(changed) => {
                self.read_errors();
                if changed.cleared {
                    vec![Update::ErrorsCleared]
                } else {
                    Vec::new()
                }
            }
            EventBody::TakenOff(taken) => {
                let by = self.terminals.iter().find(|t| Some(&t.id) == taken.by.as_ref());
                let by = by.map(|t| t.title.clone());
                vec![Update::TakenOff { taken, by }]
            }
            EventBody::Notes { worktree } => vec![Update::Comments(worktree.as_str().to_owned())],
            EventBody::UsageChanged { readings, .. } if self.set_usage(readings.clone()) => vec![Update::Usage],
            _ => Vec::new(),
        }
    }
}
