//! Reads the text of `config.toml` key by key: a wrong value falls back alone, to the value in force before, and
//! every problem says its line, what is wrong and what applies instead (AC-CONFIG-01, AC-CONFIG-02).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use toml::Value;
use toml::de::{DeTable, DeValue};

use super::{Config, FILE_NAME, Section, keys};
use crate::vm::keymap::{ALLOWED_CHORDS, Keymap, KeymapWarning};
use crate::vm::programs;

/// The most characters of a wrong value a problem shows.
const SHOWN_VALUE: usize = 40;
pub(super) const IGNORED: &str = "It is ignored";

/// Something in `config.toml` that does not apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line; `None` when the file as a whole is meant.
    pub line: Option<usize>,
    /// The dotted path of the key it is about (`usage.claude.poll`, `keys.tab.new`).
    pub key: Option<String>,
    pub what: String,
    /// What applies instead.
    pub instead: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(FILE_NAME)?;
        if let Some(line) = self.line {
            write!(f, ", line {line}")?;
        }
        write!(f, ": {}. {}.", self.what, self.instead)
    }
}

/// A file that parses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub config: Config,
    /// In file order.
    pub problems: Vec<Problem>,
    /// The dotted path of every known key the file sets.
    pub set: BTreeSet<String>,
}

/// Why `text` does not parse: the line and TOML's reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unparsable {
    pub line: Option<usize>,
    pub what: String,
}

/// Checks `text` over `before`, the settings in force; `actions` lists every action id `[keys]` may name beside those of
/// the file's own programs.
pub fn check(text: &str, before: &Config, actions: &[&'static str]) -> Result<Checked, Unparsable> {
    let file = DeTable::parse(text).map_err(|e| Unparsable {
        line: e.span().map(|span| line_of(text, span.start)),
        what: format!("this line cannot be read ({})", e.message()),
    })?;
    let mut walk = Walk {
        text,
        actions: actions.to_vec(),
        problems: Vec::new(),
        set: BTreeSet::new(),
    };
    let entries = file.get_ref().get(Section::Programs.name());
    let programs = entries.map(|entries| walk.programs(entries)).unwrap_or_default();
    walk.actions.extend(programs.iter().map(programs::action));
    let mut table = table_of(&Config::default());
    walk.section(file.get_ref(), "", &mut table, &table_of(before));
    // Every leaf was checked against its kind, so the schema takes the table (`fast_config` proves it per key).
    let config: Config = table.try_into().map_err(|e: toml::de::Error| Unparsable {
        line: None,
        what: e.message().to_owned(),
    })?;
    walk.problems.sort_by_key(|(at, _)| *at);
    Ok(Checked {
        config: Config { programs, ..config },
        problems: walk.problems.into_iter().map(|(_, problem)| problem).collect(),
        set: walk.set,
    })
}

fn table_of(config: &Config) -> toml::Table {
    toml::Table::try_from(config).unwrap_or_default()
}

pub(super) fn line_of(text: &str, at: usize) -> usize {
    1 + text.as_bytes().iter().take(at).filter(|b| **b == b'\n').count()
}

pub(super) struct Walk<'a> {
    text: &'a str,
    actions: Vec<&'static str>,
    /// With the byte offset each is about.
    problems: Vec<(usize, Problem)>,
    set: BTreeSet<String>,
}

impl Walk<'_> {
    pub(super) fn report(&mut self, at: usize, key: Option<String>, what: String, instead: String) {
        let problem = Problem {
            line: Some(line_of(self.text, at)),
            key,
            what,
            instead,
        };
        self.problems.push((at, problem));
    }

    /// Puts what `file` sets into `out` (the defaults of the table at `path`), or the value of `before` where the
    /// file's is wrong.
    pub(super) fn section(&mut self, file: &DeTable<'_>, path: &str, out: &mut toml::Table, before: &toml::Table) {
        for (name, value) in file {
            let at = name.span().start;
            let name: &str = name.get_ref();
            let key = if path.is_empty() {
                name.to_owned()
            } else {
                format!("{path}.{name}")
            };
            if key == keys::OS_TOASTS
                && let DeValue::Boolean(on) = value.get_ref()
            {
                // No mistake of the user's, so nothing is told.
                if !on && !file.contains_key("show") {
                    out.insert("show".to_owned(), Value::from("off"));
                    self.set.insert(keys::SHOW.to_owned());
                }
                continue;
            }
            let Some(slot) = out.get_mut(name) else {
                let what = match (path.is_empty(), value.get_ref().is_table()) {
                    (_, true) => format!("there is no section [{key}]"),
                    (true, false) => format!("{name} stands outside every section"),
                    (false, false) => format!("there is no setting {name} in [{path}]"),
                };
                self.report(at, None, what, IGNORED.to_owned());
                continue;
            };
            if key == Section::Programs.name() {
                // Read before the rest: `[keys]` may name them.
                continue;
            }
            let old = before.get(name);
            match (slot, value.get_ref()) {
                (Value::Table(slot), DeValue::Table(file)) if key == Section::Keys.name() => {
                    self.keys(file, slot, old.and_then(Value::as_table));
                }
                (Value::Table(slot), DeValue::Table(file)) if key == Section::Servers.name() => {
                    self.servers(file, slot)
                }
                (Value::Table(slot), DeValue::Table(file)) if key == Section::Environments.name() => {
                    self.environments(file, slot, old.and_then(Value::as_table));
                }
                (Value::Table(slot), DeValue::Table(file)) if key == Section::Variables.name() => {
                    self.variables(file, &key, slot);
                }
                (Value::Table(slot), DeValue::Table(file))
                    if [Section::ProjectVariables, Section::WorktreeVariables]
                        .map(Section::name)
                        .contains(&&*key) =>
                {
                    self.places(file, &key, slot);
                }
                (Value::Table(slot), DeValue::Table(file)) => {
                    let empty = toml::Table::new();
                    self.section(file, &key, slot, old.and_then(Value::as_table).unwrap_or(&empty));
                }
                (slot @ Value::Table(_), other) => {
                    let what = format!("{name} must be a section, not {}", self.shown(other, value.span()));
                    if let Some(old) = old {
                        *slot = old.clone();
                    }
                    self.report(at, None, what, "Its settings stay as they were".to_owned());
                }
                (slot, other) => {
                    self.set.insert(key.clone());
                    let new = match other {
                        DeValue::Table(_) => Some(Value::Table(toml::Table::new())),
                        _ => self.value(value.span()),
                    };
                    let wrong = keys::find(&key).and_then(|s| s.kind.wrong(new.as_ref()));
                    match (wrong, new) {
                        (None, Some(new)) => *slot = new,
                        (wrong, _) => {
                            if let Some(old) = old {
                                *slot = old.clone();
                            }
                            let instead = format!("Using {slot}");
                            let must = wrong.unwrap_or_default();
                            let what = format!("{name} {must}, not {}", self.shown(other, value.span()));
                            self.report(at, Some(key), what, instead);
                        }
                    }
                }
            }
        }
    }

    /// The value written at `span`; `None` when TOML's own types cannot hold it.
    fn value(&self, span: Range<usize>) -> Option<Value> {
        let written = self.text.get(span)?;
        format!("v = {written}").parse::<toml::Table>().ok()?.remove("v")
    }

    /// The value written at `span` as a problem quotes it.
    fn shown(&self, value: &DeValue<'_>, span: Range<usize>) -> String {
        if value.is_table() {
            return "a section".to_owned();
        }
        let written = self.text.get(span).unwrap_or_default();
        let mut line = written.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((cut, _)) = line.char_indices().nth(SHOWN_VALUE) {
            line.truncate(cut);
            line.push('…');
        }
        line
    }

    /// `[keys]`: action id = chord. A chord that is none, or that D29 leaves to the terminal, falls back to the
    /// action's shortcut before.
    fn keys(&mut self, file: &DeTable<'_>, out: &mut toml::Table, before: Option<&toml::Table>) {
        let before = |action: &str| before?.get(action)?.as_str().map(str::to_owned);
        let mut at = BTreeMap::new();
        let mut chords = BTreeMap::new();
        // What is wrong, by action, until the chords in force are known.
        let mut refused: Vec<(String, String)> = Vec::new();
        for (name, value) in file {
            let action: &str = name.get_ref();
            at.insert(action.to_owned(), name.span().start);
            if let Some(chord) = value.get_ref().as_str() {
                self.set.insert(keys_path(action));
                chords.insert(action.to_owned(), chord.to_owned());
                continue;
            }
            let what = match value.get_ref().as_table().and_then(|t| t.keys().next()) {
                Some(rest) => format!("an action needs quotes, such as \"{action}.{}\"", rest.get_ref()),
                None => format!(
                    "\"{action}\" must be a shortcut such as \"Ctrl+Shift+Y\", not {}",
                    self.shown(value.get_ref(), value.span())
                ),
            };
            refused.push((action.to_owned(), what));
        }
        for warning in Keymap::from_config(&chords, self.actions.iter().copied()).1 {
            match warning {
                KeymapWarning::BadChord { action, value } => {
                    let what = format!("\"{value}\" is not a shortcut for \"{action}\"");
                    refused.push((action, what));
                }
                KeymapWarning::NotGlobal { action, chord } => {
                    let what = format!("{chord} cannot be the shortcut for \"{action}\": {ALLOWED_CHORDS}");
                    refused.push((action, what));
                }
                KeymapWarning::UnknownAction(action) => {
                    let what = format!("there is no action \"{action}\"");
                    let key = Some(keys_path(&action));
                    self.report(at.get(&action).copied().unwrap_or(0), key, what, IGNORED.to_owned());
                }
                KeymapWarning::Conflict { .. } => {}
            }
        }
        for (action, _) in &refused {
            match before(action) {
                Some(chord) => chords.insert(action.clone(), chord),
                None => chords.remove(action),
            };
        }
        let (keymap, warnings) = Keymap::from_config(&chords, self.actions.iter().copied());
        for (action, what) in refused {
            let instead = match keymap.chord_for(&action) {
                Some(chord) => format!("Using {chord}"),
                None => IGNORED.to_owned(),
            };
            let key = Some(keys_path(&action));
            self.report(at.get(&action).copied().unwrap_or(0), key, what, instead);
        }
        for warning in warnings {
            if let KeymapWarning::Conflict { chord, kept, dropped } = warning {
                let (named, offset) = match (at.get(dropped), at.get(kept)) {
                    (Some(offset), _) => (dropped, *offset),
                    (None, Some(offset)) => (kept, *offset),
                    (None, None) => continue,
                };
                let what = format!("{chord} is wanted by both \"{kept}\" and \"{dropped}\"");
                self.report(offset, Some(keys_path(named)), what, format!("\"{kept}\" has it"));
            }
        }
        out.extend(chords.into_iter().map(|(action, chord)| (action, Value::String(chord))));
    }
}

/// The dotted path [`Checked::set`] and [`Problem::key`] name the shortcut of `action` by.
pub fn keys_path(action: &str) -> String {
    format!("{}.{action}", Section::Keys.name())
}
