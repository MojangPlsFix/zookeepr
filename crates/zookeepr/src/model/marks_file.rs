//! `marks.json` beside `workspace.json`: what the user marked worktrees and tabs with, their icons and colours and the pins,
//! and the harness folders a tab was started with ([`TerminalRec::folders`]; [`super::beside`]).

use serde::{Deserialize, Serialize};
use zookeepr_proto::model::{EnvPath, InputLeft, Style, TermId, TerminalRec, WorktreeMeta};
use zookeepr_proto::statefile::StateFile;
use zookeepr_proto::variables::Named;

use super::Workspace;
use crate::store::Schema;

pub const FILE: &str = "marks.json";
pub const SCHEMA: Schema = Schema::new(StateFile::Marks.version());

/// The bytes of `marks.json`: only what there is something to say of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    worktrees: Vec<OfWorktree>,
    /// Of the terminals and of the closed tabs alike.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    terminals: Vec<OfTerminal>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct OfWorktree {
    path: EnvPath,
    #[serde(flatten)]
    style: Style,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct OfTerminal {
    id: TermId,
    #[serde(flatten)]
    style: Style,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
    #[serde(default, skip_serializing_if = "Named::is_empty")]
    folders: Named,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<Agent>,
}

/// What the core that handed a terminal over knew of its agent: [`InputLeft`], but for the line, which `tabs.json` has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Agent {
    worked: bool,
    composer: bool,
    typed_for: bool,
    pending: bool,
    /// [`AgentStatus::seq`](zookeepr_proto::model::AgentStatus::seq) then: a core that does not know this file may have run
    /// since, and another agent in the same tab.
    seq: u64,
}

fn agent(rec: &TerminalRec) -> Option<Agent> {
    let left = rec.input_left?;
    let known = left.worked || left.composer || left.typed_for || left.pending;
    known.then_some(Agent {
        worked: left.worked,
        composer: left.composer,
        typed_for: left.typed_for,
        pending: left.pending,
        seq: rec.status.seq,
    })
}

fn worktrees(ws: &Workspace) -> impl Iterator<Item = (&EnvPath, &Style)> {
    let all = ws.projects.iter().flat_map(|project| &project.worktrees);
    all.map(|meta: &WorktreeMeta| (&meta.path, &meta.style))
        .filter(|(_, style)| **style != Style::default())
}

/// What the file says of one terminal.
#[derive(PartialEq)]
struct Of<'a> {
    id: &'a TermId,
    style: &'a Style,
    pinned: bool,
    folders: Option<&'a Named>,
    program: Option<&'a String>,
    agent: Option<Agent>,
}

fn terminals(ws: &Workspace) -> impl Iterator<Item = Of<'_>> {
    let all = ws.terminals.iter().chain(ws.closed.iter().map(|note| &note.terminal));
    all.map(|rec: &TerminalRec| Of {
        id: &rec.id,
        style: &rec.style,
        pinned: rec.pinned,
        folders: rec.folders.as_ref().filter(|folders| !folders.is_empty()),
        program: rec.program.as_ref(),
        agent: agent(rec),
    })
    .filter(|of| {
        of.pinned || *of.style != Style::default() || of.folders.is_some() || of.program.is_some() || of.agent.is_some()
    })
}

/// Whether the file of `next` differs from that of `before`.
pub(super) fn changed(before: &Workspace, next: &Workspace) -> bool {
    !worktrees(before).eq(worktrees(next)) || !terminals(before).eq(terminals(next))
}

impl Marks {
    #[must_use]
    pub fn of(ws: &Workspace) -> Marks {
        Marks {
            version: SCHEMA.current,
            worktrees: worktrees(ws)
                .map(|(path, style)| OfWorktree {
                    path: path.clone(),
                    style: style.clone(),
                })
                .collect(),
            terminals: terminals(ws)
                .map(|of| OfTerminal {
                    id: of.id.clone(),
                    style: of.style.clone(),
                    pinned: of.pinned,
                    folders: of.folders.cloned().unwrap_or_default(),
                    program: of.program.cloned(),
                    agent: of.agent,
                })
                .collect(),
        }
    }

    /// Those of a workspace without the file.
    pub(super) fn none() -> Marks {
        Marks {
            version: SCHEMA.current,
            worktrees: Vec::new(),
            terminals: Vec::new(),
        }
    }

    /// Puts what the file held into `ws`, whose closed tabs are there already.
    pub(super) fn give(self, ws: &mut Workspace) {
        let metas = ws.projects.iter_mut().flat_map(|project| &mut project.worktrees);
        for meta in metas {
            if let Some(held) = self.worktrees.iter().find(|held| held.path == meta.path) {
                meta.style.clone_from(&held.style);
            }
        }
        let notes = ws.closed.iter_mut().map(|note| &mut note.terminal);
        for rec in ws.terminals.iter_mut().chain(notes) {
            // What says nothing of them had none.
            rec.folders = Some(Named::new());
            if let Some(held) = self.terminals.iter().find(|held| held.id == rec.id) {
                rec.style.clone_from(&held.style);
                rec.pinned = held.pinned;
                rec.program.clone_from(&held.program);
                rec.folders = Some(held.folders.clone());
                let agent = held.agent.filter(|agent| agent.seq == rec.status.seq);
                if let (Some(left), Some(agent)) = (&mut rec.input_left, agent) {
                    *left = InputLeft {
                        unfinished: left.unfinished,
                        worked: agent.worked,
                        composer: agent.composer,
                        typed_for: agent.typed_for,
                        pending: agent.pending,
                    };
                }
            }
        }
    }
}
