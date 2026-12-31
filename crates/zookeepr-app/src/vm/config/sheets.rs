//! A write of the settings page's lists over the text of `config.toml` as it is at that moment (`vm/settings/sheet/steps.rs`):
//! what it relies on is asked of the file, not of what the page last saw, and what it replaces is told for `Undo`.

use toml::Value;
use zookeepr_proto::variables::{Named, Secret};

use super::edit::{Key, ProgramEdit, change, change_many, change_program};
use super::load::{ChangeError, not_edited};
use super::programs::written;
use super::{Config, FILE_NAME};
use crate::vm::programs;
use crate::vm::settings::sheet::Kind;
use crate::vm::settings::sheet::steps::{Changes, Done, For, Removed, Write};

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

pub(super) fn gone(name: &str) -> String {
    format!("{name} is no longer in {FILE_NAME}")
}

fn there(name: &str) -> String {
    format!("{name} is here already")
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
        For::Put { of, name, value } => {
            let was = of
                .as_ref()
                .map(|of| own.get(of).ok_or_else(|| ChangeError::Refused(gone(of))));
            let was = was.transpose()?;
            let another = |known: &String| of.as_ref().is_none_or(|of| !spot.same_name(known, of));
            if spelled(name).iter().any(another) {
                return refuse(there(name));
            }
            let old = of.iter().filter(|of| *of != name).flat_map(|of| spelled(of));
            let old = old.filter(|known| known != name).map(|known| (known, None));
            let value = value.as_ref().or(was).cloned().unwrap_or_default();
            old.chain([(name.clone(), Some(value))]).collect()
        }
        For::Remove(name) => spelled(name).into_iter().map(|known| (known, None)).collect(),
        For::Paste { set, .. } => {
            let set = set.iter().map(|(name, value)| (name.clone(), Some(value.clone())));
            set.collect()
        }
        For::Undo(done) => {
            // Each for itself; what somebody else has changed since stays.
            let changed = |(name, left): &&(String, Option<Secret>)| own.get(name) != left.as_ref();
            stay = done.now.iter().filter(changed).map(|(name, _)| name.clone()).collect();
            let back = done.before.iter().filter(|(name, _)| !stay.contains(name));
            back.cloned().collect()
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

/// `Remove` of a program and its `Undo`; the Edit window writes the rest ([`ProgramEdit`]).
fn of_programs(text: &str, now: &Config, write: &Write) -> Result<(String, Done), ChangeError> {
    let named = |name: &str| now.programs.iter().find(|program| program.name == name);
    match &write.of {
        For::Remove(name) => {
            let program = named(name).ok_or_else(|| ChangeError::Refused(gone(name)))?;
            let made = change_program(text, &ProgramEdit::Remove(name.clone())).map_err(not_edited)?;
            let removed = Removed {
                program: program.clone(),
                shortcut: now.keys.get(&programs::id(name)).cloned(),
            };
            // Another one of its name comes into force where the file has two.
            let left = written(&made)
                .into_iter()
                .flatten()
                .find(|program| program.name == *name);
            let done = Done {
                now: vec![(name.clone(), left.map(|program| Secret::new(program.line())))],
                removed: Some(removed),
                ..Done::default()
            };
            Ok((made, done))
        }
        For::Undo(Done {
            removed: Some(Removed { program, shortcut }),
            now: left,
            ..
        }) => {
            let name = &program.name;
            let there_now = named(name).map(|program| Secret::new(program.line()));
            if left.iter().any(|(_, left)| *left != there_now) {
                let done = Done {
                    stay: vec![name.clone()],
                    ..Done::default()
                };
                return Ok((text.to_owned(), done));
            }
            let back = match there_now {
                Some(_) => ProgramEdit::Before(program.clone()),
                None => ProgramEdit::Add(program.clone()),
            };
            let mut made = change_program(text, &back).map_err(not_edited)?;
            let id = programs::id(name);
            // Its shortcut may have found another use.
            let free = |chord: &&String| !now.keys.contains_key(&id) && !now.keys.values().any(|used| used == *chord);
            if let Some(chord) = shortcut.as_ref().filter(free) {
                let (table, value) = ("keys", Value::String(chord.clone()));
                made = change(&made, Key { table, name: &id }, Some(&value)).map_err(not_edited)?;
            }
            let done = Done {
                now: vec![(name.clone(), Some(Secret::new(program.line())))],
                ..Done::default()
            };
            Ok((made, done))
        }
        _ => Ok((text.to_owned(), Done::default())),
    }
}
