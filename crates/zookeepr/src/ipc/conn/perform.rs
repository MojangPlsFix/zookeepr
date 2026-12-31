//! What a connection's decided [`Action`]s do: the IO behind `core::dispatch`, on the reader thread or, where it waits, on a
//! [`worker`]. The `project.*`, `worktree.*` and `group.*` requests are in [`super::projects`].

use crate::ipc::hub::Focused;
use std::sync::{Arc, PoisonError};
use std::thread;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::Activate;

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::{EventBody, Reply, Response, ResumedAll};
use zookeepr_proto::workspace::PROJECT_LIST;

use super::projects::project;
use super::{CLIENT_STACK, ClientQueue, encode};
use crate::core::dispatch::{
    Action, AskOp, Outbound, ProjectOp, StopKind, TermOp, activate_reply, clock_reply, done, notify_reply, prefs_reply,
    result, snapshot,
};
use crate::core::fs_complete;
use crate::core::list_order::{List, RecordReply};
use crate::ipc::hub::{ClientId, Work};
use crate::ipc::server::Shared;
use crate::ipc::{agent_ops, agent_update, agent_verbs, files_ops, fs_list, term_ops, term_waits};
use crate::term::attach::Outlet;

fn reply(queue: &ClientQueue, response: Response) -> bool {
    encode(&Outbound::Response(response)).is_some_and(|frame| queue.push(frame))
}

/// Queues `response` for client `id`, one with a `record` in the order of the events.
fn answer(shared: &Shared, id: ClientId, queue: &ClientQueue, record: Option<RecordReply>, response: Response) -> bool {
    match record {
        Some(record) => shared.reply_record(id, record, response, None),
        None => reply(queue, response),
    }
}

/// Answers request `request` with what `run` returns, on a [`worker`] thread. The reply goes through the client's
/// queue; the admitted `work` stays pending until just before it.
fn offload(
    (id, request): (ClientId, u64),
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
    work: Option<Work>,
    run: impl FnOnce(&Arc<Shared>) -> Response + Send + 'static,
) -> bool {
    worker((id, request), queue, shared, move |server, theirs| {
        let response = run(server);
        drop(work);
        reply(theirs, response);
    })
}

/// Runs `job`, which answers request `request`, on a worker thread: git and filesystem waits never hold up the
/// reader, so the link's attach streams keep flowing (M2.G5).
fn worker(
    (id, request): (ClientId, u64),
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
    job: impl FnOnce(&Arc<Shared>, &ClientQueue) + Send + 'static,
) -> bool {
    let (theirs, server) = (Arc::clone(queue), Arc::clone(shared));
    let spawned = thread::Builder::new()
        .name(format!("zk-client-{id}-work"))
        .stack_size(CLIENT_STACK)
        .spawn(move || job(&server, &theirs));
    match spawned {
        Ok(_) => true,
        Err(err) => reply(
            queue,
            result::<Value>(
                request,
                Err(ErrorBody::new(
                    ErrorCode::Internal,
                    format!("cannot start a worker: {err}"),
                )),
            ),
        ),
    }
}

/// Performs a decided action, its admitted `work` pending until done; `false` closes the connection.
pub(super) fn perform(
    id: ClientId,
    role: Option<Role>,
    action: Action,
    work: Option<Work>,
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
) -> bool {
    match action {
        Action::Terminal { id: request, op } => terminal((id, request), role, op, work, queue, shared),
        Action::Project {
            id: request,
            op: ProjectOp::List,
        } => shared.hub.reply_list(id, List::Projects, || {
            let listed = project(request, ProjectOp::List, role, shared);
            shared.holds.listed(PROJECT_LIST);
            listed
        }),
        // Git lists first, once; only the model is read again.
        Action::Project {
            id: request,
            op: ProjectOp::WorktreeList(params),
        } => worker((id, request), queue, shared, move |shared, _| {
            shared.git.before_list(
                shared,
                params.project.as_deref(),
                params.refresh,
                role == Some(Role::App),
            );
            shared.hub.reply_list(id, List::Worktrees, || {
                project(request, ProjectOp::WorktreeList(params.clone()), role, shared)
            });
        }),
        Action::Project { id: request, op } if op.blocks() => {
            worker((id, request), queue, shared, move |shared, queue| {
                let record = RecordReply::of(&op);
                let response = project(request, op, role, shared);
                drop(work);
                answer(shared, id, queue, record, response);
            })
        }
        Action::Project { id: request, op } => {
            let record = RecordReply::of(&op);
            answer(shared, id, queue, record, project(request, op, role, shared))
        }
        Action::Long { id: request, op } => shared.git.start_long((id, request), op, work, queue),
        Action::OpResult { id: request, op } => {
            let poll = shared
                .ops
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .poll(&op, shared.clock.wall_ms());
            reply(queue, result(request, poll))
        }
        // A `core.status` here was read under the lock already released: a `core` event published since reaches the
        // client first, so a subscriber takes what those events carry from them, never from this reply. Queuing under
        // that lock would send `welcome` before its role is recorded.
        Action::Send(out) => encode(&out).is_some_and(|frame| queue.push(frame)),
        Action::Prefs { id: request, push } => {
            let taken = shared.take_prefs(id, push);
            shared.recell(id);
            reply(queue, prefs_reply(request, taken))
        }
        Action::View { id: request, view } => {
            // The view first: a completion arriving between the two judges the terminal watched, not unseen.
            let before = shared.hub.set_view(id, view.clone());
            shared.terminals.viewed(before.as_ref(), &view);
            shared.view_changed();
            reply(queue, done(request))
        }
        Action::Activate { id: request, target } => {
            let shown = shared.hub.to_app(&EventBody::AppActivate(target));
            reply(queue, activate_reply(request, shown))
        }
        // Off the reader: the app may connect a server first.
        Action::Ask(request, AskOp::Ask { by, op, wait, caller }) => {
            offload((id, request), queue, shared, work, move |shared| {
                let answer =
                    files_ops::for_the_app(shared, op, &caller).and_then(|op| shared.hub.ask_app(id, by, &op, wait));
                result(request, answer)
            })
        }
        Action::Files(request, op, caller) => offload((id, request), queue, shared, work, move |shared| {
            result(request, files_ops::perform(shared, id, *op, &caller))
        }),
        Action::Ask(request, AskOp::Answer(answer)) => {
            shared.hub.app_answered(id, answer);
            reply(queue, done(request))
        }
        Action::Notify { id: request, notify } => {
            let shown = shared.hub.to_apps_but(None, &EventBody::Notify(notify));
            reply(queue, notify_reply(request, shown))
        }
        Action::Status {
            id: request,
            mut status,
            caller,
        } => {
            if let Some(model) = shared.projects.lock().as_ref()
                && let Ok(worktree) = model.workspace().select_worktree("current", &caller)
            {
                status.caller.worktree = Some(worktree.id);
                status.caller.project = Some(worktree.project);
            }
            status.ops = shared
                .ops
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .summaries(shared.clock.wall_ms());
            reply(queue, result(request, Ok(status)))
        }
        Action::Subscribe { id: request } => {
            shared.hub.subscribe(id, |seq, live, waiting| {
                encode(&Outbound::Response(snapshot(
                    request,
                    seq,
                    &shared.info,
                    live,
                    waiting,
                    shared.usage.snapshot(),
                )))
            });
            if role == Some(Role::App) {
                shared.projects.clones.told(shared);
            }
            true
        }
        Action::Stop {
            reply: mut response,
            kind,
        } => {
            // Nothing asks here, so the answer names what does not come back.
            if let (StopKind::Stop { resume, .. }, Reply::Ok(value)) = (kind, &mut response.reply) {
                let ended = shared.terminals.ending(resume && shared.prefs_now().0.resume.enabled);
                if !ended.is_empty() {
                    value["ended"] = ended.into();
                }
            }
            let sent = reply(queue, shared.before_stop(id, kind, response));
            shared.request_stop(kind);
            sent
        }
        Action::AdvanceClock { id: request, ms } => reply(queue, clock_reply(request, shared.advance_clock(ms))),
        Action::Release(request, point) => {
            let released = shared.holds.release(&point);
            reply(queue, result(request, Ok(crate::ipc::hold::ReleaseResult { released })))
        }
        Action::Complete { id: request, prefix } => offload((id, request), queue, shared, work, move |shared| {
            let home = shared
                .projects
                .lock()
                .as_ref()
                .map(|model| model.workspace().home().to_owned())
                .unwrap_or_default();
            result(
                request,
                fs_complete::plan(cfg!(windows), &home, &prefix).map(|listing| fs_list::complete(&listing)),
            )
        }),
        Action::Skill { id: request, op } => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.setup.skill(op))
        }),
        Action::Setup { id: request, op } => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.setup.perform(op))
        }),
        Action::Versions { id: request, params } => offload((id, request), queue, shared, work, move |shared| {
            result(request, agent_update::versions(shared, &params))
        }),
        Action::SessionUpdate(request, op, rounds) => {
            shared.resumer.word(shared, op, &rounds);
            reply(queue, done(request))
        }
        Action::Usage { id: request, op } => shared.usage_op((id, request), op, queue),
        Action::Errors { id: request, op } => offload((id, request), queue, shared, work, move |shared| {
            result(request, crate::errors::perform(op, &shared.hub))
        }),
        Action::SessionReport { id: request, report } => reply(
            queue,
            result(
                request,
                shared
                    .terminals
                    .typed_report(&report)
                    .map(|()| Value::Object(Default::default())),
            ),
        ),
        Action::Close(reason) => {
            tracing::debug!(client = id, %reason, "closing client after a protocol error");
            false
        }
    }
}

/// Performs a `terminal.*` request of connection `id` on the registry, its admitted `work` pending until done.
/// The `--focus` target of a tab.
fn show_tab(terminal: TerminalId) -> Activate {
    Activate {
        terminal: Some(terminal),
        ..Activate::default()
    }
}

fn terminal(
    (id, request): (ClientId, u64),
    role: Option<Role>,
    op: TermOp,
    work: Option<Work>,
    queue: &Arc<ClientQueue>,
    shared: &Arc<Shared>,
) -> bool {
    let terminals = &shared.terminals;
    match op {
        TermOp::New {
            params,
            by,
            worktree,
            caller,
        } => {
            let focus = params.focus;
            let (settings, display) = shared.prefs_now();
            let created = term_ops::placed(shared, params, worktree.as_deref(), &caller)
                .and_then(|params| terminals.create(params, by, &settings, display.as_ref()));
            // The result carries `focused`: whether the attached app was asked to show the tab (D44).
            let created = created.and_then(|info| {
                let target = show_tab(info.id.clone());
                let focused = if focus {
                    shared.hub.focus(id, &shared.info.env.id, target)
                } else {
                    Focused::default()
                };
                let mut value =
                    serde_json::to_value(info).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
                focused.write(&mut value);
                Ok(value)
            });
            shared.reply_record(id, RecordReply::NewTerminal, result(request, created), None)
        }
        // On the reader: what the app asks next (an attach, a move, a new terminal) relies on this list's place.
        TermOp::List(scope, caller) => term_ops::list(shared, (id, request), &scope, &caller),
        // Off the reader: the plan may wait for the login shell's PATH and run `codex --help` once.
        TermOp::Spawn { params, by, caller } => worker((id, request), queue, shared, move |shared, _| {
            let spawned = result(request, agent_ops::spawn(shared, params, id, by, &caller));
            drop(work);
            shared.reply_record(id, RecordReply::SpawnedAgent, spawned, None);
        }),
        // Off the reader: a message waits while the user has an unfinished line there.
        TermOp::Send(params, from) => offload((id, request), queue, shared, work, move |shared| {
            let app = role == Some(Role::App);
            let sent = term_waits::deliver(shared, id, &params.id, from.as_ref(), || {
                term_ops::send(shared, &params, app)
            });
            result(
                request,
                sent.and_then(|sent| term_waits::taken(shared, id, &params.id, sent)),
            )
        }),
        TermOp::SendKey(params, from) => offload((id, request), queue, shared, work, move |shared| {
            let app = role == Some(Role::App);
            let sent = term_waits::deliver(shared, id, &params.id, from.as_ref(), || {
                term_ops::send_key(shared, &params, app)
            });
            result(request, sent)
        }),
        TermOp::LineEmpty(params) => {
            let told = terminals.line_empty(&params.id).map(|()| serde_json::json!({}));
            reply(queue, result(request, told))
        }
        // Off the reader: it may wait for the rest of a sequence.
        TermOp::Clear(params) => offload((id, request), queue, shared, work, move |shared| {
            let cleared = shared.terminals.clear(&params.id).map(|()| serde_json::json!({}));
            result(request, cleared)
        }),
        // Off the reader: a disk or a network share may be slow.
        TermOp::Locate(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.terminals.locate(&params))
        }),
        // Off the reader, as `agent wait`.
        TermOp::Wait(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, term_waits::wait(shared, id, &params))
        }),
        // Off the reader: up to 8 MiB decoded and written.
        TermOp::PutFile(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.terminals.put_file(&params))
        }),
        TermOp::PutPart(params) => {
            // On the reader, whose end drops it: a part that is carried out later is refused and leaves nothing.
            let upload = terminals.upload_of(id, &params);
            offload((id, request), queue, shared, work, move |shared| {
                result(request, shared.terminals.put_part(id, upload, &params))
            })
        }
        TermOp::Detached => reply(queue, result(request, Ok(terminals.detached()))),
        TermOp::Read(params) => reply(queue, result(request, terminals.read(&params))),
        TermOp::Picture(params) => reply(queue, result(request, terminals.picture(&params))),
        TermOp::AgentList(params, caller) => {
            shared.git.read_branches(shared, params.worktree.as_deref(), &caller);
            shared.hub.reply_list(id, List::Agents, || {
                result(request, agent_verbs::list(shared, &params, &caller))
            })
        }
        TermOp::AgentSend(params, from) => offload((id, request), queue, shared, work, move |shared| {
            let app = role == Some(Role::App);
            let sent = term_waits::deliver(shared, id, &params.id, from.as_ref(), || {
                agent_verbs::send(shared, &params, app)
            });
            result(
                request,
                sent.and_then(|sent| term_waits::taken(shared, id, &params.id, sent)),
            )
        }),
        TermOp::AgentOutput(params) => reply(queue, result(request, agent_verbs::output(shared, &params))),
        // Off the reader: a waiter blocks until the turn ends, its timeout or its client leaves.
        TermOp::AgentWait(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, agent_verbs::wait(shared, id, &params))
        }),
        // Off the reader: an agent's resume plan may wait for the login shell's PATH, and both wait for a launch
        // round under way.
        TermOp::Resume(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.resumer.resume_one(shared, &params.id))
        }),
        // Off the reader: it waits for the program's end, then as a resume.
        TermOp::Restart(params) => offload((id, request), queue, shared, work, move |shared| {
            result(request, shared.resumer.restart(shared, &params))
        }),
        TermOp::Closed => reply(queue, result(request, shared.resumer.closed(shared))),
        // Off the reader: a resume may wait for the login shell's PATH.
        TermOp::Reopen(params) => offload((id, request), queue, shared, work, move |shared| {
            let reopened = shared.resumer.reopen(shared, &params).and_then(|info| {
                // As `terminal.new`: `focused` says whether the app was asked to show the tab.
                let focused = if params.focus {
                    shared.hub.focus(id, &shared.info.env.id, show_tab(info.id.clone()))
                } else {
                    Focused::default()
                };
                let mut value =
                    serde_json::to_value(info).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
                focused.write(&mut value);
                Ok(value)
            });
            result(request, reopened)
        }),
        TermOp::ResumeAll => offload((id, request), queue, shared, work, move |shared| {
            result(
                request,
                shared.resumer.resume_all(shared).map(|resumed| ResumedAll { resumed }),
            )
        }),
        TermOp::Linger => offload((id, request), queue, shared, work, move |shared| {
            result(request, Ok(crate::ipc::linger::keep(shared)))
        }),
        TermOp::Kill(params) => match terminals.kill(&params) {
            Ok(()) => reply(queue, done(request)),
            Err(err) => reply(queue, result::<Value>(request, Err(err))),
        },
        TermOp::Close(params) => reply(queue, result(request, terminals.close_guarded(&params))),
        TermOp::MarkUnread(params) => reply(queue, result(request, terminals.mark_unread(&params.id))),
        TermOp::Update(params, caller) => match term_ops::update(shared, &params, &caller) {
            Ok(()) => reply(queue, done(request)),
            Err(err) => reply(queue, result::<Value>(request, Err(err))),
        },
        TermOp::Attach(params) => {
            let mut sent = true;
            let outlet: Arc<dyn Outlet> = Arc::clone(queue) as Arc<dyn Outlet>;
            let attached = terminals.attach(id, role, outlet, &params, shared.cell(id), |ok| {
                sent = reply(queue, result(request, Ok(ok)));
                sent
            });
            match attached {
                Ok(()) => sent,
                Err(err) => reply(queue, result::<Value>(request, Err(err))),
            }
        }
    }
}
