//! What the settings' lists write into `config.toml` (DECISIONS "Your own variables"): by the button of the Edit window, `Remove`,
//! `Paste .env` and `Undo`, and by nothing else. A [`Write`] carries its [`Spot`], says what it relies on, and is made against the
//! file as it is then (`vm/config/sheets.rs`); what it replaced comes back in [`Done`].

use zookeepr_proto::variables::Secret;

use super::Kind;
use crate::vm::config::Program;
use crate::vm::variables::Spot;

/// Names with their values; `None`: not there.
pub type Changes = Vec<(String, Option<Secret>)>;

/// What a write is for, and with that what must still be so in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum For {
    /// The one called `of` is `name` now, or a new one is.
    Put {
        of: Option<String>,
        name: String,
        /// Without it the one it was keeps the value the file has.
        value: Option<Secret>,
    },
    Remove(String),
    Paste {
        set: Vec<(String, Secret)>,
        /// The lines that were not understood, and those whose value needs quotes.
        left: Vec<usize>,
        bare: Vec<usize>,
    },
    /// This is taken back.
    Undo(Done),
}

/// A change of `config.toml`, in one write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub kind: Kind,
    /// Where the variables are; it is known without the project or worktree, which may be gone by then.
    pub spot: Spot,
    pub of: For,
}

/// What a write did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Done {
    /// What it changed: as it is now, and as it was.
    pub now: Changes,
    pub before: Changes,
    /// The program that was removed.
    pub removed: Option<Removed>,
    /// Those an [`For::Undo`] left alone, as somebody else has changed them since.
    pub stay: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    pub program: Program,
    pub shortcut: Option<String>,
}

/// `copy.variables_removed`, `copy.variables_back` and `copy.variables_stays`: after a `Remove` and after `Undo`.
pub const REMOVED: &str = "{name} removed.";
pub const TAKEN_BACK: &str = "Taken back.";
pub const STAYS: &str = "{names} was changed since and stays as it is.";

impl Write {
    /// What it did, in a line.
    pub(super) fn text(&self, done: &Done) -> String {
        match &self.of {
            For::Remove(name) => REMOVED.replace("{name}", name),
            For::Paste { left, bare, .. } => {
                let replaced = done.before.iter().filter(|(_, value)| value.is_some()).count();
                pasted(done.now.len() - replaced, replaced, left, bare)
            }
            For::Put { .. } | For::Undo(_) => String::new(),
        }
    }
}

/// `line 3`, `lines 3 and 5`, `lines 1, 2, … and 4 more`: the first ones lead to the rest.
fn numbers(lines: &[usize]) -> String {
    let shown = &lines[..lines.len().min(8)];
    let mut all: Vec<String> = shown.iter().map(ToString::to_string).collect();
    if lines.len() > shown.len() {
        all.push(format!("{} more", lines.len() - shown.len()));
    }
    match &all[..] {
        [one] => format!("line {one}"),
        [first @ .., last] => format!("lines {} and {last}", first.join(", ")),
        [] => String::new(),
    }
}

/// `copy.variables_pasted`: what a paste did.
fn pasted(added: usize, replaced: usize, left: &[usize], bare: &[usize]) -> String {
    let mut said = Vec::new();
    match (added, replaced) {
        (0, 0) => said.push("Nothing new.".to_owned()),
        (added, 0) => said.push(format!("{added} added.")),
        (0, replaced) => said.push(format!("{replaced} replaced.")),
        (added, replaced) => said.push(format!("{added} added, {replaced} replaced.")),
    }
    if !left.is_empty() {
        said.push(format!("Left out: {}.", numbers(left)));
    }
    if !bare.is_empty() {
        let quotes = if bare.len() == 1 { "needs quotes" } else { "need quotes" };
        said.push(format!("Left out, {quotes}: {}.", numbers(bare)));
    }
    said.join(" ")
}
