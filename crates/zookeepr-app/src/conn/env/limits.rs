//! What a server's core may make the app do and keep (DECISIONS "Linux servers over SSH", T5 to T7). Every item of a link
//! comes through [`EnvConn::receive`]; the native core's and a distro's pass as they are. A server's texts and lists are
//! cut to what anybody can use, what is not its to decide is dropped, and one that has the app ask or write without end
//! loses its link. None of the numbers is near what a busy core reaches.

use std::collections::BTreeSet;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zookeepr_proto::msg::{DaemonMsg, Event, EventBody, OpDone, OpOutcome, RecordKind, Reply, Response};
use zookeepr_proto::text::hidden;

use super::{EnvConn, Item, Pending, StreamFrame, Update, Wire};
use crate::vm::tabs::Harness;
use crate::vm::trust;

/// The longest text, in bytes: a path has at most 4096.
const TEXT_MAX: usize = 4096;
/// The longest list within a record or an answer.
const LIST_MAX: usize = 500;
/// The longest answer that is a list, and a repository's branches.
const ROWS_MAX: usize = 20_000;
/// The terminals and projects kept of a server, and its worktrees: the lists are drawn from every pair of them.
const TERMINALS_MAX: usize = 500;
const PROJECTS_MAX: usize = 500;
const WORKTREES_MAX: usize = 2_000;
/// The harnesses a server may name that the app has no presentation of: their keys are kept while the app runs.
const HARNESSES_MAX: usize = 16;
/// What such a key becomes beyond that.
const ANY_HARNESS: &str = "agent";
/// Requests on their way: each event can cause one, and a server need not answer any.
const PENDING_MAX: usize = 1_024;
/// What waits to be written to a server that does not read: many pictures on a slow connection are less.
const UNREAD_MAX: usize = 256 << 20;

/// What is remembered of a server for its limits.
#[derive(Debug, Default)]
pub(super) struct Limits {
    /// When this run of the app first heard from it (Unix ms).
    first: Option<u64>,
    /// The wall clock at the message at hand.
    now_ms: u64,
    /// The harness keys it brought.
    harnesses: BTreeSet<String>,
    /// Its kept errors changed while a list of them was on its way: they are read again after it.
    errors_again: bool,
    /// The tabs that asked to be shown while another environment was, and were not seen since.
    marked: BTreeSet<String>,
    /// The running terminals of its core that are not listed.
    unlisted: BTreeSet<String>,
}

impl EnvConn {
    /// Since when this run of the app knows the server (Unix ms), whatever its agents claim; 0 for this computer's cores.
    pub fn known_ms(&self) -> u64 {
        self.limits.first.unwrap_or(0)
    }

    /// How many terminals run in its core and are not in [`EnvConn::terminals`].
    pub fn unlisted(&self) -> usize {
        self.limits.unlisted.len()
    }

    /// Whether the core runs on a server, which other computers may use too.
    pub(super) fn on_server(&self) -> bool {
        trust::is_server(&self.spec.id)
    }

    /// Whether what request `id` asked for is held to its limits where it is read: a part of a picture, and the files and
    /// changes of a worktree, whose names lead back to them.
    fn is_content(&self, id: u64) -> bool {
        matches!(self.pending.get(&id), Some(Pending::Picture { .. } | Pending::Files(_)))
    }

    /// [`EnvConn::on_item`], within a server's limits. `taken` says whether another environment has a terminal of this
    /// id: the views and the pastes find a terminal by its id alone, so a server cannot have it too.
    /// `unix_ms` is the wall clock, which the server's times are held against.
    pub fn receive(
        &mut self,
        link_no: u64,
        item: Item,
        now: u64,
        unix_ms: u64,
        taken: impl Fn(&str) -> bool,
    ) -> Vec<Update> {
        if !self.on_server() {
            return self.on_item(link_no, item, now);
        }
        self.limits.first.get_or_insert(unix_ms);
        self.limits.now_ms = unix_ms;
        match &item {
            Item::Msg(DaemonMsg::Welcome(_)) => self.limits.unlisted.clear(),
            Item::Msg(DaemonMsg::Event(Event {
                body:
                    EventBody::Remove {
                        kind: RecordKind::Terminal,
                        id,
                    },
                ..
            })) => {
                self.limits.unlisted.remove(id);
            }
            _ => {}
        }
        let item = match item {
            // `vm/pictures.rs`, `vm/files/reply.rs`.
            Item::Msg(DaemonMsg::Response(response)) if self.is_content(response.id) => {
                Item::Msg(DaemonMsg::Response(response))
            }
            Item::Msg(msg) => Item::Msg(self.limits.tame(msg)),
            Item::Stream {
                stream,
                frame: StreamFrame::PaintBegin(mut paint),
            } => {
                (paint.cols, paint.rows) = trust::grid(paint.cols, paint.rows);
                let frame = StreamFrame::PaintBegin(paint);
                Item::Stream { stream, frame }
            }
            item => item,
        };
        if is_errors(&item) && self.pending.values().any(|p| *p == Pending::Errors) {
            self.limits.errors_again = true;
            return Vec::new();
        }
        let mut updates = self.on_item(link_no, item, now);
        if self.limits.errors_again && !self.pending.values().any(|p| *p == Pending::Errors) {
            self.limits.errors_again = false;
            self.read_errors();
        }
        let windows = self.windows_server();
        let mut updates: Vec<Update> = updates.drain(..).filter_map(|update| own(update, windows)).collect();
        if updates
            .iter()
            .any(|u| matches!(u, Update::Terminals | Update::Projects | Update::TerminalCreated { .. }))
        {
            self.projects.truncate(PROJECTS_MAX);
            self.worktrees.truncate(WORKTREES_MAX);
            self.disown(taken);
            let listed = |id: &str| self.terminals.iter().any(|t| t.id.as_str() == id);
            for update in &mut updates {
                if let Update::TerminalCreated { request, terminal } = update
                    && !listed(terminal)
                {
                    *update = Update::TerminalNewFailed {
                        request: *request,
                        message: "the server gave it an id that is taken".to_owned(),
                    };
                }
            }
        }
        let unread = self.wire().map_or(0, Wire::queued);
        if self.pending.len() > PENDING_MAX || self.ops.len() > PENDING_MAX || unread > UNREAD_MAX {
            tracing::warn!(target: "conn", "a server neither answers nor reads what it is sent: its link ends");
            updates.extend(self.end_link(now));
        }
        updates
    }

    /// Drops the terminals another environment has, and those beyond the limit, with their streams; whether there were
    /// any.
    pub fn disown(&mut self, taken: impl Fn(&str) -> bool) -> bool {
        let over = self.terminals.iter().enumerate();
        let over = over.filter(|(at, t)| *at >= TERMINALS_MAX || taken(t.id.as_str()));
        let gone: Vec<(String, bool)> = over.map(|(_, t)| (t.id.as_str().to_owned(), t.running)).collect();
        for (id, running) in &gone {
            if *running {
                self.limits.unlisted.insert(id.clone());
            } else {
                self.limits.unlisted.remove(id);
            }
        }
        let gone: Vec<String> = gone.into_iter().map(|(id, _)| id).collect();
        for id in &gone {
            self.pace.forget(id);
            self.commands.forget(id);
            self.plan.forget(id);
            if let Some(stream) = self.stream_of(id) {
                self.streams.remove(&stream);
                if let Some(wire) = self.wire() {
                    wire.close(stream);
                }
            }
        }
        self.terminals.retain(|t| !gone.iter().any(|id| id == t.id.as_str()));
        let listed = &self.terminals;
        let marked = &mut self.limits.marked;
        marked.retain(|id| listed.iter().any(|t| t.id.as_str() == id));
        !gone.is_empty()
    }

    /// Tab `id` asked to be shown and is not: it has a mark until it is seen. False for one that is not listed, or has
    /// one.
    pub fn mark(&mut self, id: &str) -> bool {
        self.terminals.iter().any(|t| t.id.as_str() == id) && self.limits.marked.insert(id.to_owned())
    }

    /// The user sees tab `id`: whether it had a mark.
    pub fn unmark(&mut self, id: &str) -> bool {
        self.limits.marked.remove(id)
    }

    pub fn is_marked(&self, id: &str) -> bool {
        self.limits.marked.contains(id)
    }
}

fn is_errors(item: &Item) -> bool {
    matches!(
        item,
        Item::Msg(DaemonMsg::Event(Event {
            body: EventBody::Errors(_),
            ..
        }))
    )
}

/// `update` as far as it is a server's to bring about: it neither shows the window as a second start of the app does nor
/// empties the app's own list of errors.
fn own(update: Update, windows: bool) -> Option<Update> {
    match update {
        Update::Activate(_) | Update::ErrorsCleared => None,
        Update::Errors(errors) => Some(Update::Errors(zookeepr_proto::errors::tidy(errors))),
        Update::Completed { prefix, mut paths } => {
            paths.retain(|path| trust::own_path(path, windows));
            Some(Update::Completed { prefix, paths })
        }
        update => Some(update),
    }
}

impl Limits {
    /// `msg` with its texts and lists cut.
    fn tame(&mut self, msg: DaemonMsg) -> DaemonMsg {
        match msg {
            DaemonMsg::Response(Response {
                id,
                reply: Reply::Ok(mut value),
            }) => {
                self.cut(&mut value, "", "");
                let reply = Reply::Ok(value);
                DaemonMsg::Response(Response { id, reply })
            }
            DaemonMsg::Response(response) => DaemonMsg::Response(self.cut_typed(response)),
            DaemonMsg::Event(Event { seq, body }) => {
                let body = match body {
                    EventBody::Upsert { kind, mut value } => {
                        self.cut(&mut value, "", "");
                        EventBody::Upsert { kind, value }
                    }
                    EventBody::Status { terminal, mut status } => {
                        self.cut(&mut status, "", "");
                        EventBody::Status { terminal, status }
                    }
                    EventBody::UsageChanged { env, mut readings } => {
                        self.cut(&mut readings, "readings", "");
                        EventBody::UsageChanged { env, readings }
                    }
                    EventBody::OpDone(OpDone {
                        op,
                        outcome: OpOutcome::Ok(mut value),
                    }) => {
                        self.cut(&mut value, "", "");
                        let outcome = OpOutcome::Ok(value);
                        EventBody::OpDone(OpDone { op, outcome })
                    }
                    // Text for the clipboard is not cut to a shorter one: it goes there whole or not at all
                    // (`vm::config::Terminal::takes_clipboard`), and nothing of it is kept.
                    body @ EventBody::Clipboard(_) => body,
                    body => self.cut_typed(body),
                };
                DaemonMsg::Event(Event { seq, body })
            }
            DaemonMsg::Welcome(welcome) => DaemonMsg::Welcome(self.cut_typed(welcome)),
            DaemonMsg::Refused(refused) => DaemonMsg::Refused(self.cut_typed(refused)),
        }
    }

    /// [`Limits::cut`] of a message that is read already. One that is not written (an event this build does not know)
    /// carries nothing.
    fn cut_typed<T: Serialize + DeserializeOwned>(&mut self, msg: T) -> T {
        let Ok(mut value) = serde_json::to_value(&msg) else {
            return msg;
        };
        self.cut(&mut value, "", "");
        serde_json::from_value(value).unwrap_or(msg)
    }

    /// Cuts `value`, which is under `key` of an object that itself is under `of`.
    fn cut(&mut self, value: &mut Value, key: &str, of: &str) {
        match value {
            Value::String(text) => self.cut_text(text, key, of),
            Value::Array(rows) => {
                if key == "harness_descriptors" {
                    rows.retain(|row| self.describes(row));
                }
                let whole = key.is_empty() || key == "branches";
                rows.truncate(if whole { ROWS_MAX } else { LIST_MAX });
                rows.iter_mut().for_each(|row| self.cut(row, key, of));
            }
            Value::Object(fields) => {
                for (name, field) in fields.iter_mut() {
                    self.cut(field, name, key);
                }
            }
            Value::Number(number) => {
                if let Some(claimed) = number.as_u64() {
                    *number = trust::time(key, claimed, self.now_ms).into();
                }
            }
            Value::Null | Value::Bool(_) => {}
        }
    }

    fn cut_text(&mut self, text: &mut String, key: &str, of: &str) {
        text.truncate(text.floor_char_boundary(TEXT_MAX));
        // What only names something on the screen. A group's name is also what its core finds it by.
        let shown = matches!(key, "name" | "alias" | "title" | "command") && of != "groups";
        if shown && text.contains(|c: char| c.is_control() || hidden(c)) {
            let plain = text.chars().filter(|c| !hidden(*c));
            *text = plain.map(|c| if c.is_control() { ' ' } else { c }).collect();
        }
        if key == "harness" && !self.admits(text) {
            ANY_HARNESS.clone_into(text);
        }
    }

    /// Whether the server may name the harness `key`.
    fn admits(&mut self, key: &str) -> bool {
        if Harness::is_built_in(key) || key == ANY_HARNESS || self.harnesses.contains(key) {
            return true;
        }
        let room = self.harnesses.len() < HARNESSES_MAX;
        room && self.harnesses.insert(key.to_owned())
    }

    /// Whether the server's name of a harness is taken: for one it may name, that has no other name yet.
    fn describes(&mut self, row: &Value) -> bool {
        let key = row.get("key").and_then(Value::as_str);
        key.is_some_and(|key| self.admits(key) && !Harness::is_named(key))
    }
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
