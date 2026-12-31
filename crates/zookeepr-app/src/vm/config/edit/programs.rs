//! Changes one entry of `[[programs]]` in the text of `config.toml`, with the shortcut that goes with its name, and
//! leaves every other byte as it is.

use std::collections::BTreeSet;

use toml::Value;
use toml_edit::{Item, TableLike, Value as Node};

use super::{EditError, File, KEYS, Key, Place, change, values_end, with_file};
use crate::vm::config::Section;
use crate::vm::config::programs::{COMMAND, NAME, Program, line, split, written};
use crate::vm::programs;

/// One change of the user's own programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramEdit {
    /// Below the others.
    Add(Program),
    /// The program `name` is `to` from now on, at its place and with its shortcut.
    Change { name: String, to: Program },
    /// With its shortcut.
    Remove(String),
    /// In front of the one of the same name, which counts no more then.
    Before(Program),
    /// Without its shortcut, which stood there before it.
    TakeBack(String),
}

impl ProgramEdit {
    /// The program of the file that it changes.
    fn of(&self) -> Option<&str> {
        match self {
            ProgramEdit::Add(_) | ProgramEdit::Before(_) => None,
            ProgramEdit::Change { name, .. } | ProgramEdit::Remove(name) | ProgramEdit::TakeBack(name) => Some(name),
        }
    }

    /// What the program is then.
    fn to(&self) -> Option<&Program> {
        match self {
            ProgramEdit::Add(to) | ProgramEdit::Before(to) | ProgramEdit::Change { to, .. } => Some(to),
            ProgramEdit::Remove(_) | ProgramEdit::TakeBack(_) => None,
        }
    }

    /// The program whose shortcut goes with it.
    fn led(&self) -> Option<&str> {
        self.of().filter(|_| !matches!(self, ProgramEdit::TakeBack(_)))
    }

    /// Why it does not go with `programs`, those of the file.
    pub fn refusal(&self, programs: &[Program]) -> Option<String> {
        let there = |name: &str| programs.iter().any(|program| program.name == name);
        if let Some(name) = self.of().filter(|name| !there(name)) {
            return Some(format!("There is no program called {name}"));
        }
        let new = self.to().filter(|to| self.of() != Some(&to.name) && there(&to.name));
        new.map(|to| format!("There is a program called {} already", to.name))
    }
}

/// `text` after `edit`, which has no [`ProgramEdit::refusal`] over the programs of `text`.
pub fn change_program(text: &str, edit: &ProgramEdit) -> Result<String, EditError> {
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        return Ok(format!("\u{feff}{}", change_program(rest, edit)?));
    }
    let place = |name: &str| {
        let programs = written(text);
        let named = |program: &Option<Program>| program.as_ref().is_some_and(|program| program.name == name);
        programs.iter().position(named).ok_or(EditError::ByHand)
    };
    let at = edit.of().map(place).transpose()?;
    // Where it stands then.
    let to = match edit {
        ProgramEdit::Before(to) => Some(place(&to.name)?),
        _ => at,
    };
    let new = match (at, edit.to()) {
        (None, Some(program)) => with_file(text, |file| match to {
            Some(to) => file.put_before(to, program),
            None => file.add_program(program),
        })?,
        (Some(at), Some(to)) => put(text, at, to)?,
        (Some(at), None) => with_file(text, |file| file.cut_program(at))?,
        (None, None) => None,
    };
    let new = with_shortcut(&new.ok_or(EditError::ByHand)?, edit)?;
    Some(new)
        .filter(|new| only_program_changed(text, new, (at, to), edit))
        .ok_or(EditError::ByHand)
}

/// `text` with entry `at` as `to`.
fn put(text: &str, at: usize, to: &Program) -> Result<Option<String>, EditError> {
    let mut text = text.to_owned();
    // A list takes a step for each word that differs.
    loop {
        let made = with_file(&text, |file| {
            let entry = file.program(at)?;
            file.put_name(entry, &to.name)
                .or_else(|| file.put_command(entry, &to.command))
        })?;
        match made {
            Some(made) => text = made,
            None => return Ok(Some(text)),
        }
    }
}

/// `text` with the shortcut of the program of `edit` under its new name, or without it.
fn with_shortcut(text: &str, edit: &ProgramEdit) -> Result<String, EditError> {
    let Some(old) = edit.led().map(programs::id) else {
        return Ok(text.to_owned());
    };
    let key = |name| Key { table: KEYS, name };
    let Some(new) = edit.to().map(|to| programs::id(&to.name)) else {
        return change(text, key(&old), None);
    };
    if new == old {
        return Ok(text.to_owned());
    }
    // One left there by a program of that name long gone.
    let text = change(text, key(&new), None)?;
    if with_file(&text, |file| file.shortcut(&old).is_none())? {
        return Ok(text);
    }
    let renamed = with_file(&text, |file| {
        Some(file.splice(file.shortcut(&old)?, &toml_edit::Key::new(&new).to_string()))
    })?;
    renamed.ok_or(EditError::ByHand)
}

/// Whether `new` holds what `old` does, but for the entry that was `at` and is `place` now, or a new last one, and the shortcut
/// that goes with it.
fn only_program_changed(old: &str, new: &str, (at, place): (Option<usize>, Option<usize>), edit: &ProgramEdit) -> bool {
    // A new one takes no shortcut, and leaves one that stands there already.
    let names = edit
        .led()
        .into_iter()
        .chain(edit.led().and(edit.to()).map(|to| to.name.as_str()));
    let ids: BTreeSet<String> = names.map(programs::id).collect();
    let read = |text: &str, at: Option<usize>, shortcut: Option<&str>| {
        let mut root: toml::Table = text.parse().ok()?;
        let mut entries = match root.remove(Section::Programs.name()) {
            Some(Value::Array(entries)) => entries,
            None => Vec::new(),
            Some(_) => return None,
        };
        let entry = at.filter(|at| *at < entries.len()).map(|at| entries.remove(at));
        // Those under its names are its own; what they leave empty says nothing.
        let mut chord = None;
        if let Some(Value::Table(keys)) = root.get_mut(KEYS) {
            for id in &ids {
                let found = keys.remove(id);
                if shortcut.map(programs::id).as_ref() == Some(id) {
                    chord = found;
                }
            }
            if keys.is_empty() {
                root.remove(KEYS);
            }
        }
        let rest = entry.and_then(|entry| match entry {
            Value::Table(mut entry) => {
                entry.remove(NAME);
                entry.remove(COMMAND);
                Some(entry.to_string())
            }
            _ => None,
        });
        // As text: a `nan` elsewhere in the file equals itself there.
        Some((root.to_string(), Value::Array(entries).to_string(), rest, chord))
    };
    let to = edit.to();
    let last = || written(new).len().checked_sub(1);
    let now = to.and_then(|_| place.or_else(last));
    if now.and_then(|now| written(new).into_iter().nth(now)?).as_ref() != to {
        return false;
    }
    let before = read(old, at, edit.of());
    let after = read(new, now, edit.of().and(to).map(|to| to.name.as_str()));
    let (Some(before), Some(after)) = (before, after) else {
        return false;
    };
    let kept = (&before.0, &before.1) == (&after.0, &after.1);
    kept && (at.is_none() || to.is_none() || (before.2, before.3) == (after.2, after.3))
}

/// The name and the command of `program` as they are written.
fn entry_lines(program: &Program) -> (String, String) {
    let text = |text: &str| Value::String(text.to_owned());
    let (name, command) = (text(&program.name), text(&line(&program.command)));
    (format!("{NAME} = {name}"), format!("{COMMAND} = {command}"))
}

impl<'t> File<'t> {
    /// Entry `at` of `[[programs]]`.
    fn program(&self, at: usize) -> Option<&'t dyn TableLike> {
        match self.root.get(Section::Programs.name())? {
            Item::ArrayOfTables(entries) => Some(entries.get(at)?),
            Item::Value(Node::Array(entries)) => Some(entries.get(at)?.as_inline_table()?),
            _ => None,
        }
    }

    fn add_program(&self, program: &Program) -> Option<String> {
        let nl = self.newline;
        let (name, command) = entry_lines(program);
        let section = Section::Programs.name();
        let entry = format!("[[{section}]]{nl}{name}{nl}{command}{nl}");
        let end = match self.root.get(section) {
            None => self.text.len(),
            Some(Item::ArrayOfTables(entries)) => {
                let last = entries.iter().last()?;
                self.line_end(values_end(last).or(Some(last.span()?.end))?)
            }
            Some(Item::Value(Node::Array(entries))) => {
                let items: Vec<_> = entries.iter().filter_map(Node::span).collect();
                let entry = format!("{{ {name}, {command} }}");
                return self.add_item(entries.span()?, &items, &entry, &entry);
            }
            Some(_) => return None,
        };
        let gap = match &self.text[..end] {
            "" => String::new(),
            above if above.ends_with('\n') => nl.to_owned(),
            _ => nl.repeat(2),
        };
        Some(self.splice(end..end, &format!("{gap}{entry}")))
    }

    /// Entry `at` gets `program` in front of it.
    fn put_before(&self, at: usize, program: &Program) -> Option<String> {
        let nl = self.newline;
        let (name, command) = entry_lines(program);
        let (at, new) = match self.root.get(Section::Programs.name())? {
            Item::ArrayOfTables(entries) => {
                let at = self.line_start(entries.get(at)?.span()?.start);
                let section = Section::Programs.name();
                (at, format!("[[{section}]]{nl}{name}{nl}{command}{nl}{nl}"))
            }
            Item::Value(Node::Array(entries)) => (entries.get(at)?.span()?.start, format!("{{ {name}, {command} }}, ")),
            _ => return None,
        };
        Some(self.splice(at..at, &new))
    }

    fn cut_program(&self, at: usize) -> Option<String> {
        match self.root.get(Section::Programs.name())? {
            Item::ArrayOfTables(entries) => self.cut_section(entries.get(at)?),
            Item::Value(Node::Array(entries)) => {
                let items: Vec<_> = entries.iter().filter_map(Node::span).collect();
                Some(self.splice(self.item_cut(&items, at), ""))
            }
            _ => None,
        }
    }

    /// `None` when `entry` has this name.
    fn put_name(&self, entry: &dyn TableLike, name: &str) -> Option<String> {
        let old = entry.get(NAME)?.as_value()?;
        let new = Value::String(name.to_owned());
        (old.as_str().map(str::trim) != Some(name)).then_some(self.splice(old.span()?, &new.to_string()))
    }

    /// A step on the way to `words` as the command of `entry`, `None` at the end of it. A line stays a line and a list
    /// a list, with the comments between its words.
    fn put_command(&self, entry: &dyn TableLike, words: &[String]) -> Option<String> {
        let old = entry.get(COMMAND)?.as_value()?;
        let text = |text: &str| Value::String(text.to_owned()).to_string();
        let Some(list) = old.as_array() else {
            let new = line(words);
            let same = split(old.as_str()?).as_deref() == Some(words);
            return (!same).then_some(self.splice(old.span()?, &text(&new)));
        };
        let items: Vec<_> = list.iter().filter_map(Node::span).collect();
        let differs = list.iter().zip(words).position(|(old, new)| old.as_str() != Some(new));
        if let Some(at) = differs {
            return Some(self.splice(items[at].clone(), &text(&words[at])));
        }
        match words.get(list.len()) {
            Some(word) => self.add_item(list.span()?, &items, &text(word), &text(word)),
            None if list.len() > words.len() => Some(self.splice(self.item_cut(&items, items.len() - 1), "")),
            None => None,
        }
    }

    /// Where the name of the action `id` stands in `[keys]`.
    fn shortcut(&self, id: &str) -> Option<std::ops::Range<usize>> {
        match self.place(KEYS)? {
            Place::Section(table) | Place::Dotted(table) => table.get_key_value(id)?.0.span(),
            Place::Inline(table) => table.get_key_value(id)?.0.span(),
            Place::Absent => None,
        }
    }
}
