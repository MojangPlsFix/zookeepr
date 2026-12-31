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
use crate::files::here::Here;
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

/// Tells the apps that the notes of `worktree` changed, but for the one of `client`: its answer says so.
fn changed(shared: &Shared, client: ClientId, worktree: &WorktreeId) {
    let event = EventBody::Notes {
        worktree: worktree.clone(),
    };
    shared.hub.to_apps_but(Some(client), &event);
}

/// Where the lines of a comment made on `group` and `side` may be too: staging and unstaging take a line from one state of the
/// file to another, and it reads the same there.
fn beyond(group: ChangeGroup, side: Side) -> Option<ChangeGroup> {
    match (group, side) {
        (ChangeGroup::Staged, Side::New) => Some(ChangeGroup::Unstaged),
        (ChangeGroup::Unstaged, Side::Old) => Some(ChangeGroup::Staged),
        _ => None,
    }
}

/// The notes of a file that was renamed are on it under its new name, as git tells it.
fn follow_renames(view: &View<'_>, notes: &mut [Note]) {
    let there = |path: &str| Here::inside(view.root, path).is_ok_and(|full| full.is_file());
    let mut renames = None;
    for note in notes.iter_mut().filter(|note| !there(&note.path)) {
        let renames = renames.get_or_insert_with(|| changes::renames(view));
        // A name may have been used before: the last file of that name is the one that was commented.
        let last = renames.iter().rposition(|(old, _)| *old == note.path);
        let mut path = note.path.as_str();
        for (old, new) in last.map_or(&[][..], |at| &renames[at..]) {
            if old == path {
                path = new;
            }
        }
        if path != note.path && there(path) {
            note.path = path.to_owned();
        }
    }
}

/// `notes` with where their lines are now, each file side read once. A side that cannot be read has none of them.
fn placed(view: &View<'_>, mut notes: Vec<Note>) -> Vec<PlacedNote> {
    follow_renames(view, &mut notes);
    let mut read = HashMap::new();
    let mut find = |note: &Note, group: ChangeGroup| {
        let against = match &note.against {
            Against::Branch(branch) => branch.clone(),
            _ => String::new(),
        };
        let key = (group, against, note.side == Side::Old, note.path.clone());
        let content = read.entry(key).or_insert_with(|| {
            let sides = Sides::of(view, group, &note.against).ok()?;
            let (content, _) = changes::content(view, &sides, note.side == Side::Old, &note.path).ok()?;
            Some(content)
        });
        content.as_deref().and_then(|content| lines::now(note, content))
    };
    notes
        .into_iter()
        .map(|mut note| {
            let mut at = find(&note, note.group);
            if at.is_none()
                && let Some(group) = beyond(note.group, note.side)
            {
                at = find(&note, group);
                if at.is_some() {
                    note.group = group;
                }
            }
            PlacedNote { note, at }
        })
        .collect()
}

/// The note `params` asks for, and where its lines are: those its writer saw, if he says how they read.
fn made(view: &View<'_>, params: NoteAdd, by: Author, now_ms: u64) -> Result<PlacedNote, ErrorBody> {
    let path = files::path::below(cfg!(windows), &params.path)?.to_owned();
    let against = match params.group {
        ChangeGroup::Branch => params.against,
        _ => Against::Commit,
    };
    let sides = Sides::of(view, params.group, &against)?;
    let content = changes::content(view, &sides, params.side == Side::Old, &path);
    let (quote, at, old_path) = match (&params.quote, content) {
        (None, content) => {
            let (content, old_path) = content?;
            let quote = lines::quote(&content, params.first, params.last)?;
            (quote, Some((params.first, params.last)), old_path)
        }
        (Some(said), Ok((content, old_path))) => {
            let (quote, at) = lines::meant(&content, params.first, params.last, said)?;
            (quote, at, old_path)
        }
        // The whole file is gone since.
        (Some(said), Err(err)) if err.code == ErrorCode::PathNotFound => {
            let (quote, at) = lines::meant("", params.first, params.last, said)?;
            (quote, at, None)
        }
        (Some(_), Err(err)) => return Err(err),
    };
    let (first, last) = at.unwrap_or((params.first, params.last));
    let note = Note {
        id: String::new(),
        old_path,
        group: params.group,
        against,
        side: params.side,
        first,
        last,
        quote,
        text: book::text(&params.text)?,
        state: if by == Author::User {
            NoteState::Draft
        } else {
            NoteState::Sent
        },
        author: by,
        created_ms: now_ms,
        path,
    };
    if at.is_some() {
        return Ok(PlacedNote { note, at });
    }
    // Staged or unstaged since.
    let mut elsewhere = placed(view, vec![note]);
    Ok(elsewhere.remove(0))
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
    let shelf = &shared.projects.notes;
    let worktree = &at.record.id;
    let drafts = || {
        let mut notes = shelf.of(worktree.as_str());
        notes.retain(|note| note.author == Author::User && note.state == NoteState::Draft);
        notes
    };
    // What goes is what was there at the click: one written while it waits may be meant for someone else.
    let clicked: Vec<String> = drafts().into_iter().map(|note| note.id).collect();
    if clicked.is_empty() {
        return Err(ErrorBody::bad_request("there are no draft comments to send"));
    }
    let of = (params.terminal.clone(), worktree.clone(), false);
    if !ready(shared, client, &of, params.when)? {
        return Ok(NotesSent { notes: Vec::new() });
    }
    let _one_at_a_time = shelf.sending();
    let mut drafts = drafts();
    drafts.retain(|note| clicked.contains(&note.id));
    if drafts.is_empty() {
        return Err(ErrorBody::bad_request(
            "the comments this was to send were sent or removed while it waited: nothing was sent",
        ));
    }
    let (text, has) = message::compose(&mut placed(&view, drafts));
    deliver(shared, &params.terminal, text)?;
    let notes = shelf.change(|book| Ok(book.sent(worktree.as_str(), &has)))?;
    changed(shared, client, worktree);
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
            let PlacedNote { note, at: lines } = note;
            let note = shelf.change(|book| book.add(at.record.id.as_str(), note))?;
            changed(shared, client, &at.record.id);
            value(PlacedNote { note, at: lines })
        }
        NoteOp::Edit(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let (text, by) = (book::text(&params.text)?, author(shared, caller, app));
            shelf.change(|book| book.edit(at.record.id.as_str(), &params.id, text, &by))?;
            changed(shared, client, &at.record.id);
            Ok(json!({}))
        }
        NoteOp::Remove(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let by = author(shared, caller, app);
            shelf.change(|book| book.remove(at.record.id.as_str(), &params.id, &by))?;
            changed(shared, client, &at.record.id);
            Ok(json!({}))
        }
        NoteOp::Mark(params) => {
            let at = place(shared, &params.worktree, caller)?;
            let by = author(shared, caller, app);
            shelf.change(|book| book.mark(at.record.id.as_str(), &params.id, params.state, &by))?;
            changed(shared, client, &at.record.id);
            Ok(json!({}))
        }
        NoteOp::Send(params) => value(send(shared, client, &params, caller)?),
        NoteOp::Explain(params) => explain(shared, client, &params, caller).map(|()| json!({})),
    }
}
