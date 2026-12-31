//! `tabs.json` beside `workspace.json`: the notes of closed tabs, the options agents typed by hand came with and the
//! terminals whose line was half typed when the core handed them over. They are not in `workspace.json`, so that the
//! build released before them still reads that one and starts; it leaves this file alone.

use serde::{Deserialize, Serialize};
use zookeepr_proto::closed::ClosedRec;
use zookeepr_proto::model::{InputLeft, TermId, TerminalRec, TypedAgent};
use zookeepr_proto::statefile::StateFile;

use super::Workspace;
use crate::agent::options;
use crate::store::Schema;

pub const FILE: &str = "tabs.json";
pub const SCHEMA: Schema = Schema::new(StateFile::Tabs.version());

/// The bytes of `tabs.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tabs {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    closed: Vec<ClosedRec>,
    /// Of the terminals and of the closed tabs alike.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    options: Vec<Options>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unfinished: Vec<TermId>,
    /// The ones handed over without such a line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    finished: Vec<TermId>,
}

/// What the agent typed into terminal `id` came with, while its record holds the same session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Options {
    id: TermId,
    harness: String,
    session_id: String,
    options: Vec<String>,
}

fn records(ws: &Workspace) -> impl Iterator<Item = &TerminalRec> {
    ws.terminals.iter().chain(ws.closed.iter().map(|note| &note.terminal))
}

fn typed(ws: &Workspace) -> impl Iterator<Item = (&TermId, &TypedAgent)> {
    records(ws).filter_map(|rec| {
        let typed = rec.typed_agent.as_ref().filter(|typed| !typed.options.is_empty())?;
        Some((&rec.id, typed))
    })
}

/// The terminals whose line was left `unfinished`, or not.
fn lines(ws: &Workspace, unfinished: bool) -> impl Iterator<Item = &TermId> {
    let left = move |rec: &&TerminalRec| rec.input_left.map(|left| left.unfinished) == Some(unfinished);
    ws.terminals.iter().filter(left).map(|rec| &rec.id)
}

/// Whether the file of `next` differs from that of `before`.
pub(super) fn changed(before: &Workspace, next: &Workspace) -> bool {
    fn key<'a>((id, typed): (&'a TermId, &'a TypedAgent)) -> (&'a TermId, &'a str, &'a str, &'a [String]) {
        (id, &typed.harness, &typed.session_id, &typed.options)
    }
    before.closed != next.closed
        || !typed(before).map(key).eq(typed(next).map(key))
        || [true, false]
            .into_iter()
            .any(|left| !lines(before, left).eq(lines(next, left)))
}

impl Tabs {
    #[must_use]
    pub fn of(ws: &Workspace) -> Tabs {
        let options = typed(ws).map(|(id, typed)| Options {
            id: id.clone(),
            harness: typed.harness.clone(),
            session_id: typed.session_id.clone(),
            options: typed.options.clone(),
        });
        Tabs {
            version: SCHEMA.current,
            closed: ws.closed.clone(),
            options: options.collect(),
            unfinished: lines(ws, true).cloned().collect(),
            finished: lines(ws, false).cloned().collect(),
        }
    }

    /// What `ws`, as read from `workspace.json`, lacks when the file cannot be read: nobody knows the options of the agents
    /// typed by hand, and each says so when it comes back.
    pub(super) fn lost(ws: &mut Workspace) {
        for typed in ws.terminals.iter_mut().filter_map(|rec| rec.typed_agent.as_mut()) {
            typed.options = options::unknown(Vec::new());
        }
    }

    /// Puts what the file held into `ws`, as read from `workspace.json`.
    pub(super) fn give(self, ws: &mut Workspace) {
        ws.closed = self.closed;
        for rec in &mut ws.terminals {
            let finished = self.finished.contains(&rec.id).then_some(false);
            let unfinished = self.unfinished.contains(&rec.id).then_some(true).or(finished);
            rec.input_left = unfinished.map(|unfinished| InputLeft {
                unfinished,
                ..InputLeft::default()
            });
        }
        let notes = ws.closed.iter_mut().map(|note| &mut note.terminal);
        for rec in ws.terminals.iter_mut().chain(notes) {
            let Some(typed) = &mut rec.typed_agent else { continue };
            let held = self
                .options
                .iter()
                .find(|held| held.id == rec.id && held.harness == typed.harness && held.session_id == typed.session_id);
            if let Some(held) = held {
                typed.options.clone_from(&held.options);
            }
        }
    }
}
