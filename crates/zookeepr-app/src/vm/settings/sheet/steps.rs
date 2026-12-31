//! What the page writes into `config.toml` and how each write is taken back (DECISIONS "Your own variables").
//!
//! The file changes only by something the user typed, pasted, added, removed or undid, only in the variable and the place he saw
//! at that moment, and each of these can be taken back until the page closes. Cleaning a text for a field, loading it, and
//! choosing another row, place, environment, page or window are never a change. So a [`Write`] carries its [`Spot`], says what
//! it relies on, and is made against the file as it is then (`vm/config/sheets.rs`); what it replaced comes back in [`Done`].

use zookeepr_proto::variables::Secret;

use super::Kind;
use crate::vm::variables::Spot;

/// Names with their values; `None`: not there.
pub type Changes = Vec<(String, Option<Secret>)>;

/// What a write is for, and with that what must still be so in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum For {
    /// The fields of the draft `draft`, about the one called `of` in the file, or a new one.
    Fields {
        draft: Option<String>,
        of: Option<String>,
        name: String,
        /// Without it the one renamed keeps the value the file has.
        value: Option<Secret>,
    },
    /// One of a wider place gets one of this place.
    Own(String, Secret),
    Remove(String),
    Paste {
        set: Vec<(String, Secret)>,
        /// The lines that were not understood, and those whose value needs quotes.
        left: Vec<usize>,
        bare: Vec<usize>,
    },
    /// The step `serial` is taken back.
    Undo(Step),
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
    /// The shortcut that went with a program, or that stood there for its new name.
    pub shortcut: Option<String>,
    /// A shortcut stood there already for one that was added, and stays when that goes again.
    pub kept: bool,
    /// Another program of the same name came into force by it.
    pub second: bool,
    /// Those an [`For::Undo`] left alone, as somebody else has changed them since.
    pub stay: Vec<String>,
}

/// A change that can be taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub serial: u64,
    pub text: String,
    pub done: Done,
    /// Each name is taken back for itself, as they came together only by a paste.
    pub each: bool,
}

/// `copy.variables_steps`: what a change did.
pub const STEPS: [&str; 4] = [
    "{name} added.",
    "{name} changed.",
    "{old} is now {name}.",
    "{name} removed.",
];
/// `copy.variables_back`: after `Undo`, before the text of the change that it takes back next, and for what it left alone.
pub const BACK: [&str; 3] = [
    "Taken back.",
    "Before that: {text}",
    "{names} was changed since and stays as it is.",
];

impl Write {
    /// The text of the step it became.
    pub(super) fn text(&self, done: &Done) -> String {
        let [added, changed, renamed, removed] = STEPS;
        match &self.of {
            For::Fields {
                of: Some(old), name, ..
            } if old != name => renamed.replace("{old}", old).replace("{name}", name),
            For::Fields { of: Some(_), name, .. } => changed.replace("{name}", name),
            For::Fields { name, .. } | For::Own(name, _) => added.replace("{name}", name),
            For::Remove(name) => removed.replace("{name}", name),
            For::Paste { left, bare, .. } => {
                let replaced = done.before.iter().filter(|(_, value)| value.is_some()).count();
                pasted(done.now.len() - replaced, replaced, left, bare)
            }
            For::Undo(_) => BACK[0].to_owned(),
        }
    }

    /// The one that is chosen once it is done.
    pub fn leads_to(&self) -> Option<&str> {
        match &self.of {
            For::Fields { name, .. } | For::Own(name, _) => Some(name),
            For::Undo(step) if !step.each => {
                let mut there = step.done.before.iter().filter(|(_, value)| value.is_some());
                there.next_back().map(|(name, _)| name.as_str())
            }
            For::Remove(_) | For::Paste { .. } | For::Undo(_) => None,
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
pub(super) fn pasted(added: usize, replaced: usize, left: &[usize], bare: &[usize]) -> String {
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
