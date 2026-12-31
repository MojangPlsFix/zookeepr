//! The `project.*`, `worktree.*` and `group.*` requests a connection carries out on the workspace model.

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::{Caller, Role};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{ProjectEvent, ProjectView};
use zookeepr_proto::msg::{EventBody, Response};
use zookeepr_proto::workspace::{ProjectAdd, ProjectRemoved};

use crate::core::app;
use crate::core::dispatch::{ProjectOp, aged, aged_one, result};
use crate::git::resolve;
use crate::ipc::clones;
use crate::ipc::server::{CLOSE_WAIT, Shared};
use crate::model::{Choices, Comments, Outcome};
use crate::notes::book::Book;
use crate::term::{ExitWait, control};

/// The answer to `project.add` once performed: the project plus `focused` (whether the attached app was asked to
/// show it); its events were published by the caller, under the model lock.
fn added(
    request: u64,
    params: &ProjectAdd,
    done: Result<Outcome<ProjectView>, ErrorBody>,
    shared: &Shared,
) -> Response {
    result(request, done.and_then(|done| shown(done, params.focus, shared)))
}

/// An added project as its requester gets it.
pub(crate) fn shown(done: Outcome<ProjectView>, focus: bool, shared: &Shared) -> Result<Value, ErrorBody> {
    let focused = focus
        && shared.hub.ask_focus(&app::focus_requested(
            &shared.info.env.id,
            Some(done.value.project.id.clone()),
            None,
            None,
        ));
    let mut value =
        serde_json::to_value(&done.value).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
    value["focused"] = Value::Bool(focused);
    Ok(value)
}

/// The comments on the changes of the worktrees that `events` take off the list.
fn comments(shared: &Shared, events: &[ProjectEvent]) -> Vec<Comments> {
    let gone = events.iter().filter_map(|event| match event {
        ProjectEvent::RemoveWorktree { id } => Some((id.clone(), shared.projects.notes.of(id.as_str()))),
        _ => None,
    });
    gone.filter(|(_, notes)| !notes.is_empty()).collect()
}

/// `project.undo_remove`: the list first, then the comments, then the tabs one after another. One that cannot be opened
/// stays among the closed ones, as after `terminal.reopen`.
fn undo_remove(shared: &Shared, id: &str) -> Result<Value, ErrorBody> {
    let undone = {
        let mut guard = shared.projects.lock();
        let Some(model) = guard.as_mut() else {
            return Err(shared.no_model());
        };
        let done = model.undo_remove(id, shared.clock.wall_ms())?;
        shared.projects.publish(&done.events);
        done.value
    };
    if let Some(root) = &undone.git_root {
        shared.git.list_again(root);
    }
    for (worktree, notes) in undone.comments {
        let put = |book: &mut Book| {
            book.put_back(worktree.as_str(), notes);
            Ok(())
        };
        if let Err(err) = shared.projects.notes.change(put) {
            tracing::warn!(error = %err.message, "comments that are back are not on disk");
        }
        shared.hub.to_apps_but(None, &EventBody::Notes { worktree });
    }
    let tabs = !undone.tabs.is_empty();
    let left = shared.resumer.open_all(shared, undone.tabs);
    if tabs && let Some(model) = shared.projects.lock().as_mut() {
        model.settle_undone(left, shared.clock.wall_ms(), shared.projects.closed_limits())?;
    }
    Ok(Value::Object(serde_json::Map::new()))
}

/// Performs a `project.*` request on the workspace model; its events are published before the reply, so a
/// subscriber sees the change no later than the caller. What takes something off the list for a `role` other than the app's is
/// told to the apps, whose user did not do it.
pub(super) fn project(request: u64, op: ProjectOp, role: Option<Role>, shared: &Shared) -> Response {
    // Git runs with no model lock held (M2.G2, G3); a WSL UNC path is refused on every daemon (R6).
    if let ProjectOp::Add(params) = &op {
        if let Some(refused) = resolve::refuse_wsl_unc(&params.path) {
            return result::<Value>(request, Err(refused));
        }
        if !params.folder {
            return added(
                request,
                params,
                shared.git.add(shared, &params.path, params.name.as_deref()),
                shared,
            );
        }
    }
    match &op {
        ProjectOp::UndoRemove(params) => return result(request, undo_remove(shared, &params.id)),
        ProjectOp::ClonePlan(params) => return result(request, clones::plan(shared, params)),
        ProjectOp::CloneCancel(params) => return result(request, Ok(shared.projects.clones.cancel(params))),
        _ => {}
    }
    let selector = match &op {
        ProjectOp::WorktreeUpdate(params, caller) => Some((&params.id, caller)),
        ProjectOp::WorktreeRename(params, caller) => Some((&params.id, caller)),
        ProjectOp::WorktreeMove(params, caller) => Some((&params.id, caller)),
        ProjectOp::WorktreeHide(params, caller) => Some((&params.id, caller)),
        _ => None,
    };
    if let Some((id, caller)) = selector {
        shared.git.read_branches(shared, Some(id), caller);
    }
    // A removed project's terminals end once its removal is durable (M2.P7).
    let mut ended: Option<(String, Vec<TerminalId>)> = None;
    // A hidden worktree's terminals end once the change is durable.
    let mut hidden_closed: Vec<TerminalId> = Vec::new();
    let mut taken_by: Option<Caller> = None;
    let now = shared.clock.wall_ms();
    let mut guard = shared.projects.lock();
    let Some(model) = guard.as_mut() else {
        return result::<Value>(request, Err(shared.no_model()));
    };
    let outcome = match op {
        ProjectOp::List => return result(request, Ok(model.list_projects())),
        ProjectOp::Add(params) => {
            let mut done = model.add_project(&params.path, params.name.as_deref(), params.folder);
            if let Ok(done) = &mut done {
                shared.projects.publish(&std::mem::take(&mut done.events));
            }
            drop(guard);
            return added(request, &params, done, shared);
        }
        ProjectOp::Remove(params, caller) => model
            .workspace()
            .resolve(&params.id)
            .map(|at| model.workspace().projects[at].root.as_str().to_owned())
            .and_then(|root| Ok((root, model.remove_project(&params.id, params.force)?)))
            .map(|(root, done)| {
                model.settle_removal(now, comments(shared, &done.events));
                taken_by = Some(caller);
                ended = Some((root, done.value.clone()));
                let removed = ProjectRemoved {
                    removed: true,
                    terminals_closed: done.value,
                };
                (serde_json::to_value(removed), done.events)
            }),
        ProjectOp::Update(params) => model
            .update_project_order(&params.id, params.order)
            .map(|done| (Ok(Value::Object(serde_json::Map::new())), done.events)),
        ProjectOp::WorktreeList(params) => {
            let terminals = &model.workspace().terminals;
            return result(
                request,
                model
                    .worktrees(params.project.as_deref())
                    .map(|list| aged(&list, terminals, now)),
            );
        }
        ProjectOp::WorktreeUpdate(params, caller) => model
            .workspace()
            .select_worktree(&params.id, &caller)
            .and_then(|w| model.update_worktree_order(w.id.as_str(), params.order))
            .map(|done| (Ok(Value::Object(serde_json::Map::new())), done.events)),
        ProjectOp::Rename(params) => model
            .rename_project(
                &params.id,
                params.name.as_deref(),
                Choices {
                    icon: params.icon.as_deref(),
                    color: params.color.as_deref(),
                },
            )
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::WorktreeCurrent(caller) => {
            return result(
                request,
                model
                    .workspace()
                    .select_worktree("current", &caller)
                    .map(|w| aged_one(&w, &model.workspace().terminals, now)),
            );
        }
        ProjectOp::WorktreeRename(params, caller) => model
            .workspace()
            .select_worktree(&params.id, &caller)
            .and_then(|w| {
                let look = Choices {
                    icon: params.icon.as_deref(),
                    color: params.color.as_deref(),
                };
                model.rename_worktree(w.id.as_str(), params.name.as_deref(), look)
            })
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::WorktreeMove(params, caller) => model
            .workspace()
            .select_worktree(&params.id, &caller)
            .and_then(|w| model.move_worktree(w.id.as_str(), &params.group))
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::WorktreeHide(params, caller) => {
            model.workspace().select_worktree(&params.id, &caller).and_then(|w| {
                // Hiding stops the worktree's terminals: `busy` while one of its agents works or waits, unless
                // `force`; checked in the lock that hides it, so the set it stops is the set it checked.
                if params.hidden {
                    control::removal_set(&model.workspace().terminals, &w.path, |_| false, params.force)?;
                }
                let done = model.set_worktree_hidden(w.id.as_str(), params.hidden)?;
                hidden_closed = done.value;
                // One that was hidden already is no new removal.
                if params.hidden && !done.events.is_empty() {
                    model.settle_removal(now, Vec::new());
                    taken_by = Some(caller.clone());
                }
                let record = model.worktrees(None)?.into_iter().find(|r| r.id == w.id);
                Ok((serde_json::to_value(record), done.events))
            })
        }
        ProjectOp::GroupCreate(params, caller) => model
            .workspace()
            .project_or_caller(&params.project, &caller)
            .and_then(|project| {
                model.create_group(
                    &project,
                    &params.name,
                    Choices {
                        icon: params.icon.as_deref(),
                        color: params.color.as_deref(),
                    },
                )
            })
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::GroupRename(params, caller) => model
            .workspace()
            .project_or_caller(&params.project, &caller)
            .and_then(|project| {
                model.rename_group(
                    &project,
                    &params.group,
                    params.name.as_deref(),
                    Choices {
                        icon: params.icon.as_deref(),
                        color: params.color.as_deref(),
                    },
                )
            })
            .map(|done| (serde_json::to_value(done.value), done.events)),
        ProjectOp::GroupRemove(params, caller) => model
            .workspace()
            .project_or_caller(&params.project, &caller)
            .and_then(|project| model.remove_group(&project, &params.group))
            .map(|done| {
                taken_by = Some(caller);
                (Ok(serde_json::json!({"removed": true})), done.events)
            }),
        // Answered above.
        ProjectOp::UndoRemove(_) | ProjectOp::ClonePlan(_) | ProjectOp::CloneCancel(_) => {
            return result(request, Ok(Value::Null));
        }
        ProjectOp::WorktreeBranches(params) => {
            // Git runs with no model lock held.
            drop(guard);
            return result(request, shared.git.branches(shared, &params));
        }
    };
    if let Ok((_, events)) = &outcome {
        let by = taken_by.filter(|_| role != Some(Role::App));
        if let Some(taken) = by.and_then(|by| model.workspace().taken_off(by.terminal)) {
            shared.hub.to_apps_but(None, &EventBody::TakenOff(taken));
        }
        shared.projects.publish(events);
    }
    drop(guard);
    if !hidden_closed.is_empty() {
        shared.terminals.discard(&hidden_closed, ExitWait::real(CLOSE_WAIT));
    }
    if let Some((root, terminals)) = ended {
        shared.terminals.discard(&terminals, ExitWait::real(CLOSE_WAIT));
        shared.git.forget(shared, &root);
    }
    match outcome {
        Ok((value, _)) => result(
            request,
            value.map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string())),
        ),
        Err(err) => result::<Value>(request, Err(err)),
    }
}
