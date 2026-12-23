//! The settings page (AC-CONFIG-07..14): what stands on it, how a value reads, what a control asks for and where the
//! keys move the focus. `config.toml` is the only store: a [`Page`] is built from it as it was last read and asks for
//! changes of one key at a time ([`Act::Set`], [`Act::Show`]); `ui/settings.rs` paints it and `ui/root/settings.rs`
//! runs what it asks for.

pub mod catalog;
pub mod shortcuts;

use std::collections::BTreeMap;

use toml::Value;

use crate::vm::config::keys::{self, Kind, Word};
use crate::vm::config::{Config, Problem, keys_path, same_env};
use crate::vm::keymap::Keymap;
use crate::vm::wsl_id;
use catalog::{Entry, SECTIONS, SHORTCUTS, SHORTCUTS_ABOUT};

/// `copy.settings_title`.
pub const TITLE: &str = "Settings";
/// `copy.settings_links`: action ids and what the page calls them.
pub const LINKS: [(&str, &str); 4] = [
    ("config.open", "Open config"),
    ("skills.open", "Agents"),
    ("errors.open", "Errors"),
    ("logs.open", "Open logs folder"),
];
pub const CLOSE_ID: &str = "settings.close";
/// A shell's or Codex's `"auto"`.
const AUTOMATIC: &str = "Automatic";
const AUTO: &str = "auto";
/// The list the environments' switches change.
pub const HIDDEN: &str = "environments.hidden";
/// The most characters of a path its field shows.
const SHOWN_PATH: usize = 22;
const MIB: f64 = 1_048_576.0;

/// A key that moves the focus on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
}

impl Step {
    /// The key named by a GPUI keystroke; chords with modifiers are not the page's (`plain = false`).
    pub fn parse(key: &str, plain: bool) -> Option<Step> {
        match key {
            _ if !plain => None,
            "up" => Some(Step::Up),
            "down" => Some(Step::Down),
            "left" => Some(Step::Left),
            "right" => Some(Step::Right),
            "home" => Some(Step::First),
            "end" => Some(Step::Last),
            _ => None,
        }
    }
}

/// What a control asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Nothing: it is chosen already.
    Keep,
    Close,
    /// Run this action.
    Run(&'static str),
    /// Write the key; `None` resets it.
    Set {
        path: String,
        value: Option<Value>,
    },
    /// Show the environment `id`, or hide it.
    Show {
        id: String,
        shown: bool,
    },
    /// Type a value for the key, starting from this text.
    Edit {
        path: &'static str,
        text: String,
    },
    /// Press the new shortcut of this action.
    Record(&'static str),
}

/// How a control is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Switch(bool),
    /// One word of a choice.
    Word {
        chosen: bool,
    },
    /// A value one can type or press anew; `set` is false for a stand-in text.
    Field {
        set: bool,
    },
    Button,
}

/// One control: a focus stop with element id `id`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub id: String,
    /// The text on it.
    pub label: String,
    /// The accessible name: what it changes and its whole value.
    pub name: String,
    pub look: Look,
    /// `None` while the file is broken.
    pub act: Option<Act>,
}

/// One setting, environment or action.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The dotted path of its key; for an environment that of the list, with the id behind it.
    pub id: String,
    pub title: String,
    pub about: Option<String>,
    /// What is wrong with the key in the file.
    pub problem: Option<String>,
    pub cells: Vec<Cell>,
    pub reset: Option<Cell>,
}

impl Row {
    /// Its focus stops, from left to right.
    fn stops(&self) -> impl Iterator<Item = &Cell> {
        self.cells.iter().chain(&self.reset).filter(|cell| cell.act.is_some())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub about: Option<&'static str>,
    pub rows: Vec<Row>,
}

/// What the page is built from.
pub struct Input<'a> {
    pub config: &'a Config,
    /// Whether the file sets the key at a path.
    pub is_set: &'a dyn Fn(&str) -> bool,
    pub problems: &'a [Problem],
    /// Why the whole file is unusable.
    pub broken: Option<&'a Problem>,
    /// The ids of the WSL environments found.
    pub distros: &'a [String],
    /// Every action's id and title.
    pub actions: &'a [(&'static str, &'static str)],
    pub keymap: &'a Keymap,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Why nothing can be changed here now.
    pub broken: Option<String>,
    pub close: Cell,
    pub links: Vec<Cell>,
    pub sections: Vec<Section>,
}

/// The value at the dotted `path` of `config`.
fn value_at(config: &toml::Table, path: &str) -> Option<Value> {
    let (first, rest) = path
        .split_once('.')
        .map_or((path, None), |(first, rest)| (first, Some(rest)));
    let value = config.get(first)?;
    match rest {
        Some(rest) => value_at(value.as_table()?, rest),
        None => Some(value.clone()),
    }
}

/// `path` cut in the middle to at most `max` characters: its start names the disk, its end the program.
pub fn cut_middle(path: &str, max: usize) -> String {
    let count = path.chars().count();
    if count <= max {
        return path.to_owned();
    }
    let kept = max.saturating_sub(1);
    let start = kept / 3;
    let head: String = path.chars().take(start).collect();
    let tail: String = path.chars().skip(count - (kept - start)).collect();
    format!("{head}…{tail}")
}

/// `n` with at most two decimals and none it does not need.
fn number(n: f64) -> String {
    let text = format!("{n:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn word_label(word: Word) -> String {
    match word {
        Word::Text(AUTO) => AUTOMATIC.to_owned(),
        Word::Text(text) => {
            let mut chars = text.chars();
            chars
                .next()
                .map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        }
        Word::Flag(true) => "On".to_owned(),
        Word::Flag(false) => "Off".to_owned(),
    }
}

/// How the key's numbers are counted on the page.
fn unit(path: &str) -> &'static str {
    match path {
        "terminal.font_size" => " px",
        "terminal.scrollback_max_bytes" => " MiB",
        _ => "",
    }
}

/// A number of the key at `path` as its field shows it, without its unit.
fn shown_number(path: &str, value: &Value) -> String {
    match value {
        Value::Integer(n) if unit(path) == " MiB" => number(*n as f64 / MIB),
        Value::Integer(n) => n.to_string(),
        Value::Float(n) => number(*n),
        other => other.to_string(),
    }
}

/// `value` of the key at `path` in words.
fn shown(path: &str, kind: Kind, value: &Value) -> String {
    match (kind, value) {
        (Kind::Switch, value) => word_label(Word::Flag(value.as_bool() == Some(true))),
        (Kind::Choice(words), value) => words
            .iter()
            .find(|word| word.value() == *value)
            .map_or_else(|| value.to_string(), |word| word_label(*word)),
        (Kind::Whole { .. } | Kind::Decimal { .. }, value) => format!("{}{}", shown_number(path, value), unit(path)),
        // A path is its field's to show.
        (Kind::Shell, _) => AUTOMATIC.to_owned(),
        (Kind::Environments, _) => "all shown".to_owned(),
    }
}

/// The value `text`, typed into the field of the key at `path`, means; the error says what it takes. Empty resets a
/// shell to automatic.
pub fn typed(path: &str, text: &str) -> Result<Value, String> {
    let text = text.trim();
    let kind = keys::find(path).map(|setting| setting.kind);
    let range = |min: f64, max: f64| {
        (
            min,
            max,
            format!("Enter a number from {} to {}", number(min), number(max)),
        )
    };
    // A decimal comma is a decimal point.
    let decimal = text.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite());
    match kind {
        Some(Kind::Whole { max, .. }) if unit(path) == " MiB" => {
            let (min, max, error) = range(0.0, max as f64 / MIB);
            let n = decimal.filter(|n| (min..=max).contains(n)).ok_or(error)?;
            Ok(Value::Integer((n * MIB).round() as i64))
        }
        Some(Kind::Whole { min, max }) => match text.parse::<i64>() {
            Ok(n) if (min..=max).contains(&n) => Ok(Value::Integer(n)),
            _ => Err(format!("Enter a whole number from {min} to {max}")),
        },
        Some(Kind::Decimal { min, max }) => {
            let (min, max, error) = range(min, max);
            Ok(Value::Float(decimal.filter(|n| (min..=max).contains(n)).ok_or(error)?))
        }
        _ if text.is_empty() => Ok(Value::String(AUTO.to_owned())),
        _ => Ok(Value::String(text.to_owned())),
    }
}

/// What a `text` typed for `path` over `before`, the field's text when typing began, asks for: nothing when it was
/// left as it was, though the file may hold a finer number.
pub fn entered(path: &str, before: &str, text: &str) -> Result<Option<Act>, String> {
    if before == text.trim() {
        return Ok(None);
    }
    let value = Some(typed(path, text)?);
    let path = path.to_owned();
    Ok(Some(Act::Set { path, value }))
}

impl Page {
    pub fn build(input: &Input<'_>) -> Page {
        let tables = |config: &Config| toml::Table::try_from(config).unwrap_or_default();
        let builder = Builder {
            input,
            now: tables(input.config),
            defaults: tables(&Config::default()),
            default_keys: Keymap::defaults(),
            problems: input
                .problems
                .iter()
                .filter_map(|p| Some((p.key.as_deref()?, format!("{}. {}.", p.what, p.instead))))
                .collect(),
        };
        let mut sections: Vec<Section> = SECTIONS
            .iter()
            .map(|section| Section {
                title: section.title,
                about: None,
                rows: section.entries.iter().flat_map(|entry| builder.rows(entry)).collect(),
            })
            .collect();
        sections.push(Section {
            title: SHORTCUTS,
            about: Some(SHORTCUTS_ABOUT),
            rows: input
                .actions
                .iter()
                .map(|(id, title)| builder.shortcut(id, title))
                .collect(),
        });
        Page {
            broken: input.broken.map(ToString::to_string),
            close: Cell {
                id: CLOSE_ID.to_owned(),
                label: String::new(),
                name: "Close settings".to_owned(),
                look: Look::Button,
                act: Some(Act::Close),
            },
            links: LINKS
                .into_iter()
                .map(|(action, label)| Cell {
                    id: format!("settings.link:{action}"),
                    label: label.to_owned(),
                    name: label.to_owned(),
                    look: Look::Button,
                    act: Some(Act::Run(action)),
                })
                .collect(),
            sections,
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.sections.iter().flat_map(|section| &section.rows)
    }

    /// The focus stops, line by line.
    fn lines(&self) -> Vec<Vec<&Cell>> {
        let head = [vec![&self.close], self.links.iter().collect()];
        let rows = self.rows().map(|row| row.stops().collect());
        head.into_iter()
            .chain(rows)
            .filter(|line: &Vec<&Cell>| !line.is_empty())
            .collect()
    }

    /// Every focus stop's element id, in Tab order.
    pub fn stops(&self) -> Vec<&str> {
        self.lines()
            .into_iter()
            .flatten()
            .map(|cell| cell.id.as_str())
            .collect()
    }

    /// Where the page's focus goes when it opens: the first control of the first setting, else the first link.
    pub fn first_stop(&self) -> Option<&str> {
        let lines = self.lines();
        let line = lines.get(2).or(lines.get(1))?;
        line.first().map(|cell| cell.id.as_str())
    }

    /// The stop that takes the focus of the vanished `stop` (a pressed Reset): the first of its row, or of the next
    /// row that has one.
    pub fn stand_in(&self, stop: &str) -> Option<&str> {
        let gone = |row: &&Row| stop.split_once(':').is_none_or(|(_, id)| id != row.id);
        let cell = self.rows().skip_while(gone).find_map(|row| row.stops().next());
        cell.map(|cell| cell.id.as_str()).or_else(|| self.first_stop())
    }

    /// Where `key` moves the focus from `stop`: up and down by line, left and right within one.
    pub fn moved(&self, stop: &str, key: Step) -> Option<&str> {
        let lines = self.lines();
        let (line, at) = lines
            .iter()
            .enumerate()
            .find_map(|(i, line)| Some((i, line.iter().position(|cell| cell.id == stop)?)))?;
        let to = match key {
            Step::Up => lines[line.checked_sub(1)?].first(),
            Step::Down => lines.get(line + 1)?.first(),
            Step::Left => lines[line].get(at.checked_sub(1)?),
            Step::Right => lines[line].get(at + 1),
            Step::First => lines.first()?.first(),
            Step::Last => lines.last()?.first(),
        };
        to.map(|cell| cell.id.as_str())
    }

    /// The control with element id `stop`.
    pub fn cell(&self, stop: &str) -> Option<&Cell> {
        self.lines().into_iter().flatten().find(|cell| cell.id == stop)
    }
}

struct Builder<'a> {
    input: &'a Input<'a>,
    now: toml::Table,
    defaults: toml::Table,
    default_keys: Keymap,
    /// By the path of the key each is about.
    problems: BTreeMap<&'a str, String>,
}

impl Builder<'_> {
    /// `act` while the file can be written.
    fn act(&self, act: Act) -> Option<Act> {
        self.input.broken.is_none().then_some(act)
    }

    /// `Reset` while the file sets the key to something else than its default.
    fn reset(&self, path: &str, title: &str, changed: bool) -> Option<Cell> {
        let set = (self.input.is_set)(path) && changed || self.problems.contains_key(path);
        set.then(|| Cell {
            id: format!("settings.reset:{path}"),
            label: "Reset".to_owned(),
            name: format!("Reset {title}"),
            look: Look::Button,
            act: self.act(Act::Set {
                path: path.to_owned(),
                value: None,
            }),
        })
    }

    /// The row of `entry`, and one for each environment below its list.
    fn rows(&self, entry: &Entry) -> Vec<Row> {
        let path = entry.path;
        let (Some(setting), Some(value), Some(default)) = (
            keys::find(path),
            value_at(&self.now, path),
            value_at(&self.defaults, path),
        ) else {
            return Vec::new();
        };
        let default_text = shown(path, setting.kind, &default);
        let row = Row {
            id: path.to_owned(),
            title: entry.title.to_owned(),
            about: Some(format!("{} Default: {default_text}.{}", entry.about, entry.from.text())),
            problem: self.problems.get(path).cloned(),
            cells: self.cells(entry, setting.kind, &value),
            reset: self.reset(path, entry.title, value != default),
        };
        let mut rows = vec![row];
        if setting.kind == Kind::Environments {
            rows.extend(self.environments());
        }
        rows
    }

    fn set(&self, path: &str, value: Value) -> Option<Act> {
        self.act(Act::Set {
            path: path.to_owned(),
            value: Some(value),
        })
    }

    fn cells(&self, entry: &Entry, kind: Kind, value: &Value) -> Vec<Cell> {
        let path = entry.path;
        let id = format!("settings.control:{path}");
        let text = shown(path, kind, value);
        let field = |id: String, label: String, name: String, set: bool, text: String| Cell {
            id,
            label,
            name,
            look: Look::Field { set },
            act: self.act(Act::Edit { path, text }),
        };
        match kind {
            Kind::Switch => {
                let on = value.as_bool() == Some(true);
                vec![Cell {
                    id,
                    label: text,
                    name: entry.title.to_owned(),
                    look: Look::Switch(on),
                    act: self.set(path, Value::Boolean(!on)),
                }]
            }
            Kind::Whole { .. } | Kind::Decimal { .. } => {
                let name = format!("{}: {text}", entry.title);
                vec![field(id, text, name, true, shown_number(path, value))]
            }
            Kind::Choice(words) => words
                .iter()
                .enumerate()
                .map(|(i, word)| self.word(entry, i, word_label(*word), word.value(), value))
                .collect(),
            Kind::Shell => {
                let own = value.as_str().filter(|text| *text != AUTO);
                let automatic = self.word(entry, 0, AUTOMATIC.to_owned(), Value::String(AUTO.to_owned()), value);
                let label = own.map_or_else(|| "Path".to_owned(), |path| cut_middle(path, SHOWN_PATH));
                let name = format!(
                    "{} path{}",
                    entry.title,
                    own.map(|p| format!(": {p}")).unwrap_or_default()
                );
                let text = own.unwrap_or_default().to_owned();
                vec![automatic, field(id, label, name, own.is_some(), text)]
            }
            Kind::Environments => Vec::new(),
        }
    }

    /// Word `i` of a choice, which sets `value`; `now` is the one in force.
    fn word(&self, entry: &Entry, i: usize, label: String, value: Value, now: &Value) -> Cell {
        let chosen = value == *now;
        Cell {
            id: format!("settings.choice.{i}:{}", entry.path),
            name: format!("{}: {label}", entry.title),
            label,
            look: Look::Word { chosen },
            act: if chosen {
                self.act(Act::Keep)
            } else {
                self.set(entry.path, value)
            },
        }
    }

    /// A switch for every environment found, then for every other id the list holds.
    fn environments(&self) -> Vec<Row> {
        let environments = &self.input.config.environments;
        let (distros, hidden) = (self.input.distros, &environments.hidden);
        let found = distros.iter().map(|id| (id, None));
        let gone = hidden.iter().enumerate().filter(|(i, id)| {
            let mut before = distros.iter().chain(&hidden[..*i]);
            !before.any(|other| same_env(other, id))
        });
        let gone = gone.map(|(_, id)| (id, Some("Not found on this computer.".to_owned())));
        found
            .chain(gone)
            .map(|(id, about)| {
                let title = wsl_id::distro_of(id).unwrap_or(id).to_owned();
                let is_hidden = environments.is_hidden(id);
                Row {
                    id: format!("{HIDDEN}:{id}"),
                    about,
                    problem: None,
                    cells: vec![Cell {
                        id: format!("settings.control:{HIDDEN}:{id}"),
                        label: if is_hidden { "Hidden" } else { "Shown" }.to_owned(),
                        name: format!("Show {title}"),
                        look: Look::Switch(!is_hidden),
                        act: self.act(Act::Show {
                            id: id.clone(),
                            shown: is_hidden,
                        }),
                    }],
                    title,
                    reset: None,
                }
            })
            .collect()
    }

    fn shortcut(&self, action: &'static str, title: &str) -> Row {
        let path = keys_path(action);
        let title = shortcuts::plain_title(title);
        let now = shortcuts::shown(self.input.keymap, action);
        let default = shortcuts::shown(&self.default_keys, action);
        let changed = now != default;
        let mut cells = vec![Cell {
            id: format!("settings.control:{path}"),
            label: now.clone().unwrap_or_else(|| shortcuts::NONE_LABEL.to_owned()),
            name: format!("{title}: {}", now.as_deref().unwrap_or("no shortcut")),
            look: Look::Field { set: now.is_some() },
            act: self.act(Act::Record(action)),
        }];
        if now.is_some() {
            cells.push(Cell {
                id: format!("settings.none:{path}"),
                label: shortcuts::NONE_LABEL.to_owned(),
                name: format!("No shortcut for {title}"),
                look: Look::Button,
                act: self.set(&path, Value::String(crate::vm::keymap::NONE.to_owned())),
            });
        }
        Row {
            about: changed.then(|| format!("Default: {}.", default.as_deref().unwrap_or("none"))),
            problem: self.problems.get(path.as_str()).cloned(),
            cells,
            reset: self.reset(&path, title, changed),
            title: title.to_owned(),
            id: path,
        }
    }
}
