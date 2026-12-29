//! Files of which only the header shows: those he folded or has seen, and by themselves the very large and the generated
//! ones, which nobody reads. The diff of such a file is not asked for.

use std::collections::HashSet;

use zookeepr_proto::files::{Change, ChangeId, ChangeKind};

use super::CodeView;
use crate::vm::files::block::{Block, Key};
use crate::vm::files::comments::Item;
use crate::vm::files::tree::name;

/// Changed lines from which on a file is folded.
const LARGE: u32 = 2_000;

/// Why only the header of a file shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folded {
    ByHand,
    /// He ticked it.
    Seen,
    Large,
    Generated,
}

impl Folded {
    /// What the header says of a file that folded by itself.
    pub fn told(self) -> Option<&'static str> {
        match self {
            Folded::Large => Some("Large"),
            Folded::Generated => Some("Generated"),
            Folded::ByHand | Folded::Seen => None,
        }
    }
}

/// Files a program writes and nobody edits, by the names their tools give them.
const NAMES: [&str; 24] = [
    "bun.lock",
    "bun.lockb",
    "cargo.lock",
    "composer.lock",
    "deno.lock",
    "flake.lock",
    "gemfile.lock",
    "go.sum",
    "go.work.sum",
    "gradle.lockfile",
    "mix.lock",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.resolved",
    "packages.lock.json",
    "pdm.lock",
    "pipfile.lock",
    "pnpm-lock.yaml",
    "podfile.lock",
    "poetry.lock",
    "pubspec.lock",
    "uv.lock",
    "yarn.lock",
    ".terraform.lock.hcl",
];
const ENDS: [&str; 12] = [
    ".min.js",
    ".min.css",
    ".min.mjs",
    ".js.map",
    ".css.map",
    ".pb.go",
    "_pb2.py",
    "_pb2_grpc.py",
    ".g.dart",
    ".freezed.dart",
    ".designer.cs",
    ".g.cs",
];

fn is_generated(path: &str) -> bool {
    let name = name(path).to_ascii_lowercase();
    NAMES.contains(&name.as_str()) || ENDS.iter().any(|end| name.ends_with(end))
}

/// Why `change` folds by itself, if it does.
fn by_itself(change: &Change) -> Option<Folded> {
    let lines = change.added.unwrap_or(0).saturating_add(change.removed.unwrap_or(0));
    match change.kind {
        // It is to be resolved.
        ChangeKind::Conflicted => None,
        _ if is_generated(&change.path) => Some(Folded::Generated),
        _ => (lines >= LARGE).then_some(Folded::Large),
    }
}

/// What he folded and opened, and what he has seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Folds {
    /// By hand: whether it is folded, whatever else is said of it.
    by_hand: std::collections::HashMap<ChangeId, bool>,
    seen: HashSet<ChangeId>,
    /// The paths with comments that wait.
    commented: HashSet<String>,
}

impl Folds {
    fn of(&self, block: &Block) -> Option<Folded> {
        let (id, change) = (block.id()?, block.change.as_ref()?);
        // What he writes there would be lost out of sight.
        if block
            .remarks
            .iter()
            .any(|remark| matches!(remark.item, Item::Writing(_)))
        {
            return None;
        }
        match self.by_hand.get(id) {
            Some(false) => None,
            Some(true) => Some(Folded::ByHand),
            None if self.seen.contains(id) => Some(Folded::Seen),
            None => by_itself(change).filter(|_| !self.commented.contains(&id.path)),
        }
    }
}

impl CodeView {
    /// Every file is folded or open as it should be now.
    pub(super) fn refold(&mut self) {
        let turned = |view: &CodeView, block: &Block| view.folds.of(block) != block.folded;
        if !self.blocks.iter().any(|block| turned(self, block)) {
            return;
        }
        self.keeping(|view| {
            for at in 0..view.blocks.len() {
                let folded = view.folds.of(&view.blocks[at]);
                let block = &mut view.blocks[at];
                if folded != block.folded {
                    block.folded = folded;
                    block.lay_out(view.split && !matches!(block.key, Key::Plain(_)));
                }
            }
        });
    }

    /// Folds the file at `at`, or opens it.
    pub fn turn_fold(&mut self, at: usize) {
        let Some(block) = self.blocks.get(at) else { return };
        let Some(id) = block.id().cloned() else { return };
        let fold = block.folded.is_none();
        self.folds.by_hand.insert(id, fold);
        self.refold();
    }

    pub(super) fn unfold(&mut self, at: usize) {
        if self.blocks.get(at).is_some_and(|block| block.folded.is_some()) {
            self.turn_fold(at);
        }
    }

    /// The file `id` is to be read.
    pub fn open(&mut self, id: &ChangeId) {
        if let Some(at) = self.blocks.iter().position(|block| block.id() == Some(id)) {
            self.unfold(at);
        }
    }

    /// He has seen the files `seen`, which fold with that, and the others not.
    pub fn set_seen(&mut self, seen: HashSet<ChangeId>) {
        if self.folds.seen == seen {
            return;
        }
        // A tick says more than what he opened or folded before it.
        let ticked: Vec<ChangeId> = self.folds.seen.symmetric_difference(&seen).cloned().collect();
        for id in ticked {
            self.folds.by_hand.remove(&id);
        }
        self.folds.seen = seen;
        self.refold();
    }

    pub fn is_seen(&self, id: &ChangeId) -> bool {
        self.folds.seen.contains(id)
    }

    pub fn is_folded(&self, id: &ChangeId) -> bool {
        let of = self.blocks.iter().find(|block| block.id() == Some(id));
        of.is_some_and(|block| block.folded.is_some())
    }

    /// The files `paths` have comments that wait: none of them folds by itself.
    pub(in crate::vm::files) fn set_commented<'a>(&mut self, paths: impl Iterator<Item = &'a str>) {
        let paths: HashSet<String> = paths.map(str::to_owned).collect();
        if self.folds.commented != paths {
            self.folds.commented = paths;
            self.refold();
        }
    }

    /// Whether the diff of `block` is needed though it is folded: for what is looked for, and for its comments.
    pub(super) fn reads_folded(&self, block: &Block) -> bool {
        self.looks() || self.folds.commented.contains(block.path())
    }

    /// The comment `item` is to be in sight: its file opens.
    pub(in crate::vm::files) fn open_for(&mut self, item: &Item) {
        if let Some(at) = self.block_with(item) {
            self.unfold(at);
        }
    }

    /// Whether the comment `item` is in one of the files, folded or not.
    pub(in crate::vm::files) fn holds(&self, item: &Item) -> bool {
        self.block_with(item).is_some()
    }

    fn block_with(&self, item: &Item) -> Option<usize> {
        let holds = |block: &Block| block.remarks.iter().any(|remark| remark.item == *item);
        self.blocks.iter().position(holds)
    }

    /// The next file he has not seen comes to the top, and is told.
    pub fn next_unseen(&mut self, after: usize) -> Option<ChangeId> {
        let unseen = |block: &Block| block.id().is_some_and(|id| !self.folds.seen.contains(id));
        let below = self.blocks.iter().skip(after + 1);
        let next = below.chain(self.blocks.iter().take(after)).find(|block| unseen(block));
        let next = next?;
        let (key, id) = (next.key.clone(), next.id().cloned());
        self.jump(&key, None);
        id
    }
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod tests;
