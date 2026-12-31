//! A write of the settings page's lists over the text of `config.toml` as it is at that moment (`vm/settings/sheet/steps.rs`):
//! what it relies on is asked of the file, not of what the page last saw, and what it replaces is told for `Undo`.

use toml::Value;
use zookeepr_proto::variables::{Named, Secret};

use super::edit::{Key, ProgramEdit, change, change_many, change_program};
use super::load::{ChangeError, not_edited};
use super::programs::written;
use super::{Config, FILE_NAME, Program};
use crate::vm::programs;
use crate::vm::settings::sheet::Kind;
use crate::vm::settings::sheet::steps::{Changes, Done, For, Write};

/// `text`, whose settings are `now`, after `write`.
pub fn change_sheet(text: &str, now: &Config, write: &Write) -> Result<(String, Done), ChangeError> {
    match write.kind {
        Kind::Variables => variables(text, now, write),
        Kind::Programs => of_programs(text, now, write),
    }
}

fn refuse<T>(why: String) -> Result<T, ChangeError> {
    Err(ChangeError::Refused(why))
}

fn gone(name: &str) -> String {
    format!("{name} is no longer in {FILE_NAME}")
}

fn there(name: &str) -> String {
    format!("{name} is here already")
}

/// The names to change with their new values, or none with those that somebody else has changed since.
fn taken_back(step: &Done, each: bool, now: impl Fn(&str) -> Option<Secret>) -> (Changes, Vec<String>) {
    let changed = |(name, left): &&(String, Option<Secret>)| now(name) != *left;
    let stay: Vec<String> = step.now.iter().filter(changed).map(|(name, _)| name.clone()).collect();
    if !each && !stay.is_empty() {
        return (Changes::new(), stay);
    }
    let back = step.before.iter().filter(|(name, _)| !stay.contains(name));
    (back.cloned().collect(), stay)
}

fn variables(text: &str, now: &Config, write: &Write) -> Result<(String, Done), ChangeError> {
    let spot = &write.spot;
    let (table, empty) = (spot.table(now), Named::new());
    let own = spot.own(now).unwrap_or(&empty);
    // On Windows one variable can stand there in two spellings, of which one is in force.
    let spelled = |name: &str| {
        own.keys()
            .filter(|known| spot.same_name(known, name))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut stay = Vec::new();
    let wanted: Changes = match &write.of {
        For::Fields { of, name, value, .. } => {
            let was = of
                .as_ref()
                .map(|of| own.get(of).ok_or_else(|| ChangeError::Refused(gone(of))));
            let was = was.transpose()?;
            if spelled(name)
                .iter()
                .any(|known| of.as_ref().is_none_or(|of| !spot.same_name(known, of)))
            {
                return refuse(there(name));
            }
            let old = of.iter().filter(|of| *of != name).flat_map(|of| spelled(of));
            let old = old.filter(|known| known != name).map(|known| (known, None));
            let value = value.as_ref().or(was).cloned().unwrap_or_default();
            old.chain([(name.clone(), Some(value))]).collect()
        }
        For::Own(name, _) if !spelled(name).is_empty() => return refuse(there(name)),
        For::Own(name, value) => vec![(name.clone(), Some(value.clone()))],
        For::Remove(name) => spelled(name).into_iter().map(|known| (known, None)).collect(),
        For::Paste { set, .. } => {
            let set = set.iter().map(|(name, value)| (name.clone(), Some(value.clone())));
            set.collect()
        }
        For::Undo(step) => {
            let (back, left) = taken_back(&step.done, step.each, |name| own.get(name).cloned());
            stay = left;
            back
        }
    };
    let wanted: Changes = wanted
        .into_iter()
        .filter(|(name, value)| own.get(name) != value.as_ref())
        .collect();
    // What stands there and is no variable is not the page's to replace: nothing on it shows that.
    let file: toml::Table = text.trim_start_matches('\u{feff}').parse().unwrap_or_default();
    let odd = |name: &str| !own.contains_key(name) && in_table(&file, &table, name);
    if let Some((name, _)) = wanted.iter().find(|(name, value)| value.is_some() && odd(name)) {
        return refuse(format!(
            "{name} is in {FILE_NAME} in a form that can only be changed there"
        ));
    }
    let values: Vec<(&str, Option<Value>)> = wanted
        .iter()
        .map(|(name, value)| {
            let value = value.as_ref().map(|value| Value::String(value.reveal().to_owned()));
            (name.as_str(), value)
        })
        .collect();
    let keys: Vec<_> = values.iter().map(|(name, value)| (*name, value.as_ref())).collect();
    let made = change_many(text, &table, &keys).map_err(not_edited)?;
    let done = Done {
        before: wanted
            .iter()
            .map(|(name, _)| (name.clone(), own.get(name).cloned()))
            .collect(),
        now: wanted,
        stay,
        ..Done::default()
    };
    Ok((made, done))
}

/// Whether the table at `path` has something called `name`.
fn in_table(file: &toml::Table, path: &str, name: &str) -> bool {
    let mut table = Some(file);
    for part in path.splitn(2, '.') {
        table = table.and_then(|table| table.get(part)?.as_table());
    }
    table.is_some_and(|table| table.contains_key(name))
}

/// `text` with `chord` as the shortcut of the program `name`.
fn set_shortcut(text: &str, name: &str, chord: &str) -> Result<String, ChangeError> {
    let (table, value) = ("keys", Value::String(chord.to_owned()));
    let name = &programs::id(name);
    change(text, Key { table, name }, Some(&value)).map_err(not_edited)
}

fn of_programs(text: &str, now: &Config, write: &Write) -> Result<(String, Done), ChangeError> {
    let line = |name: &str| {
        let program = now.programs.iter().find(|program| program.name == name);
        program.map(|program| Secret::new(program.line()))
    };
    // The sheet shows no look: that of the program it stands for stays.
    let typed = |name: &str, line: &Secret, of: Option<&str>| {
        let was = now.programs.iter().find(|program| Some(program.name.as_str()) == of);
        let look = was.map(Program::look).unwrap_or_default();
        let program = Program::typed(name, line.reveal()).map_err(ChangeError::Refused)?;
        Ok::<_, ChangeError>(program.with_look(look))
    };
    let (mut stay, mut shortcut) = (Vec::new(), None);
    let edit = match &write.of {
        For::Fields { of, name, value, .. } => {
            let was = of
                .as_ref()
                .map(|of| line(of).ok_or_else(|| ChangeError::Refused(gone(of))));
            let to = typed(
                name,
                &value.clone().or(was.transpose()?).unwrap_or_default(),
                of.as_deref(),
            )?;
            Some(match of {
                Some(of) => ProgramEdit::Change { name: of.clone(), to },
                None => ProgramEdit::Add(to),
            })
        }
        For::Remove(name) => line(name).map(|_| ProgramEdit::Remove(name.clone())),
        For::Undo(step) => {
            let (back, left) = taken_back(&step.done, false, line);
            stay = left;
            shortcut.clone_from(&step.done.shortcut);
            let old = back.iter().find_map(|(name, value)| Some((name, value.as_ref()?)));
            let new = back
                .iter()
                .find(|(name, value)| value.is_none() && line(name).is_some());
            match (old, new) {
                (Some((old, value)), Some((name, _))) => Some(ProgramEdit::Change {
                    name: name.clone(),
                    to: typed(old, value, Some(name))?,
                }),
                (Some((old, value)), None) => Some(match line(old) {
                    Some(_) if step.done.second => ProgramEdit::Before(typed(old, value, None)?),
                    Some(_) => ProgramEdit::Change {
                        name: old.clone(),
                        to: typed(old, value, Some(old))?,
                    },
                    None => ProgramEdit::Add(typed(old, value, None)?),
                }),
                (None, Some((name, _))) if step.done.kept => Some(ProgramEdit::TakeBack(name.clone())),
                (None, Some((name, _))) => Some(ProgramEdit::Remove(name.clone())),
                (None, None) => None,
            }
        }
        For::Own(..) | For::Paste { .. } => None,
    };
    let Some(edit) = edit else {
        let done = Done {
            stay,
            ..Done::default()
        };
        return Ok((text.to_owned(), done));
    };
    // One that came into force by the step gives way again.
    let back = matches!(&write.of, For::Undo(step) if step.done.second);
    if let Some(why) = edit.refusal(&now.programs).filter(|_| !back) {
        return refuse(why);
    }
    let place = |name: &str| now.programs.iter().position(|program| program.name == name);
    let mut made = match &edit {
        // Behind the other one of its old name it would not count: it goes in front of that.
        ProgramEdit::Change { name, to } if back && place(name) > place(&to.name) => {
            let moved = change_program(text, &ProgramEdit::Before(to.clone())).map_err(not_edited)?;
            let moved = change_program(&moved, &ProgramEdit::Remove(name.clone())).map_err(not_edited)?;
            match now.keys.get(&programs::id(name)) {
                Some(chord) => set_shortcut(&moved, &to.name, chord)?,
                None => moved,
            }
        }
        _ => change_program(text, &edit).map_err(not_edited)?,
    };
    let then = written(&made).into_iter().flatten().collect::<Vec<_>>();
    let lines = |name: &str| {
        let program = then.iter().find(|program| program.name == name);
        program.map(|program| Secret::new(program.line()))
    };
    let names = match &edit {
        ProgramEdit::Add(to) | ProgramEdit::Before(to) => vec![&to.name],
        ProgramEdit::Change { name, to } if *name == to.name => vec![name],
        ProgramEdit::Change { name, to } => vec![name, &to.name],
        ProgramEdit::Remove(name) | ProgramEdit::TakeBack(name) => vec![name],
    };
    let after: Changes = names
        .into_iter()
        .map(|name| (name.clone(), lines(name)))
        .filter(|(name, to)| line(name) != *to)
        .collect();
    let left = match &edit {
        ProgramEdit::Change { name, to } if *name != to.name => Some(name),
        ProgramEdit::Remove(name) => Some(name),
        _ => None,
    };
    let second = left.is_some_and(|name| lines(name).is_some());
    // The one whose shortcut comes back: it is there again, or the other one has its old name.
    let of = match &edit {
        ProgramEdit::Add(to) | ProgramEdit::Before(to) => Some(&to.name),
        ProgramEdit::Change { name, .. } => Some(name),
        ProgramEdit::Remove(_) | ProgramEdit::TakeBack(_) => None,
    };
    if let (Some(name), Some(chord)) = (of, &shortcut) {
        // Its shortcut may have found another use.
        let id = programs::id(name);
        let free = matches!(edit, ProgramEdit::Change { .. }) || !now.keys.contains_key(&id);
        if free && !now.keys.values().any(|used| used == chord) {
            made = set_shortcut(&made, name, chord)?;
        }
    }
    let chord = |name: &str| now.keys.get(&programs::id(name)).cloned();
    let lost = match &edit {
        ProgramEdit::Remove(name) => chord(name),
        ProgramEdit::Change { name, to } if *name != to.name => chord(&to.name),
        _ => None,
    };
    let done = Done {
        before: after.iter().map(|(name, _)| (name.clone(), line(name))).collect(),
        now: after,
        shortcut: lost,
        kept: matches!(&edit, ProgramEdit::Add(to) if chord(&to.name).is_some()),
        second,
        stay,
    };
    Ok((made, done))
}
