//! A long list of named texts on the settings page, and the fields of the chosen one below it (AC-CONFIG-27, AC-CONFIG-28): what is found and
//! chosen, what is being typed, and what is to be written for it. Nothing typed is lost: what cannot be written stays a [`Draft`]
//! until it can, whatever is chosen or shown meanwhile. `ui/settings/sheet.rs` paints it.

use std::collections::BTreeMap;

use zookeepr_proto::variables::{Secret, bad_value, refused};

use crate::vm::config::{Program, ProgramEdit};
use crate::vm::filter;
use crate::vm::variables::{dotenv, is_private};

/// `copy.variables_hidden`: in the place of a value that is not for everyone's eyes.
pub const HIDDEN: &str = "hidden";
/// `copy.variables_paste`, `variables_add`, `variables_own`, `variables_kept`, `variables_fields`, `variables_find`.
pub const PASTE: &str = "Paste .env";
pub const ADD: &str = "Add";
pub const OWN: &str = "Change it here";
pub const KEPT: &str = "Kept as plain text in config.toml.";
pub const FIELDS: [&str; 2] = ["Name", "Value"];
pub const FIND: &str = "Find a variable";
/// `copy.variables_new` and `copy.variables_none`.
pub const NEW: &str = "New variable";
pub const NONE: &str = "No variables yet.";
/// `copy.variables_set_for`: whose the chosen one of a wider place is.
pub const SET_FOR: &str = "Set for {whose}.";
/// `copy.variables_undo`.
pub const UNDO: &str = "Undo";
/// `copy.variables_no_text`.
pub const NO_TEXT: &str = "There is no text to paste.";

/// What it is a list of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Variables,
    /// The user's own programs, `[[programs]]`, in the file's order.
    Programs,
}

/// What a list and its fields say.
#[derive(Debug)]
pub struct Words {
    /// The category's name.
    pub title: &'static str,
    pub find: &'static str,
    pub new: &'static str,
    pub none: &'static str,
    pub fields: [&'static str; 2],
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
                new: NEW,
                none: NONE,
                fields: FIELDS,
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
    new: "New program",
    none: "No programs yet.",
    fields: ["Name", "Command"],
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
}

/// What there is in one place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Data {
    pub kind: Kind,
    pub place: String,
    pub lines: Vec<Line>,
    /// Names are the same in capitals and small letters.
    pub any_case: bool,
    /// `config.toml` cannot be used, so nothing can be changed.
    pub locked: bool,
}

impl Data {
    fn same(&self, a: &str, b: &str) -> bool {
        a == b || self.any_case && a.eq_ignore_ascii_case(b)
    }

    /// The one of this very place called `name`.
    fn own(&self, name: &str) -> Option<&Line> {
        let mut lines = self.lines.iter();
        lines.find(|line| line.whose.is_none() && self.same(&line.name, name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Value,
}

/// What was typed and is not in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub value: Secret,
    /// Why it cannot be written, and the field that says so.
    pub wrong: Option<(Field, String)>,
}

/// By the place and the name it changes; `None` for a new one.
pub type Drafts = BTreeMap<(String, Option<String>), Draft>;

/// Names with their new values; `None` takes one away.
pub type Changes = Vec<(String, Option<Secret>)>;

/// What a write is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum For {
    /// The fields of the one called so before, or of a new one.
    Fields(Option<String>, String),
    /// One that is chosen once it is there: of a wider place before, or taken away.
    Chosen(String),
    Other,
}

/// Changes of `config.toml`, in one write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub kind: Kind,
    pub place: String,
    pub changes: Changes,
    of: For,
    /// What is said once it is done, and what takes it back.
    told: Option<(String, Changes)>,
}

impl Write {
    /// Whether it takes back a removal.
    pub fn is_undo(&self) -> bool {
        matches!(self.of, For::Chosen(_))
    }

    /// It as changes of `[[programs]]`, or what is wrong with a command.
    pub fn programs(&self) -> Result<Vec<ProgramEdit>, String> {
        let mut changes = &self.changes[..];
        let mut edits = Vec::new();
        if let (For::Fields(Some(old), _), Some((name, Some(line)))) = (&self.of, changes.last()) {
            let to = Program::typed(name, line.reveal())?;
            edits.push(ProgramEdit::Change { name: old.clone(), to });
            changes = &[];
        }
        for (name, line) in changes {
            edits.push(match line {
                Some(line) => ProgramEdit::Add(Program::typed(name, line.reveal())?),
                None => ProgramEdit::Remove(name.clone()),
            });
        }
        Ok(edits)
    }
}

/// The line below the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub text: String,
    pub error: bool,
    undo: Changes,
}

impl Told {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Chosen {
    Line(String),
    New,
}

/// A row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    /// The new one, while it is only typed.
    New(&'a Draft),
    Line(&'a Line, Option<&'a Draft>),
}

/// The fields as they stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fields<'a> {
    pub name: &'a str,
    pub value: &'a str,
    pub hidden: bool,
    /// They can be typed in: it is one of this place, and the file can be written.
    pub open: bool,
    pub whose: Option<&'a str>,
    pub wrong: Option<(Field, &'a str)>,
}

fn numbers(lines: &[usize]) -> String {
    let all: Vec<String> = lines.iter().map(ToString::to_string).collect();
    match &all[..] {
        [one] => format!("line {one}"),
        [first @ .., last] => format!("lines {} and {last}", first.join(", ")),
        [] => String::new(),
    }
}

/// `copy.variables_pasted`: what a paste did.
fn pasted(added: usize, replaced: usize, left: &[usize]) -> String {
    let mut said = Vec::new();
    match (added, replaced) {
        (0, 0) => said.push("Nothing new.".to_owned()),
        (added, 0) => said.push(format!("{added} added.")),
        (0, replaced) => said.push(format!("{replaced} replaced.")),
        (added, replaced) => said.push(format!("{added} added, {replaced} replaced.")),
    }
    if !left.is_empty() {
        // The first ones lead to the rest.
        let shown = &left[..left.len().min(8)];
        let more = left.len() - shown.len();
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        let list = if more.is_empty() {
            numbers(shown)
        } else {
            let all: Vec<String> = shown.iter().map(ToString::to_string).collect();
            format!("lines {}", all.join(", "))
        };
        said.push(format!("Left out: {list}{more}."));
    }
    said.join(" ")
}

/// The list and its fields.
#[derive(Debug, Default)]
pub struct Sheet {
    data: Data,
    query: String,
    /// The lines the query finds.
    found: Vec<usize>,
    chosen: Option<Chosen>,
    drafts: Drafts,
    told: Option<Told>,
}

impl Sheet {
    pub fn new(data: Data, drafts: Drafts) -> Sheet {
        let mut sheet = Sheet {
            data,
            drafts,
            ..Sheet::default()
        };
        sheet.find();
        sheet.choose(0);
        sheet
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    pub fn drafts(self) -> Drafts {
        self.drafts
    }

    pub fn told(&self) -> Option<&Told> {
        self.told.as_ref()
    }

    /// What there is now; the chosen one stays chosen, or the one that has its place in the list.
    pub fn set(&mut self, data: Data) {
        let elsewhere = self.data.place != data.place;
        let at = self.at();
        self.data = data;
        self.find();
        if elsewhere {
            self.told = None;
            self.chosen = None;
            self.choose(0);
        } else if self.fields().is_none() {
            self.chosen = None;
            self.choose(at.unwrap_or(0).min(self.len().saturating_sub(1)));
        }
    }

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

    fn draft(&self, of: Option<&str>) -> Option<&Draft> {
        self.drafts.get(&(self.data.place.clone(), of.map(str::to_owned)))
    }

    /// The rows of the list, the new one first.
    pub fn len(&self) -> usize {
        self.found.len() + usize::from(self.draft(None).is_some())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn row(&self, at: usize) -> Option<Row<'_>> {
        let at = match (self.draft(None), at) {
            (Some(new), 0) => return Some(Row::New(new)),
            (Some(_), at) => at - 1,
            (None, at) => at,
        };
        let line = self.data.lines.get(*self.found.get(at)?)?;
        let draft = line.whose.is_none().then(|| self.draft(Some(&line.name))).flatten();
        Some(Row::Line(line, draft))
    }

    /// The name the keys find the row by.
    pub fn label(&self, at: usize) -> &str {
        match self.row(at) {
            Some(Row::New(draft)) => &draft.name,
            Some(Row::Line(line, _)) => &line.name,
            None => "",
        }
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

    /// The row that is chosen, where the search shows it.
    pub fn at(&self) -> Option<usize> {
        match self.chosen.as_ref()? {
            Chosen::New => self.draft(None).map(|_| 0),
            Chosen::Line(name) => {
                let line = self.data.lines.iter().position(|line| line.name == *name)?;
                let row = self.found.binary_search(&line).ok()?;
                Some(row + usize::from(self.draft(None).is_some()))
            }
        }
    }

    /// Leaves the fields for row `at`; what is to be written for them.
    pub fn go(&mut self, at: usize) -> Option<Write> {
        let before = self.chosen.clone();
        self.choose(at);
        let to = std::mem::replace(&mut self.chosen, before);
        if to == self.chosen {
            return None;
        }
        let write = self.take(false);
        self.chosen = to;
        write
    }

    fn choose(&mut self, at: usize) {
        self.chosen = match self.row(at) {
            Some(Row::New(_)) => Some(Chosen::New),
            Some(Row::Line(line, _)) => Some(Chosen::Line(line.name.clone())),
            None => self.chosen.take(),
        };
    }

    /// Leaves the fields for a new one to type, or for the one that is being typed already.
    pub fn add(&mut self) -> Option<Write> {
        if self.data.locked {
            return None;
        }
        let write = if self.is_new() { None } else { self.take(false) };
        let key = (self.data.place.clone(), None);
        self.drafts.entry(key).or_insert_with(|| Draft {
            name: String::new(),
            value: Secret::default(),
            wrong: None,
        });
        self.chosen = Some(Chosen::New);
        self.told = None;
        write
    }

    fn chosen_line(&self) -> Option<&Line> {
        let Some(Chosen::Line(name)) = &self.chosen else {
            return None;
        };
        self.data.lines.iter().find(|line| line.name == *name)
    }

    /// The name the chosen one has in the file.
    fn chosen_name(&self) -> Option<String> {
        match &self.chosen {
            Some(Chosen::Line(name)) => Some(name.clone()),
            _ => None,
        }
    }

    pub fn is_new(&self) -> bool {
        self.chosen == Some(Chosen::New)
    }

    pub fn fields(&self) -> Option<Fields<'_>> {
        let line = self.chosen_line();
        let whose = line.and_then(|line| line.whose.as_deref());
        let draft = match &self.chosen {
            None => return None,
            Some(_) if whose.is_some() => None,
            Some(Chosen::New) => self.draft(None),
            Some(Chosen::Line(name)) => self.draft(Some(name)),
        };
        let (name, value) = match (draft, line) {
            (Some(draft), _) => (draft.name.as_str(), draft.value.reveal()),
            (None, Some(line)) => (line.name.as_str(), line.value.reveal()),
            (None, None) => return None,
        };
        Some(Fields {
            name,
            value,
            hidden: self.data.kind == Kind::Variables && is_private(name),
            open: whose.is_none() && !self.data.locked,
            whose,
            wrong: draft
                .and_then(|draft| draft.wrong.as_ref())
                .map(|(field, why)| (*field, why.as_str())),
        })
    }

    /// Whether the fields hold something that is not in the file.
    pub fn is_typed(&self) -> bool {
        match &self.chosen {
            None => false,
            Some(Chosen::New) => self
                .draft(None)
                .is_some_and(|d| !(d.name.is_empty() && d.value.reveal().is_empty())),
            Some(Chosen::Line(name)) => self.draft(Some(name)).is_some(),
        }
    }

    /// `field` of the chosen one holds `text` now.
    pub fn typed(&mut self, field: Field, text: &str) {
        let Some(fields) = self.fields().filter(|fields| fields.open) else {
            return;
        };
        let now = match field {
            Field::Name => fields.name,
            Field::Value => fields.value,
        };
        if now == text {
            return;
        }
        let (name, value) = match field {
            Field::Name => (text.to_owned(), Secret::new(fields.value)),
            Field::Value => (fields.name.to_owned(), Secret::new(text)),
        };
        let of = self.chosen_name();
        let as_before = self
            .chosen_line()
            .is_some_and(|line| line.name == name && line.value == value);
        let key = (self.data.place.clone(), of);
        if as_before {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(
                key,
                Draft {
                    name,
                    value,
                    wrong: None,
                },
            );
        }
    }

    /// Escape: the fields hold what the file does again. False when they did.
    pub fn take_back(&mut self) -> bool {
        if !self.is_typed() {
            return false;
        }
        let key = (self.data.place.clone(), self.chosen_name());
        self.drafts.remove(&key);
        if key.1.is_none() {
            self.chosen = None;
            self.choose(0);
        }
        true
    }

    /// Why the one that was `of` cannot be called `name` or hold `value`.
    fn wrong(&self, of: Option<&str>, name: &str, value: &str) -> Option<(Field, String)> {
        if self.data.kind == Kind::Programs {
            // Its name is what is wrong as long as that is so with a command that is right.
            let named = Program::typed(name, "x").map_err(|why| (Field::Name, format!("{why}.")));
            let named = named.err().or_else(|| self.taken(of, name));
            return named.or_else(|| {
                let line = Program::typed(name, value).err();
                line.map(|why| (Field::Value, format!("{why}.")))
            });
        }
        if let Some(why) = refused(name) {
            let said = if name.is_empty() {
                format!("This {why}.")
            } else {
                format!("{name} {why}.")
            };
            return Some((Field::Name, said));
        }
        let bad = || bad_value(value).map(|why| (Field::Value, format!("The value {why}.")));
        self.taken(of, name).or_else(bad)
    }

    /// Whether another one is called `name`.
    fn taken(&self, of: Option<&str>, name: &str) -> Option<(Field, String)> {
        let other = self.data.own(name).filter(|line| Some(line.name.as_str()) != of)?;
        Some((Field::Name, format!("{} is here already.", other.name)))
    }

    /// The fields are left, or `only_name` is done and the value comes next: what is to be written for them. What is wrong is
    /// said at its field and stays there. A new one without anything in it is none.
    pub fn take(&mut self, only_name: bool) -> Option<Write> {
        let of = self.chosen_name();
        let key = (self.data.place.clone(), of.clone());
        let draft = self.drafts.get(&key)?.clone();
        if self.data.locked {
            return None;
        }
        if of.is_none() && !self.is_typed() {
            if !only_name {
                self.drafts.remove(&key);
                self.chosen = None;
                self.choose(0);
            }
            return None;
        }
        let mut draft = draft;
        if self.data.kind == Kind::Programs && draft.name != draft.name.trim() {
            draft.name = draft.name.trim().to_owned();
            self.drafts.insert(key.clone(), draft.clone());
        }
        let wrong = self.wrong(of.as_deref(), &draft.name, draft.value.reveal());
        let wrong = wrong.filter(|(field, _)| !(only_name && *field == Field::Value));
        if wrong.is_some() || only_name && of.is_none() {
            if let Some(draft) = self.drafts.get_mut(&key) {
                draft.wrong = wrong;
            }
            return None;
        }
        let renamed = of.as_ref().filter(|old| **old != draft.name);
        let gone = renamed.map(|old| (old.clone(), None));
        let changes = gone
            .into_iter()
            .chain([(draft.name.clone(), Some(draft.value))])
            .collect();
        self.told = None;
        Some(self.write(changes, For::Fields(of, draft.name), None))
    }

    fn write(&self, changes: Changes, of: For, told: Option<(String, Changes)>) -> Write {
        Write {
            kind: self.data.kind,
            place: self.data.place.clone(),
            changes,
            of,
            told,
        }
    }

    /// The names of `changes` as they are now.
    fn before(&self, changes: &Changes) -> Changes {
        let now = |name: &str| self.data.own(name).map(|line| line.value.clone());
        changes.iter().map(|(name, _)| (name.clone(), now(name))).collect()
    }

    /// `Remove`, or for one of a wider place `Change it here`.
    pub fn act(&mut self) -> Option<Write> {
        if self.data.locked {
            return None;
        }
        self.told = None;
        if self.is_new() {
            self.take_back();
            self.drafts.remove(&(self.data.place.clone(), None));
            if self.is_new() {
                self.chosen = None;
                self.choose(0);
            }
            return None;
        }
        let line = self.chosen_line()?;
        if line.whose.is_some() {
            let changes = vec![(line.name.clone(), Some(line.value.clone()))];
            return Some(self.write(changes, For::Chosen(line.name.clone()), None));
        }
        let name = line.name.clone();
        let changes = vec![(name.clone(), None)];
        let told = (format!("{name} removed."), self.before(&changes));
        self.drafts.remove(&(self.data.place.clone(), Some(name)));
        Some(self.write(changes, For::Other, Some(told)))
    }

    /// The variables written in `text` come here.
    pub fn paste(&mut self, text: Option<&str>) -> Option<Write> {
        if self.data.locked || self.data.kind != Kind::Variables {
            return None;
        }
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            self.told = Some(Told {
                text: NO_TEXT.to_owned(),
                error: true,
                undo: Vec::new(),
            });
            return None;
        };
        let read = dotenv::read(text);
        let mut changes: BTreeMap<String, Secret> = BTreeMap::new();
        for (name, value) in read.set {
            // One that is here keeps the way it is written.
            let known = self.data.own(&name).map(|line| line.name.clone());
            let twice = changes.keys().find(|known| self.data.same(known, &name)).cloned();
            changes.insert(known.or(twice).unwrap_or(name), Secret::new(value));
        }
        changes.retain(|name, value| self.data.own(name).is_none_or(|line| line.value != *value));
        let replaced = changes.keys().filter(|name| self.data.own(name).is_some()).count();
        let text = pasted(changes.len() - replaced, replaced, &read.left);
        let changes: Changes = changes.into_iter().map(|(name, value)| (name, Some(value))).collect();
        if changes.is_empty() {
            self.told = Some(Told {
                text,
                error: !read.left.is_empty(),
                undo: Vec::new(),
            });
            return None;
        }
        let undo = self.before(&changes);
        Some(self.write(changes, For::Other, Some((text, undo))))
    }

    pub fn undo(&mut self) -> Option<Write> {
        let told = self.told.take().filter(Told::can_undo)?;
        let of = match &told.undo[..] {
            [(name, Some(_))] => For::Chosen(name.clone()),
            _ => For::Other,
        };
        (!self.data.locked).then(|| self.write(told.undo, of, None))
    }

    /// `write` was made, or why it was not. The list has it by now ([`Sheet::set`]).
    pub fn written(&mut self, write: Write, result: Result<(), String>) {
        if let Err(why) = result {
            let For::Fields(of, name) = &write.of else {
                self.told = Some(Told {
                    text: why,
                    error: true,
                    undo: Vec::new(),
                });
                return;
            };
            let draft = self.drafts.get_mut(&(write.place, of.clone()));
            if let Some(draft) = draft.filter(|draft| draft.name == *name) {
                draft.wrong = Some((Field::Value, why));
            }
            return;
        }
        let here = write.place == self.data.place;
        match write.of {
            For::Fields(of, name) => {
                let key = (write.place, of);
                // He may have typed on since.
                let done = |draft: &Draft| write.changes.contains(&(draft.name.clone(), Some(draft.value.clone())));
                if self.drafts.get(&key).is_some_and(done) {
                    let chosen = key.1.clone().map_or(Chosen::New, Chosen::Line);
                    self.drafts.remove(&key);
                    if here && self.chosen.as_ref() == Some(&chosen) {
                        self.chosen = Some(Chosen::Line(name));
                    }
                }
            }
            For::Chosen(name) if here => self.chosen = Some(Chosen::Line(name)),
            For::Chosen(_) | For::Other => {}
        }
        if here && let Some((text, undo)) = write.told {
            self.told = Some(Told {
                text,
                error: false,
                undo,
            });
        }
    }
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;
