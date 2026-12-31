//! `marks.json` beside `workspace.json`: what the user marked worktrees and tabs with, their icons and colours and the pins,
//! and the harness folders a tab was started with ([`TerminalRec::folders`]; [`super::beside`]).

use serde::{Deserialize, Serialize};
use zookeepr_proto::model::{EnvPath, Style, TermId, TerminalRec, WorktreeMeta};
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
    /// What the core that handed the terminal over knew of its agent ([`InputLeft`], but for the line, which `tabs.json` has).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    worked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    composer: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    typed_for: bool,
}

/// What this file holds of the input a core left: `worked`, `composer` and `typed_for`.
fn agent(rec: &TerminalRec) -> [bool; 3] {
    let left = rec.input_left.unwrap_or_default();
    [left.worked, left.composer, left.typed_for]
}

fn worktrees(ws: &Workspace) -> impl Iterator<Item = (&EnvPath, &Style)> {
    let all = ws.projects.iter().flat_map(|project| &project.worktrees);
    all.map(|meta: &WorktreeMeta| (&meta.path, &meta.style))
        .filter(|(_, style)| **style != Style::default())
}

fn terminals(ws: &Workspace) -> impl Iterator<Item = (&TermId, &Style, bool, Option<&Named>, [bool; 3])> {
    let all = ws.terminals.iter().chain(ws.closed.iter().map(|note| &note.terminal));
    all.map(|rec: &TerminalRec| {
        (
            &rec.id,
            &rec.style,
            rec.pinned,
            rec.folders.as_ref().filter(|folders| !folders.is_empty()),
            agent(rec),
        )
    })
    .filter(|(_, style, pinned, folders, left)| {
        *pinned || **style != Style::default() || folders.is_some() || left.contains(&true)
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
                .map(
                    |(id, style, pinned, folders, [worked, composer, typed_for])| OfTerminal {
                        id: id.clone(),
                        style: style.clone(),
                        pinned,
                        folders: folders.cloned().unwrap_or_default(),
                        worked,
                        composer,
                        typed_for,
                    },
                )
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
                rec.folders = Some(held.folders.clone());
                if let Some(left) = &mut rec.input_left {
                    left.worked = held.worked;
                    left.composer = held.composer;
                    left.typed_for = held.typed_for;
                }
            }
        }
    }
}
