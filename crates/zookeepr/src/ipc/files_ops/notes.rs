//! `changes.note*`, `changes.send_notes` and `changes.explain`: the notes of a worktree, and their way into an agent.
//! The author is the user for the app alone; else the caller: an agent when it asks from an agent's terminal, else a
//! command.

use std::collections::HashMap;

use serde_json::{Value, json};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, ChangeGroup};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::{TerminalId, WorktreeId};
use zookeepr_proto::msg::EventBody;
use zookeepr_proto::notes::{
    Author, Explain, Note, NoteAdd, NoteState, Notes, NotesSent, PlacedNote, SendNotes, SendWhen, Side,
};
use zookeepr_proto::terminal::TerminalSend;

use super::{place, value};
use crate::changes::{self, Sides};
use crate::core::dispatch::NoteOp;
use crate::files;
use crate::git::view::View;
use crate::ipc::agent_verbs;
use crate::ipc::hub::ClientId;
use crate::ipc::server::Shared;
use crate::notes::Waits;
use crate::notes::{book, message, place as lines};

fn author(shared: &Shared, caller: &Caller, app: bool) -> Author {
    if app {
        return Author::User;
    }
    let agent = caller.terminal.as_ref().and_then(|terminal| {
        let state = shared.terminals.agent_state(terminal).ok()?;
        Some(Author::Agent {
            terminal: terminal.clone(),
            harness: state.harness,
        })
    });
    agent.unwrap_or_else(|| Author::Command {
        terminal: caller.terminal.clone(),
    })
}

fn changed(shared: &Shared, worktree: &WorktreeId) {
    let event = EventBody::Notes {
        worktree: worktree.clone(),
    };
    shared.hub.to_apps_but(None, &event);
}

/// `notes` with where their lines are now, each file side read once. A side that cannot be read has none of them.
fn placed(view: &View<'_>, notes: Vec<Note>) -> Vec<PlacedNote> {
    let mut read = HashMap::new();
    notes
        .into_iter()
        .map(|note| {
            let against = match &note.against {
                Against::Branch(branch) => branch.clone(),
                _ => String::new(),
            };
            let key = (note.group, against, note.side == Side::Old, note.path.clone());
            let content = read.entry(key).or_insert_with(|| {
                let sides = Sides::of(view, note.group, &note.against).ok()?;
                let (content, _) = changes::content(view, &sides, note.side == Side::Old, &note.path).ok()?;
                Some(content)
            });
            let at = content
                .as_deref()
                .and_then(|content| lines::now(&note.code, note.first, note.last, content));
            PlacedNote { note, at }
        })
        .collect()
}

/// The note `params` asks for, its lines read now.
fn made(view: &View<'_>, params: NoteAdd, by: Author, now_ms: u64) -> Result<Note, ErrorBody> {
    let path = files::path::below(cfg!(windows), &params.path)?.to_owned();
    let against = match params.group {
        ChangeGroup::Branch => params.against,
        _ => Against::Commit,
    };
    let sides = Sides::of(view, params.group, &against)?;
    let (content, old_path) = changes::content(view, &sides, params.side == Side::Old, &path)?;
    Ok(Note {
        id: String::new(),
        old_path,
        group: params.group,
        against,
        side: params.side,
        first: params.first,
        last: params.last,
        code: lines::code(&content, params.first, params.last)?,
        text: book::text(&params.text)?,
        state: if by == Author::User {
            NoteState::Draft
        } else {
            NoteState::Sent
        },
        author: by,
        created_ms: now_ms,
        path,
    })
}

/// Types `text` into the agent `terminal` and submits it, when `when` says to: the user's click, so it does not wait
/// for a line of his.
fn deliver(shared: &Shared, terminal: &TerminalId, text: String) -> Result<(), ErrorBody> {
    let message = TerminalSend {
        id: terminal.clone(),
        text,
        enter: true,
        force: false,
    };
    shared.terminals.send_whole(&message).map(drop)
}

/// Waits until the message `of` can go to its agent, when `when` says to. False when it went meanwhile by another call.
fn ready(shared: &Shared, client: ClientId, of: &Waits, when: SendWhen) -> Result<bool, ErrorBody> {
    shared.terminals.agent_state(&of.0)?;
    let shelf = &shared.projects.notes;
    match when {
        SendWhen::Idle => {
            let waiting = shelf.wait(of.clone()).ok_or_else(|| {
                ErrorBody::new(
                    ErrorCode::Conflict,
                    "this waits for the end of the agent's turn already: it is sent once",
                )
            })?;
            agent_verbs::turn_over(shared, client, &of.0)?;
            Ok(waiting.wanted())
        }
        SendWhen::Now => {
            shelf.overtake(of);
            Ok(true)
        }
    }
}

fn send(shared: &Shared, client: ClientId, params: &SendNotes, caller: &Caller) -> Result<NotesSent, ErrorBody> {
    let at = place(shared, &params.worktree, caller)?;
    let run = shared.git.runner();
    let view = at.need_view(&run)?;
    let of = (params.terminal.clone(), at.record.id.clone(), false);
    if !ready(shared, client, &of, params.when)? {
        return Ok(NotesSent { notes: Vec::new() });
    }
    let shelf = &shared.projects.notes;
    let _one_at_a_time = shelf.sending();
    let worktree = &at.record.id;
    let mut drafts = shelf.of(worktree.as_str());
    drafts.retain(|note| note.author == Author::User && note.state == NoteState::Draft);
    if drafts.is_empty() {
        return Err(ErrorBody::bad_request("there are no draft notes to send"));
    }
    let (text, has) = message::compose(&mut placed(&view, drafts));
    deliver(shared, &params.terminal, text)?;
    let notes = shelf.change(|book| Ok(book.sent(worktree.as_str(), &has)))?;
    changed(shared, worktree);
    Ok(NotesSent { notes })
}

fn explain(shared: &Shared, client: ClientId, params: &Explain, caller: &Caller) -> Result<(), ErrorBody> {
    let at = place(shared, &params.worktree, caller)?;
    let run = shared.git.runner();
    let view = at.need_view(&run)?;
    // The branch's name goes into the command the agent is shown only when a shell reads nothing into it.
    let base = match &params.against {
        Against::Commit => None,
        Against::Branch(branch) => {
            let commit = changes::base(&view, branch)?;
            Some(if plain(branch) { branch.clone() } else { commit })
        }
        Against::Unknown(_) => return Err(changes::unknown_against()),
    };
    let of = (params.terminal.clone(), at.record.id.clone(), true);
    if !ready(shared, client, &of, params.when)? {
        return Ok(());
    }
    deliver(shared, &params.terminal, message::explain(base.as_deref()))
}

fn plain(name: &str) -> bool {
    !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

pub(super) fn perform(
    shared: &Shared,
    client: ClientId,
    op: NoteOp,
    app: bool,
    caller: &Caller,
) -> Result<Value, ErrorBody> {
    let run = shared.git.runner();
    let shelf = &shared.projects.notes;
    match op {
        NoteOp::List(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let view = at.need_view(&run)?;
            let mut notes = placed(&view, shelf.of(at.record.id.as_str()));
            notes.sort_by(|a, b| {
                let line = |p: &PlacedNote| p.at.map_or(p.note.first, |at| at.0);
                (&a.note.path, line(a)).cmp(&(&b.note.path, line(b)))
            });
            value(Notes { notes })
        }
        NoteOp::Add(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let view = at.need_view(&run)?;
            let note = made(&view, params, author(shared, caller, app), shared.clock.wall_ms())?;
            let at_lines = Some((note.first, note.last));
            let note = shelf.change(|book| book.add(at.record.id.as_str(), note))?;
            changed(shared, &at.record.id);
            value(PlacedNote { note, at: at_lines })
        }
        NoteOp::Edit(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let (text, by) = (book::text(&params.text)?, author(shared, caller, app));
            shelf.change(|book| book.edit(at.record.id.as_str(), &params.id, text, &by))?;
            changed(shared, &at.record.id);
            Ok(json!({}))
        }
        NoteOp::Remove(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let by = author(shared, caller, app);
            shelf.change(|book| book.remove(at.record.id.as_str(), &params.id, &by))?;
            changed(shared, &at.record.id);
            Ok(json!({}))
        }
        NoteOp::Mark(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let by = author(shared, caller, app);
            shelf.change(|book| book.mark(at.record.id.as_str(), &params.id, params.state, &by))?;
            changed(shared, &at.record.id);
            Ok(json!({}))
        }
        NoteOp::Send(params) => value(send(shared, client, &params, caller)?),
        NoteOp::Explain(params) => explain(shared, client, &params, caller).map(|()| json!({})),
    }
}
