//! A long list of named texts on the settings page, and the fields of the chosen one below it (AC-CONFIG-27, AC-CONFIG-28): what is found and
//! chosen, what is being typed, and what is to be written for it. Nothing typed is lost: what cannot be written stays a [`Draft`]
//! until it can, whatever is chosen or shown meanwhile. When the file changes, and how that is taken back: [`steps`]. `ui/settings/sheet.rs` paints it.

use std::collections::BTreeMap;

use zookeepr_proto::variables::{Secret, bad_value, refused, too_long};

use crate::vm::config::Program;
use crate::vm::filter;
use crate::vm::variables::{Spot, dotenv, is_private};

mod copy;
pub mod steps;

pub use copy::{ADD, FIELDS, FIND, GONE, HIDDEN, KEPT, NEW, NO_TEXT, NONE, ODD, OWN, PASTE, SET_FOR, TWINS, UNDO};

use steps::{BACK, Done, For, Step, Write, pasted};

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

    fn has(&self, name: &str) -> bool {
        let mut lines = self.lines.iter();
        lines.any(|line| line.whose.is_none() && line.name == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Value,
}

/// What was typed and is not in the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// The fields he typed in; the other one follows the file.
    name: Option<String>,
    value: Option<Secret>,
    /// As the file had it last.
    was: (String, Secret),
    /// Why it cannot be written, and the field that says so.
    pub wrong: Option<(Field, String)>,
}

impl Draft {
    pub fn name(&self) -> &str {
        self.name.as_ref().unwrap_or(&self.was.0)
    }

    pub fn value(&self) -> &Secret {
        self.value.as_ref().unwrap_or(&self.was.1)
    }

    fn is_blank(&self) -> bool {
        self.name().is_empty() && self.value().reveal().is_empty()
    }
}

/// By the place and the name it changes; `None` for a new one.
pub type Drafts = BTreeMap<(String, Option<String>), Draft>;

/// The line below the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub text: String,
    pub error: bool,
    /// The step its `Undo` takes back.
    pub undo: Option<u64>,
}

/// How the fields are left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// For something else.
    Away,
    Enter,
    /// Enter in the name of a new one: its value comes next.
    Name,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Chosen {
    Line(String),
    New,
    /// Something was typed for it, and the file has it no longer.
    Gone(String),
}

impl Chosen {
    /// The key of its draft.
    fn key(&self) -> Option<&str> {
        match self {
            Chosen::New => None,
            Chosen::Line(name) | Chosen::Gone(name) => Some(name),
        }
    }
}

/// Which one the fields are about: its place, its key, and whether it is a wider place's.
pub type Identity = Option<(String, Option<String>, bool)>;

/// A row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    /// One that is only typed: a new one, or one the file has no longer.
    Typed(Option<&'a str>, &'a Draft),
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
    /// What the field of the name and that of the value cannot hold as it is, so that this one is only read.
    pub odd: [Option<&'static str>; 2],
    pub whose: Option<&'a str>,
    pub wrong: Option<(Field, &'a str)>,
}

impl Fields<'_> {
    pub fn takes(&self, field: Field) -> bool {
        self.open && self.odd[field as usize].is_none()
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

/// The list and its fields.
#[derive(Debug, Default)]
pub struct Sheet {
    data: Data,
    query: String,
    /// The lines the query finds.
    found: Vec<usize>,
    chosen: Option<Chosen>,
    drafts: Drafts,
    /// The drafts here that stand for no line, by their keys: rows above the others.
    typed: Vec<Option<String>>,
    /// What was done in each place, for `Undo`.
    steps: BTreeMap<String, Vec<Step>>,
    serial: u64,
    /// What is said that is no step, and whether it is an error.
    note: Option<(String, bool)>,
    /// The one that `Remove` was pressed for ([`Sheet::aim`]).
    aim: Identity,
}

impl Sheet {
    pub fn new(data: Data, drafts: Drafts) -> Sheet {
        let mut sheet = Sheet {
            drafts,
            ..Sheet::default()
        };
        sheet.set(data);
        sheet.choose(0);
        sheet
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    pub fn drafts(self) -> Drafts {
        self.drafts
    }

    /// `copy.variables_steps`, `copy.variables_back`: what was done last, and what `Undo` takes back.
    pub fn told(&self) -> Option<Told> {
        let step = self.steps.get(self.data.place()).and_then(|steps| steps.last());
        let (text, error) = match (&self.note, step) {
            (Some((note, error)), Some(step)) => (format!("{note} {}", BACK[1].replace("{text}", &step.text)), *error),
            (Some((note, error)), None) => (note.clone(), *error),
            (None, Some(step)) => (step.text.clone(), false),
            (None, None) => return None,
        };
        Some(Told {
            text,
            error,
            undo: step.map(|step| step.serial),
        })
    }

    /// Which one the fields are about. While it stays the same, so does the variable under the caret.
    pub fn identity(&self) -> Identity {
        let chosen = self.chosen.as_ref()?;
        let wider = self.chosen_line().is_some_and(|line| line.whose.is_some());
        Some((self.data.place().to_owned(), chosen.key().map(str::to_owned), wider))
    }

    /// What there is now; the chosen one stays chosen, or the one that has its place in the list.
    pub fn set(&mut self, data: Data) {
        let elsewhere = self.data.place() != data.place();
        let (at, own) = (self.at(), self.own_key().is_some());
        self.data = data;
        let place = self.data.place();
        for ((_, name), draft) in self.drafts.iter_mut().filter(|((at, _), _)| at == place) {
            let line = name.as_ref().and_then(|name| {
                let mut lines = self.data.lines.iter();
                lines.find(|line| line.whose.is_none() && line.name == *name)
            });
            if let Some(line) = line {
                draft.was = (line.name.clone(), line.value.clone());
            }
        }
        self.find();
        if elsewhere {
            self.note = None;
            self.chosen = None;
            self.choose(0);
            return;
        }
        let key = self.chosen.as_ref().and_then(Chosen::key).map(str::to_owned);
        if let Some(name) = key.filter(|_| own) {
            let typed = self.typed.contains(&Some(name.clone()));
            self.chosen = Some(if typed { Chosen::Gone(name) } else { Chosen::Line(name) });
        }
        if self.fields().is_none() {
            self.chosen = None;
            self.choose(at.unwrap_or(0).min(self.len().saturating_sub(1)));
        }
    }

    /// What the list shows, after a change of the lines, the drafts or the query.
    fn find(&mut self) {
        let query = self.query.trim();
        let hit = |line: &Line| {
            query.is_empty()
                || filter::find(&line.name, query).is_some()
                || !line.hidden && filter::find(line.value.reveal(), query).is_some()
        };
        let lines = self.data.lines.iter().enumerate();
        self.found = lines.filter(|(_, line)| hit(line)).map(|(at, _)| at).collect();
        self.find_typed();
    }

    fn find_typed(&mut self) {
        let here = self.drafts.keys().filter(|(place, _)| place == self.data.place());
        let alone = here.filter(|(_, name)| name.as_ref().is_none_or(|name| !self.data.has(name)));
        self.typed = alone.map(|(_, name)| name.clone()).collect();
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn search(&mut self, text: &str) {
        text.clone_into(&mut self.query);
        self.find();
        if self.fields().is_none() {
            self.choose(0);
        }
    }

    fn key(&self, of: Option<&str>) -> (String, Option<String>) {
        (self.data.place().to_owned(), of.map(str::to_owned))
    }

    fn draft(&self, of: Option<&str>) -> Option<&Draft> {
        self.drafts.get(&self.key(of))
    }

    fn put(&mut self, of: Option<&str>, draft: Option<Draft>) {
        let key = self.key(of);
        match draft {
            Some(draft) => drop(self.drafts.insert(key, draft)),
            None => drop(self.drafts.remove(&key)),
        }
        self.find_typed();
    }

    /// The rows of the list, those that are only typed first.
    pub fn len(&self) -> usize {
        self.found.len() + self.typed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn row(&self, at: usize) -> Option<Row<'_>> {
        if let Some(name) = self.typed.get(at) {
            let name = name.as_deref();
            return Some(Row::Typed(name, self.draft(name)?));
        }
        let line = self.data.lines.get(*self.found.get(at - self.typed.len())?)?;
        let draft = line.whose.is_none().then(|| self.draft(Some(&line.name))).flatten();
        Some(Row::Line(line, draft))
    }

    /// Whether the value of `row` is not for everyone's eyes: by its name, and by the one it had before that was typed.
    pub fn hides(&self, row: Row<'_>) -> bool {
        self.data.kind == Kind::Variables
            && match row {
                Row::Typed(old, draft) => [old.unwrap_or_default(), &draft.was.0, draft.name()]
                    .into_iter()
                    .any(is_private),
                Row::Line(line, _) => line.hidden,
            }
    }

    /// Another one that Windows takes for the chosen one, and whether this one counts there.
    pub fn twin(&self) -> Option<(&str, bool)> {
        let line = self
            .chosen_line()
            .filter(|_| self.data.kind == Kind::Variables && self.data.spot.windows)?;
        let twin = |other: &&Line| other.name != line.name && other.name.eq_ignore_ascii_case(&line.name);
        let mut twins = self
            .data
            .lines
            .iter()
            .filter(|other| other.whose == line.whose)
            .filter(twin);
        // The first one in the order of the file's names, as `Variables::at` has it.
        let first = twins.clone().all(|other| line.name < other.name);
        let other = if first {
            twins.next()
        } else {
            twins.min_by(|a, b| a.name.cmp(&b.name))
        };
        other.map(|other| (other.name.as_str(), first))
    }

    /// The name the keys find the row by.
    pub fn label(&self, at: usize) -> &str {
        match self.row(at) {
            Some(Row::Typed(_, draft)) => draft.name(),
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
        let chosen = self.chosen.as_ref()?;
        if let Chosen::Line(name) = chosen {
            let line = self.data.lines.iter().position(|line| line.name == *name)?;
            return Some(self.found.binary_search(&line).ok()? + self.typed.len());
        }
        self.typed.iter().position(|name| name.as_deref() == chosen.key())
    }

    /// Leaves the fields for row `at`; what is to be written for them.
    pub fn go(&mut self, at: usize) -> Option<Write> {
        let before = self.chosen.clone();
        self.choose(at);
        let to = std::mem::replace(&mut self.chosen, before);
        if to == self.chosen {
            return None;
        }
        let write = self.take(Leave::Away);
        self.chosen = to;
        write
    }

    fn choose(&mut self, at: usize) {
        self.chosen = match self.row(at) {
            Some(Row::Typed(None, _)) => Some(Chosen::New),
            Some(Row::Typed(Some(name), _)) => Some(Chosen::Gone(name.to_owned())),
            Some(Row::Line(line, _)) => Some(Chosen::Line(line.name.clone())),
            None => self.chosen.take(),
        };
    }

    /// Leaves the fields for a new one to type, or for the one that is being typed already.
    pub fn add(&mut self) -> Option<Write> {
        if self.data.locked {
            return None;
        }
        let write = if self.is_new() { None } else { self.take(Leave::Away) };
        if self.draft(None).is_none() {
            self.put(None, Some(Draft::default()));
        }
        self.chosen = Some(Chosen::New);
        write
    }

    fn chosen_line(&self) -> Option<&Line> {
        let Some(Chosen::Line(name)) = &self.chosen else {
            return None;
        };
        self.data.lines.iter().find(|line| line.name == *name)
    }

    /// The key of the chosen one's draft; none for one of a wider place, where one of the same name may be typed for this place.
    fn own_key(&self) -> Option<Option<&str>> {
        let wider = self.chosen_line().is_some_and(|line| line.whose.is_some());
        self.chosen.as_ref().filter(|_| !wider).map(Chosen::key)
    }

    pub fn is_new(&self) -> bool {
        self.chosen == Some(Chosen::New)
    }

    pub fn fields(&self) -> Option<Fields<'_>> {
        let chosen = self.chosen.as_ref()?;
        let line = self.chosen_line();
        let whose = line.and_then(|line| line.whose.as_deref());
        let draft = whose.is_none().then(|| self.draft(chosen.key())).flatten();
        let typed = draft.map(|draft| (draft.name.as_deref(), draft.value.as_ref()));
        let (own_name, own_value) = typed.unwrap_or_default();
        // What he did not type follows the file.
        let (name, value) = match (line, draft) {
            (Some(line), _) => (own_name.unwrap_or(&line.name), own_value.unwrap_or(&line.value)),
            (None, Some(draft)) => (draft.name(), draft.value()),
            (None, None) => return None,
        };
        let value = value.reveal();
        // While a secret is renamed it is one, whatever has been typed of its new name.
        let old = line
            .map(|line| line.name.as_str())
            .or(draft.map(|draft| draft.was.0.as_str()));
        let private = is_private(name) || old.is_some_and(is_private);
        let gone = matches!(chosen, Chosen::Gone(_)).then_some((Field::Name, GONE));
        Some(Fields {
            name,
            value,
            hidden: self.data.kind == Kind::Variables && private,
            open: whose.is_none() && !self.data.locked,
            odd: [odd(name, false), odd(value, true)],
            whose,
            wrong: draft
                .and_then(|draft| draft.wrong.as_ref())
                .map(|(field, why)| (*field, why.as_str()))
                .or(gone),
        })
    }

    /// Whether the fields hold something that is not in the file.
    pub fn is_typed(&self) -> bool {
        let draft = self.own_key().and_then(|key| self.draft(key));
        draft.is_some_and(|draft| !(self.is_new() && draft.is_blank()))
    }

    /// `field` of the chosen one holds `text` now, typed by the user.
    pub fn typed(&mut self, field: Field, text: &str) {
        let Some(fields) = self.fields().filter(|fields| fields.takes(field)) else {
            return;
        };
        let now = match field {
            Field::Name => fields.name,
            Field::Value => fields.value,
        };
        let line = self.chosen_line().map(|line| (line.name.clone(), line.value.clone()));
        if now == text && line.is_none() {
            return;
        }
        let key = self.chosen.as_ref().and_then(Chosen::key).map(str::to_owned);
        let mut draft = self.draft(key.as_deref()).cloned().unwrap_or_default();
        // The same as it was, when a field is loaded: what is wrong with it stays.
        if now != text {
            draft.wrong = None;
        }
        let known = line.is_some();
        if let Some(line) = line {
            draft.was = line;
        }
        match field {
            Field::Name => draft.name = (!known || text != draft.was.0).then(|| text.to_owned()),
            Field::Value => {
                draft.value = (!known || text != draft.was.1.reveal()).then(|| Secret::new(text));
            }
        }
        let same = known && draft.name.is_none() && draft.value.is_none();
        self.put(key.as_deref(), (!same).then_some(draft));
    }

    /// Escape: the fields hold what the file does again. False when they did.
    pub fn take_back(&mut self) -> bool {
        if !self.is_typed() {
            return false;
        }
        self.drop_typed();
        true
    }

    /// The draft of the chosen one goes, and with it one that the file does not have.
    fn drop_typed(&mut self) {
        let Some(chosen) = self.chosen.clone() else { return };
        self.put(chosen.key(), None);
        if !matches!(chosen, Chosen::Line(_)) {
            self.chosen = None;
            self.choose(0);
        }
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
        let bad = || bad_value(value).or_else(|| too_long(name, value, self.data.spot.windows));
        let bad = || bad().map(|why| (Field::Value, format!("The value {why}.")));
        self.taken(of, name).or_else(bad)
    }

    /// Whether another one is called `name`.
    fn taken(&self, of: Option<&str>, name: &str) -> Option<(Field, String)> {
        let other = self.data.own(name).filter(|line| Some(line.name.as_str()) != of)?;
        Some((Field::Name, format!("{} is here already.", other.name)))
    }

    /// The fields are left: what is to be written for them. What is wrong is said at its field and stays there. A new one
    /// without anything in it is none.
    pub fn take(&mut self, how: Leave) -> Option<Write> {
        self.own_key()?;
        let chosen = self.chosen.clone()?;
        let key = chosen.key();
        let mut draft = self.draft(key)?.clone();
        if self.data.locked {
            return None;
        }
        if chosen == Chosen::New && draft.is_blank() {
            if how != Leave::Name {
                self.drop_typed();
            }
            return None;
        }
        // Somebody took it out of the file: only Enter puts it there again.
        if matches!(chosen, Chosen::Gone(_)) && how == Leave::Away {
            return None;
        }
        let of = match &chosen {
            Chosen::Line(name) => Some(name.clone()),
            Chosen::New | Chosen::Gone(_) => None,
        };
        if self.data.kind == Kind::Programs && draft.name() != draft.name().trim() {
            draft.name = Some(draft.name().trim().to_owned());
        }
        let wrong = self.wrong(of.as_deref(), draft.name(), draft.value().reveal());
        draft.wrong = wrong.filter(|(field, _)| !(how == Leave::Name && *field == Field::Value));
        let stop = draft.wrong.is_some() || how == Leave::Name;
        self.put(key, Some(draft.clone()));
        if stop {
            return None;
        }
        self.note = None;
        let name = draft.name().to_owned();
        let value = match of {
            Some(_) => draft.value,
            None => Some(draft.value().clone()),
        };
        Some(self.write(For::Fields {
            draft: key.map(str::to_owned),
            of,
            name,
            value,
        }))
    }

    fn write(&self, of: For) -> Write {
        Write {
            kind: self.data.kind,
            spot: self.data.spot.clone(),
            of,
        }
    }

    /// The button of [`Sheet::act`] is pressed: it is for the one that is chosen now, whatever that press leaves and changes
    /// before it ends.
    pub fn aim(&mut self) {
        self.aim = self.identity();
    }

    /// `Remove`, or for one of a wider place `Change it here`; nothing when another one is chosen than it was pressed for.
    pub fn act(&mut self) -> Option<Write> {
        let aim = self.aim.take();
        if self.data.locked || aim.is_none() || aim != self.identity() {
            return None;
        }
        self.note = None;
        let Some(line) = self.chosen_line() else {
            self.drop_typed();
            return None;
        };
        Some(self.write(match line.whose {
            Some(_) => For::Own(line.name.clone(), line.value.clone()),
            None => For::Remove(line.name.clone()),
        }))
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

    /// Takes the step `serial` of this place back, the one whose `Undo` was pressed. Where that press left a field and so
    /// changed the same one once more, that later step has to go first: nothing happens, and the line says so.
    pub fn undo(&mut self, serial: u64) -> Option<Write> {
        let steps = self.steps.get(self.data.place())?;
        let at = steps.iter().position(|step| step.serial == serial)?;
        let (step, later) = (&steps[at], &steps[at + 1..]);
        let names = |step: &Step| step.done.now.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
        if later.iter().flat_map(names).any(|name| names(step).contains(&name)) {
            return None;
        }
        (!self.data.locked).then(|| self.write(For::Undo(step.clone())))
    }

    /// `write` was made, or why it was not. The list has it by now ([`Sheet::set`]).
    pub fn written(&mut self, write: &Write, result: Result<Done, String>) {
        let place = write.spot.id.clone();
        let here = place == self.data.place();
        let done = match (result, &write.of) {
            (Ok(done), _) => done,
            (Err(why), For::Fields { draft, name, .. }) => {
                let draft = self.drafts.get_mut(&(place, draft.clone()));
                if let Some(draft) = draft.filter(|draft| draft.name() == name) {
                    draft.wrong = Some((Field::Value, why));
                }
                return;
            }
            (Err(why), _) => {
                self.note = Some((why, true));
                return;
            }
        };
        self.note = None;
        if let For::Undo(step) = &write.of {
            if let Some(steps) = self.steps.get_mut(&place) {
                steps.retain(|known| known.serial != step.serial);
            }
            let stay = (!done.stay.is_empty()).then(|| BACK[2].replace("{names}", &done.stay.join(", ")));
            let back = (!done.now.is_empty() || stay.is_none()).then(|| BACK[0].to_owned());
            let said: Vec<String> = back.into_iter().chain(stay).collect();
            self.note = Some((said.join(" "), false));
        } else if !done.now.is_empty() {
            self.serial += 1;
            let step = Step {
                serial: self.serial,
                text: write.text(&done),
                each: matches!(write.of, For::Paste { .. }),
                done,
            };
            self.steps.entry(place.clone()).or_default().push(step);
        } else if let For::Paste { left, bare, .. } = &write.of {
            let error = !left.is_empty() || !bare.is_empty();
            self.note = Some((pasted(0, 0, left, bare), error));
        }
        match &write.of {
            For::Fields {
                draft: of, name, value, ..
            } => {
                let key = (place.clone(), of.clone());
                // He may have typed on since.
                let same = |draft: &Draft| {
                    draft.name() == name && draft.value.as_ref().is_none_or(|v| Some(v) == value.as_ref())
                };
                if self.drafts.get(&key).is_some_and(same) {
                    self.drafts.remove(&key);
                    self.find_typed();
                    let moves = |identity: &Identity| {
                        let own =
                            |(at, known, wider): &(String, Option<String>, bool)| *at == place && known == of && !wider;
                        identity.as_ref().is_some_and(own)
                    };
                    let aimed = moves(&self.aim);
                    if moves(&self.identity()) {
                        self.chosen = Some(Chosen::Line(name.clone()));
                    }
                    if aimed {
                        self.aim = Some((place, Some(name.clone()), false));
                    }
                }
            }
            For::Remove(name) => {
                self.drafts.remove(&(place, Some(name.clone())));
                self.find_typed();
                if self.fields().is_none() || matches!(&self.chosen, Some(Chosen::Gone(gone)) if gone == name) {
                    self.chosen = None;
                    self.choose(0);
                }
            }
            _ if here => {
                let to = write
                    .leads_to()
                    .filter(|name| self.data.lines.iter().any(|line| line.name == **name));
                if let Some(name) = to {
                    self.chosen = Some(Chosen::Line(name.to_owned()));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;
