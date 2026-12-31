//! What a request comes to that its core refused or could not do, and what every request comes to whose link ended before the
//! answer: the same. Whatever the user asked for says what became of it; only what the app asks on its own stays silent.

use std::collections::HashSet;

use zookeepr_proto::agent::AGENT_RESTART;
use zookeepr_proto::closed::TERMINAL_CLOSED;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STOP};
use zookeepr_proto::msg::{CORE_RESUME_ALL, TERMINAL_ATTACH, TERMINAL_CLOSE};
use zookeepr_proto::usage::USAGE_REFRESH;

use super::features;
use super::refusal::{could_not, is_waited_for, refused};
use super::{EnvConn, Listing, Pending, Update, clones, files};
use crate::vm::close::{Action, StopResult};
use crate::vm::conn_state::LINK_ENDED;
use crate::vm::server_state::Linger;
use crate::vm::upgrade::Upgrade;

impl EnvConn {
    /// The current link is over: every stream and request with it.
    pub(super) fn end_link(&mut self, now: u64) -> Vec<Update> {
        // The next link asks how these ended.
        let running: HashSet<u64> = self.ops.values().copied().collect();
        self.clones_lost();
        self.watchdog = None;
        self.link = None;
        self.answered = false;
        self.terminals_listed = false;
        self.reads_programs = false;
        self.tab_move = None;
        self.welcome = None;
        self.refused_build = None;
        self.setup = None;
        self.listing = Listing::Early;
        self.upgrade = Upgrade::Current;
        self.held_view = None;
        self.link_build = None;
        self.installing = None;
        self.set_up.asks = false;
        self.linger = Linger::Untold;
        let mut pending: Vec<(u64, Pending)> = self.pending.drain().collect();
        pending.sort_by_key(|(id, _)| *id);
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
        for (id, pending) in pending {
            updates.extend(match pending {
                Pending::StopReady => vec![Update::Stopped(StopResult::Unconfirmed)],
                Pending::Stop => vec![Update::Stopped(StopResult::Unreachable)],
                Pending::QuitCheck => vec![Update::QuitChecked],
                Pending::Setup(call) => vec![Update::Setup {
                    call,
                    result: Err(LINK_ENDED.to_owned()),
                    void: false,
                }],
                Pending::Clone(_) if running.contains(&id) => Vec::new(),
                Pending::CloneEnd(op, asked) => {
                    self.clone_untold(op, asked);
                    Vec::new()
                }
                pending if is_waited_for(&pending) => {
                    self.failed(id, pending, ErrorBody::new(ErrorCode::Internal, LINK_ENDED))
                }
                _ => Vec::new(),
            });
        }
        updates
    }

    /// Request `id` came to nothing: why.
    pub(super) fn failed(&mut self, id: u64, pending: Pending, err: ErrorBody) -> Vec<Update> {
        match pending {
            Pending::RestartIfIdle => self.guarded_answer(Err(&err)),
            // The guard's refusal names the way past it; a core that is stopping is `busy` without one.
            Pending::Close { terminal } if err.code == ErrorCode::Busy && err.hint.is_some() => {
                vec![Update::CloseRefused(terminal)]
            }
            Pending::AgentRestart { terminal } if err.code == ErrorCode::Busy && err.hint.is_some() => {
                vec![Update::RestartRefused(terminal, err.message)]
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
            Pending::ClonePlan(question) => vec![self.clone_planned(question, Err(err))],
            Pending::Clone(asked) => clones::failed(asked, err).into_iter().collect(),
            Pending::CloneEnd(_, asked) => self.clone_end(asked, Err(err)),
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
            Pending::StopReady | Pending::Stop => vec![Update::Stopped(StopResult::Failed(err.message))],
            Pending::RestartHere => {
                self.moving = false;
                refused(CORE_STOP, &err).into_iter().collect()
            }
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
            Pending::UndoRemove { name } => vec![Update::UndoFailed {
                name,
                message: err.message,
            }],
            Pending::ProjectRemove { name, .. } | Pending::GroupRemove { name, .. } => {
                vec![Update::ProjectRemoveFailed {
                    name,
                    message: err.message,
                }]
            }
            Pending::Harness(call) => self.harness_answer(call, Err(err.message)),
            Pending::Setup(call) => self.setup_answered(id, call, Err(err.message)),
            Pending::PutFile { terminal } => {
                let result = Err(features::not_put(err));
                vec![Update::FilePut { terminal, result }]
            }
            Pending::PutPart { terminal } => {
                let result = Err(features::not_put(err));
                vec![Update::PartPut { terminal, result }]
            }
            Pending::Picture { key } => vec![Update::Picture { key, part: None }],
            Pending::Files(ask) => vec![files::answered(ask, Err(err))],
            Pending::Locate { terminal, names } => vec![Update::Located {
                terminal,
                names,
                file: None,
            }],
            Pending::UsageRefresh => {
                self.usage.answered(None);
                let mut updates = vec![Update::Usage];
                updates.extend(refused(USAGE_REFRESH, &err));
                updates
            }
            // The project list waited for this one: the tree shows the projects without their worktrees.
            Pending::WorktreeList { project: None } => vec![Update::Projects],
            // Nobody knows what runs there, so nothing is stopped.
            Pending::CloseCheck(_) | Pending::Close { .. } => refused(TERMINAL_CLOSE, &err),
            Pending::OthersCheck(_) => could_not("close the other tabs", &err),
            Pending::RemovalCheck(Action::RemoveWorktree(request)) => vec![Update::WorktreeRemoveFailed {
                request,
                code: err.code,
                message: err.message,
            }],
            Pending::RemovalCheck(Action::HideWorktree(request)) => vec![Update::WorktreeHideFailed {
                name: request.name,
                code: err.code,
                message: err.message,
            }],
            Pending::AgentRestart { .. } => refused(AGENT_RESTART, &err),
            Pending::ClosedTabs => refused(TERMINAL_CLOSED, &err),
            Pending::ResumeAll => refused(CORE_RESUME_ALL, &err),
            Pending::Linger => self.lingers(Err(&err)),
            Pending::Fire(CORE_RESTART) => self.restart_refused(&err),
            Pending::Fire(method) => refused(method, &err),
            _ => Vec::new(),
        }
    }
}
