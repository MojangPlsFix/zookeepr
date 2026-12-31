//! A long list of named texts on the settings page (AC-CONFIG-27, AC-CONFIG-28): what is found and chosen, and what is written
//! by it alone: `Remove`, `Paste .env` and `Undo`. Everything else is typed in the Edit window and written by its button
//! (`vm/edit/own.rs`). `ui/settings/sheet.rs` paints it.

use zookeepr_proto::model::Style;
use zookeepr_proto::variables::{Scope, Secret, too_long};

use crate::vm::filter;
use crate::vm::variables::{Spot, dotenv};

mod copy;
pub mod steps;

pub use copy::{
    ADD, COMMAND, FIND, GONE, HIDDEN, KEPT, NAME, NO_TEXT, NONE, ODD, OWN, PASTE, SET_FOR, TWINS, UNDO, VALUE,
};
use steps::{Done, For, STAYS, TAKEN_BACK, Write};

/// What it is a list of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Variables,
    /// The user's own programs, `[[programs]]`, in the file's order.
    Programs,
}

/// What a list says.
#[derive(Debug)]
pub struct Words {
    /// The category's name.
    pub title: &'static str,
    pub find: &'static str,
    pub none: &'static str,
    /// Under the fields of the Edit window.
    pub note: &'static str,
    /// One of them, and several.
    pub things: [&'static str; 2],
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Variables, Kind::Programs];

    /// The element id of its part `part`.
    pub fn id(self, part: &str) -> String {
        match self {
            Kind::Variables => format!("variables.{part}"),
            Kind::Programs => format!("programs.{part}"),
        }
    }

    pub fn words(self) -> &'static Words {
        match self {
            Kind::Variables => &Words {
                title: crate::vm::variables::TITLE,
                find: FIND,
                none: NONE,
                note: KEPT,
                things: ["variable", "variables"],
            },
            Kind::Programs => &PROGRAMS,
        }
    }
}

/// `copy.programs_*`.
pub const PROGRAMS: Words = Words {
    title: "Programs",
    find: "Find a program",
    none: "No programs yet.",
    note: "No shell reads it: $ and | are plain text. Quotes keep spaces.",
    things: ["program", "programs"],
};
/// `copy.programs_about`.
pub const PROGRAMS_ABOUT: &str = "Start them from + or the palette. Keyboard shortcuts has a line for each.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub value: Secret,
    /// The value reads [`HIDDEN`].
    pub hidden: bool,
    /// It comes from a wider place, and whose it is there.
    pub whose: Option<String>,
    /// The icon and colour of a program.
    pub style: Option<Style>,
}

/// What there is in one place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Data {
    pub kind: Kind,
    /// The place of variables; its `windows`: names are the same in capitals and small letters.
    pub spot: Spot,
    pub lines: Vec<Line>,
    /// `config.toml` cannot be used, so nothing can be changed.
    pub locked: bool,
}

impl Data {
    pub fn place(&self) -> &str {
        &self.spot.id
    }

    fn same(&self, a: &str, b: &str) -> bool {
        self.spot.same_name(a, b)
    }

    /// The one of this very place called `name`.
    fn own(&self, name: &str) -> Option<&Line> {
        let mut lines = self.lines.iter();
        lines.find(|line| line.whose.is_none() && self.same(&line.name, name))
    }

    /// Another one that Windows takes for `name`, for all terminals, and whether `name` counts there.
    pub fn twin(&self, name: &str) -> Option<(&str, bool)> {
        let names = self.lines.iter().map(|line| line.name.as_str());
        let mut twins = names.filter(|other| *other != name && other.eq_ignore_ascii_case(name));
        let all = self.kind == Kind::Variables && self.spot.windows && self.spot.scope() == Scope::Everywhere;
        // The first one in the order of the file's names, as `Variables::at` has it.
        let other = twins.by_ref().filter(|_| all).min()?;
        Some((other, name < other))
    }
}

/// The first character of `text` that a field would change (`vm/text_edit.rs`); a value has lines.
pub fn odd(text: &str, lines: bool) -> Option<&'static str> {
    text.chars().find_map(|c| match c {
        '\n' if lines => None,
        '\n' => Some("a line break"),
        '\t' => Some("a tab"),
        '\r' => Some("a carriage return"),
        '\u{1b}' => Some("an escape character"),
        '\u{2028}' | '\u{2029}' => Some("a line separator"),
        c if c.is_control() => Some("a control character"),
        _ => None,
    })
}

/// `text` with what a field cannot hold as it is written: `\t`, `\u{1b}`.
pub fn spelled_out(text: &str, lines: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if odd(c.encode_utf8(&mut [0; 4]), lines).is_some() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// The line below the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub text: String,
    pub error: bool,
    /// It has an `Undo`.
    pub undo: bool,
}

/// The list.
#[derive(Debug, Default)]
pub struct Sheet {
    data: Data,
    query: String,
    /// The lines the query finds.
    found: Vec<usize>,
    /// The name of the chosen one.
    chosen: Option<String>,
    /// The last `Remove` or `Paste .env` with the place it was made in, until it is taken back or the page closes.
    step: Option<(Spot, String, Done)>,
    /// What is said that has no `Undo`, and whether it is an error.
    note: Option<(String, bool)>,
}

impl Sheet {
    pub fn new(data: Data) -> Sheet {
        let mut sheet = Sheet::default();
        sheet.set(data);
        sheet
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    /// What there is now; the chosen one stays chosen, or the one that has its place in the list.
    pub fn set(&mut self, data: Data) {
        let elsewhere = self.data.place() != data.place();
        let at = self.at().filter(|_| !elsewhere).unwrap_or(0);
        self.data = data;
        if elsewhere {
            (self.note, self.chosen) = (None, None);
        }
        self.find();
        if self.line().is_none() {
            self.go(at);
        }
    }

    /// What the list shows, after a change of the lines or the query.
    fn find(&mut self) {
        let query = self.query.trim();
        let hit = |line: &Line| {
            query.is_empty()
                || filter::find(&line.name, query).is_some()
                || !line.hidden && filter::find(line.value.reveal(), query).is_some()
        };
        let lines = self.data.lines.iter().enumerate();
        self.found = lines.filter(|(_, line)| hit(line)).map(|(at, _)| at).collect();
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn search(&mut self, text: &str) {
        text.clone_into(&mut self.query);
        self.find();
    }

    pub fn len(&self) -> usize {
        self.found.len()
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }

    pub fn row(&self, at: usize) -> Option<&Line> {
        self.data.lines.get(*self.found.get(at)?)
    }

    /// The name the keys find the row by.
    pub fn label(&self, at: usize) -> &str {
        self.row(at).map_or("", |line| &line.name)
    }

    /// `copy.variables_count`.
    pub fn count(&self) -> String {
        let all = self.data.lines.len();
        let [one, many] = self.data.kind.words().things;
        match (self.found.len(), all) {
            (found, all) if found != all => format!("{found} of {all} {many}"),
            (_, 1) => format!("1 {one}"),
            (_, all) => format!("{all} {many}"),
        }
    }

    /// The chosen one.
    pub fn line(&self) -> Option<&Line> {
        let name = self.chosen.as_ref()?;
        self.data.lines.iter().find(|line| line.name == *name)
    }

    /// The row that is chosen, where the search shows it.
    pub fn at(&self) -> Option<usize> {
        let name = self.chosen.as_ref()?;
        self.found.iter().position(|line| self.data.lines[*line].name == *name)
    }

    /// Chooses row `at`, or the last one.
    pub fn go(&mut self, at: usize) {
        let row = self.row(at.min(self.len().saturating_sub(1)));
        self.chosen = row.map(|line| line.name.clone());
    }

    /// Chooses the one called `name`.
    pub fn choose(&mut self, name: &str) {
        self.chosen = Some(name.to_owned());
    }

    fn write(&self, of: For) -> Write {
        Write {
            kind: self.data.kind,
            spot: self.data.spot.clone(),
            of,
        }
    }

    /// `Remove` of the one called `name`; one of a wider place is not this place's to remove.
    pub fn remove(&self, name: &str) -> Option<Write> {
        let own = self
            .data
            .lines
            .iter()
            .any(|line| line.name == name && line.whose.is_none());
        (own && !self.data.locked).then(|| self.write(For::Remove(name.to_owned())))
    }

    /// The variables written in `text` come here.
    pub fn paste(&mut self, text: Option<&str>) -> Option<Write> {
        if self.data.locked || self.data.kind != Kind::Variables {
            return None;
        }
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            self.note = Some((NO_TEXT.to_owned(), true));
            return None;
        };
        let dotenv::Read {
            set: read,
            mut left,
            bare,
        } = dotenv::read(text);
        let mut set: Vec<(usize, (String, Secret))> = Vec::new();
        for (line, name, value) in read {
            if too_long(&name, &value, self.data.spot.windows).is_some() {
                left.push(line);
                continue;
            }
            // One that is here keeps the way it is written.
            let known = self.data.own(&name).map(|line| line.name.clone());
            let name = known.unwrap_or(name);
            let value = Secret::new(value);
            match set.iter_mut().find(|(_, (known, _))| self.data.same(known, &name)) {
                // The last one counts.
                Some(known) if known.0 < line => (known.0, known.1.1) = (line, value),
                Some(_) => {}
                None => set.push((line, (name, value))),
            }
        }
        left.sort_unstable();
        let set = set.into_iter().map(|(_, pair)| pair).collect();
        self.note = None;
        Some(self.write(For::Paste { set, left, bare }))
    }

    /// The last step of this place.
    fn last(&self) -> Option<&(Spot, String, Done)> {
        self.step.as_ref().filter(|(spot, ..)| spot.id == self.data.place())
    }

    /// Takes the last step back.
    pub fn undo(&self) -> Option<Write> {
        let (_, _, done) = self.last().filter(|_| !self.data.locked)?;
        Some(self.write(For::Undo(done.clone())))
    }

    /// `copy.variables_steps`, `copy.variables_back`: what was done last.
    pub fn told(&self) -> Option<Told> {
        let (note, error) = self.note.clone().unwrap_or_default();
        let last = self.last().map(|(_, text, _)| text.clone());
        let undo = last.is_some();
        let said: Vec<String> = [note].into_iter().chain(last).filter(|text| !text.is_empty()).collect();
        (!said.is_empty()).then(|| Told {
            text: said.join(" "),
            error,
            undo,
        })
    }

    /// `write` was made, or why it was not. The list has it by now ([`Sheet::set`]).
    pub fn written(&mut self, write: &Write, result: Result<Done, String>) {
        let done = match result {
            Ok(done) => done,
            Err(why) => {
                self.note = Some((why, true));
                return;
            }
        };
        self.note = None;
        match &write.of {
            For::Undo(_) => {
                self.step = None;
                let stay = (!done.stay.is_empty()).then(|| STAYS.replace("{names}", &done.stay.join(", ")));
                let back = (!done.now.is_empty() || stay.is_none()).then(|| TAKEN_BACK.to_owned());
                let said: Vec<String> = back.into_iter().chain(stay).collect();
                self.note = Some((said.join(" "), false));
                if let [(name, _)] = &done.now[..] {
                    self.choose(name);
                }
            }
            For::Paste { left, bare, .. } if done.now.is_empty() => {
                self.note = Some((write.text(&done), !left.is_empty() || !bare.is_empty()));
            }
            For::Remove(_) | For::Paste { .. } => {
                self.step = Some((write.spot.clone(), write.text(&done), done));
            }
            For::Put { name, .. } => self.choose(name),
        }
    }
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;
