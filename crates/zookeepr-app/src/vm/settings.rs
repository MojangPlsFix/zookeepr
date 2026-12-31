//! The settings page (AC-CONFIG-07..14): what stands on it, how a value reads, what a control asks for and where the
//! keys move the focus. `config.toml` is the only store: a [`Page`] is built from it as it was last read and asks for
//! changes of one key at a time ([`Act::Set`], [`Act::Show`]). What of it is in view, one category or what a search
//! finds, is [`shown::Shown`]'s; `ui/settings.rs` paints that and `ui/root/settings.rs` runs what a control asks for.

pub mod agent;
pub mod catalog;
mod environments;
pub use environments::{PC, PC_TOLD, Pc};
pub mod select;
pub mod sheet;
pub mod shortcuts;
pub mod shown;

use std::collections::BTreeMap;

use toml::Value;

use crate::vm::about::{About, COPY, NEWS};
use crate::vm::config::keys::{self, Kind, Word};
use crate::vm::config::{Config, Problem, Show, keys_path};
use crate::vm::keymap::Keymap;
use crate::vm::programs;
use crate::vm::rail::{EnvState, NativeOs};
use crate::vm::server_state::ServerBanner;
use crate::vm::sounds::{self, Ask, Moment};
use crate::vm::update::{self, Line};
use crate::vm::variables::{self, Spot};
use catalog::{Action, Entry, Item, SECTIONS, SERVER_ADD, SHORTCUTS, SHORTCUTS_ABOUT, TOLD, TOLD_SOUND, shown_by};
use select::Choice;

/// `copy.settings_title`.
pub const TITLE: &str = "Settings";
pub const CLOSE_ID: &str = "settings.close";
/// A shell's or Codex's `"auto"`.
const AUTOMATIC: &str = "Automatic";
const AUTO: &str = "auto";
/// The list the environments' switches change.
pub const HIDDEN: &str = "environments.hidden";
/// The row of the app's version, an entry of the switch that turns its check on.
pub const VERSION_ROW: &str = "app.check_updates:version";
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

/// What can be done to a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerAct {
    Connect,
    Disconnect,
    Edit,
    Remove,
    /// The dialog about its changed identity.
    Details,
    /// Select this environment, which leaves the page.
    Show,
}

impl ServerAct {
    /// Its button's part of the element id: what it does, whatever it is called now.
    fn key(self) -> &'static str {
        match self {
            ServerAct::Connect => "connect",
            ServerAct::Disconnect => "disconnect",
            ServerAct::Edit => "edit",
            ServerAct::Remove => "remove",
            ServerAct::Details => "details",
            ServerAct::Show => "show",
        }
    }
}

/// `copy.server_disconnect` and the other words on a server's row.
pub const DISCONNECT: &str = "Disconnect";
pub const EDIT: &str = "Edit";
pub const REMOVE: &str = "Remove";

/// A server as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerRow {
    /// `ssh:<key>`.
    pub id: String,
    pub name: String,
    pub address: String,
    pub state: EnvState,
    /// How much of zookeepr was sent there, where it has to be.
    pub installing: Option<u8>,
    /// Why it is not connected, and the next step.
    pub banner: Option<ServerBanner>,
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
    /// Take these keys out of the file: a row with two of them.
    Reset([&'static str; 2]),
    /// Show the environment `id`, or hide it.
    Show {
        id: String,
        shown: bool,
    },
    /// Put this text on the clipboard.
    Copy(String),
    /// Open this address in the browser.
    Open(String),
    /// Do this about a newer zookeepr.
    Update(update::Action),
    /// Do this to the server `id`.
    Server {
        id: String,
        what: ServerAct,
    },
    /// Add the WSL distro `id`, or ask whether to remove it.
    Distro {
        id: String,
        add: bool,
    },
    /// Prepare a Windows PC so that zookeepr reaches it.
    Pc(Pc),
    /// Type a value for the key, starting from this text.
    Edit {
        path: &'static str,
        text: String,
    },
    /// Press the new shortcut of this action.
    Record(&'static str),
    /// Open the list of these.
    Select(Vec<Choice>),
    /// Choose or play a sound.
    Sound(sounds::Ask),
    /// Show the environment variables of this place.
    Place(String),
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
    /// The value of a select box: a list opens at it.
    Select,
    /// Plays the sound beside it: a small icon.
    Play,
    /// In the place of a value there is none of: a word without a frame.
    Unset,
    /// Runs an action, in the place of a value.
    Action,
    /// Belongs to another control: `Reset`.
    Button,
    /// Takes the value away: a small cross that shows with the pointer or the focus on its row.
    Remove,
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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// The dotted path of its key; for an environment that of the list, with the id behind it; for an action its id.
    pub id: String,
    /// The path of its second key.
    pub second: Option<&'static str>,
    pub title: String,
    pub about: Option<String>,
    /// The quiet heading it stands under with others.
    pub group: Option<&'static str>,
    /// The chords of a shortcut.
    pub keys: Option<String>,
    /// What is wrong with the key in the file.
    pub problem: Option<String>,
    /// Why a server is not connected.
    pub failed: Option<String>,
    pub cells: Vec<Cell>,
    pub reset: Option<Cell>,
}

impl Row {
    /// Whether it is an entry of a list whose own row stands above: a distro or a server.
    pub fn entry(&self) -> bool {
        [HIDDEN, SERVER_ADD].iter().any(|list| {
            let entry = self.id.strip_prefix(list);
            entry.is_some_and(|rest| rest.starts_with(':'))
        })
    }

    /// Whether it is about the key at `path`, or is the entry or action of that id.
    pub fn holds(&self, path: &str) -> bool {
        self.id == path || self.second == Some(path)
    }

    /// Whether it is a shortcut's.
    pub fn shortcut(&self) -> bool {
        self.id.starts_with(&keys_path(""))
    }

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
    /// The list that stands behind the rows ([`Page::sheets`]).
    pub sheet: Option<sheet::Kind>,
}

/// What the page is built from.
pub struct Input<'a> {
    pub config: &'a Config,
    /// Whether the file sets the key at a path.
    pub is_set: &'a dyn Fn(&str) -> bool,
    pub problems: &'a [Problem],
    /// Why the whole file is unusable.
    pub broken: Option<&'a Problem>,
    /// The ids of the WSL distros the user added.
    pub distros: &'a [String],
    /// Those of the others of this computer.
    pub offered: &'a [String],
    pub servers: &'a [ServerRow],
    /// On Windows: what came of preparing this PC and another one.
    pub pc: Option<&'a [Option<String>; 2]>,
    /// Every action's id and title.
    pub actions: &'a [(&'static str, &'static str)],
    pub keymap: &'a Keymap,
    pub version: &'a Line,
    pub about: &'a About,
    /// The editor automatic has found.
    pub editor: Option<&'a str>,
    pub os: NativeOs,
    /// Whether this desktop has a place for zookeepr's own notifications.
    pub own_notices: bool,
    /// What environment variables can be for, the place they are shown for, and what is in force there.
    pub places: &'a [Spot],
    pub place: &'a str,
    pub variables: sheet::Data,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Why nothing can be changed here now.
    pub broken: Option<String>,
    pub close: Cell,
    pub sections: Vec<Section>,
    /// By [`sheet::Kind::ALL`].
    pub sheets: [sheet::Data; 2],
    pub foot: Foot,
}

/// Which zookeepr this is, a control that copies more of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Foot {
    /// Its label is the one line below the rows of a narrow page.
    pub cell: Cell,
    /// The two below the categories.
    pub lines: [String; 2],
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
        "terminal.scrollback_max_bytes" => " MB",
        "terminal.closed_tab_days" => " days",
        sounds::VOLUME => "%",
        _ => "",
    }
}

/// A number of the key at `path` as its field shows it, without its unit.
fn shown_number(path: &str, value: &Value) -> String {
    match value {
        Value::Integer(n) if unit(path) == " MB" => number(*n as f64 / MIB),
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
        (Kind::Select(all), value) => {
            let named = all.iter().find(|(word, _)| value.as_str() == Some(word));
            named.map_or_else(|| value.to_string(), |(_, label)| (*label).to_owned())
        }
        (Kind::Whole { .. } | Kind::Decimal { .. }, value) => format!("{}{}", shown_number(path, value), unit(path)),
        (Kind::Sound, Value::String(sound)) => sounds::label(sound).to_owned(),
        (Kind::Sound, value) => value.to_string(),
        // A path is its field's to show.
        (Kind::Shell | Kind::Program, _) => AUTOMATIC.to_owned(),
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
        Some(Kind::Whole { max, .. }) if unit(path) == " MB" => {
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
        Some(Kind::Program) => {
            let value = Value::String(text.to_owned());
            let wrong = Kind::Program.wrong(Some(&value));
            wrong.map_or(Ok(value), |wrong| Err(format!("It {wrong}")))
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
            .map(|section| {
                let sheet = sheet::Kind::ALL
                    .into_iter()
                    .find(|kind| kind.words().title == section.title);
                let of_variables = sheet == Some(sheet::Kind::Variables);
                let places = of_variables.then(|| variables::row(input.places, input.place));
                let rows = section.items.iter().flat_map(|item| builder.rows(item));
                Section {
                    title: section.title,
                    about: (sheet == Some(sheet::Kind::Programs)).then_some(sheet::PROGRAMS_ABOUT),
                    rows: places.into_iter().chain(rows).collect(),
                    sheet,
                }
            })
            .collect();
        sections.push(Section {
            title: SHORTCUTS,
            about: Some(SHORTCUTS_ABOUT),
            rows: shortcuts::grouped(input.actions)
                .into_iter()
                .map(|(group, id, title)| builder.shortcut(group, id, title))
                .collect(),
            sheet: None,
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
            sections,
            sheets: [
                input.variables.clone(),
                programs::data(&input.config.programs, input.broken.is_some()),
            ],
            foot: foot(input.about),
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.sections.iter().flat_map(|section| &section.rows)
    }

    /// The control with element id `stop`.
    pub fn cell(&self, stop: &str) -> Option<&Cell> {
        let rows = self.rows().flat_map(Row::stops);
        [&self.close, &self.foot.cell]
            .into_iter()
            .chain(rows)
            .find(|cell| cell.id == stop)
    }
}

/// A broken file leaves it as it is.
fn foot(about: &About) -> Foot {
    let copied = about.copied();
    Foot {
        cell: Cell {
            id: "settings.about".to_owned(),
            label: about.line(),
            name: format!("{COPY}: {copied}"),
            look: Look::Button,
            act: Some(Act::Copy(copied)),
        },
        lines: about.lines(),
    }
}

/// The control that runs `action`, with a broken file too.
fn action_cell(action: &Action) -> Cell {
    Cell {
        id: format!("settings.control:{}", action.id),
        label: action.button.to_owned(),
        name: action.name.to_owned(),
        look: Look::Action,
        act: Some(Act::Run(action.id)),
    }
}

fn action_row(action: &Action) -> Row {
    Row {
        id: action.id.to_owned(),
        title: action.title.to_owned(),
        about: Some(action.about.to_owned()),
        cells: vec![action_cell(action)],
        ..Row::default()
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

    fn rows(&self, item: &Item) -> Vec<Row> {
        let show = self.input.config.notify.show;
        match item {
            // What decides nothing now is not there.
            Item::Key(entry) if entry.path == sounds::VOLUME && !show.sounds() => Vec::new(),
            Item::Told(..) if show == Show::Off => Vec::new(),
            Item::Told(entry, sound) => self.told(entry, sound.as_ref()).into_iter().collect(),
            Item::Key(entry) => self.settings(entry),
            Item::Action(action) if action.id == SERVER_ADD => {
                let servers = self.input.servers.iter().map(|server| self.server(server));
                let wrong = self.wrong_servers();
                std::iter::once(action_row(action))
                    .chain(servers)
                    .chain(wrong)
                    .chain(self.pcs())
                    .collect()
            }
            Item::Action(action) if action.id == update::CHECK => vec![self.version(action)],
            Item::Action(action) => vec![action_row(action)],
        }
    }

    /// The row of `entry`, and one for each environment below its list.
    fn settings(&self, entry: &Entry) -> Vec<Row> {
        let path = entry.path;
        let (Some(setting), Some(value), Some(default)) = (
            keys::find(path),
            value_at(&self.now, path),
            value_at(&self.defaults, path),
        ) else {
            return Vec::new();
        };
        let default_text = shown(path, setting.kind, &default);
        let about = match path {
            keys::SHOW => {
                let show = self.input.config.notify.show;
                shown_by(show, self.input.os, self.input.own_notices).to_owned()
            }
            sounds::VOLUME => entry.about.to_owned(),
            _ => format!("{} Default: {default_text}.{}", entry.about, entry.from.text()),
        };
        let row = Row {
            id: path.to_owned(),
            title: entry.title.to_owned(),
            about: Some(about),
            problem: self.problems.get(path).cloned(),
            cells: self.cells(entry, setting.kind, &value),
            reset: self.reset(path, entry.title, value != default),
            ..Row::default()
        };
        let mut rows = vec![row];
        if setting.kind == Kind::Environments {
            rows.extend(self.environments());
        }
        rows
    }

    /// What the user is told of: its sound, while zookeepr plays one, and its switch.
    fn told(&self, entry: &Entry, sound: Option<&Entry>) -> Option<Row> {
        let heard = self.input.config.notify.show.sounds();
        let sound = sound.filter(|_| heard);
        let [mut row] = <[Row; 1]>::try_from(self.settings(entry)).ok()?;
        row.group = Some(TOLD);
        row.about = Some(match (sound, heard) {
            (None, true) => format!("{}{TOLD_SOUND}", entry.about),
            _ => entry.about.to_owned(),
        });
        let Some(sound) = sound else { return Some(row) };
        let [own] = <[Row; 1]>::try_from(self.settings(sound)).ok()?;
        row.second = Some(sound.path);
        row.cells.splice(0..0, own.cells);
        row.problem = row.problem.or(own.problem);
        row.reset = match (row.reset, own.reset) {
            (None, None) => None,
            (Some(reset), _) | (None, Some(reset)) => Some(Cell {
                id: format!("settings.reset:{}", entry.path),
                name: format!("Reset {}", entry.title),
                act: self.act(Act::Reset([entry.path, sound.path])),
                ..reset
            }),
        };
        Some(row)
    }

    /// The app's version, with what `action` found out about a newer one.
    fn version(&self, action: &Action) -> Row {
        let line = self.input.version;
        let newer = line.action.map(|what| Cell {
            id: format!("settings.update:{VERSION_ROW}"),
            label: what.label().to_owned(),
            name: what.label().to_owned(),
            look: Look::Action,
            act: Some(Act::Update(what)),
        });
        // Beside a newer release it would seem to be about that one.
        let news = (!line.newer).then(|| Cell {
            id: format!("settings.news:{VERSION_ROW}"),
            label: NEWS.to_owned(),
            name: NEWS.to_owned(),
            look: Look::Button,
            act: Some(Act::Open(self.input.about.news_url())),
        });
        let check = line.checks.then(|| Cell {
            id: format!("settings.control:{VERSION_ROW}"),
            ..action_cell(action)
        });
        Row {
            id: VERSION_ROW.to_owned(),
            title: format!("{} {}", action.title, line.version),
            about: Some(line.about.clone()),
            cells: newer.or(news).into_iter().chain(check).collect(),
            ..action_row(action)
        }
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
            Kind::Select(all) => {
                let choices = all.iter().map(|(word, label)| {
                    let chosen = value.as_str() == Some(word);
                    let set = Act::Set {
                        path: path.to_owned(),
                        value: Some(Value::from(*word)),
                    };
                    Choice {
                        label: (*label).to_owned(),
                        about: None,
                        chosen,
                        act: if chosen { Act::Keep } else { set },
                    }
                });
                vec![Cell {
                    id,
                    name: entry.title.to_owned(),
                    label: text,
                    look: Look::Select,
                    act: self.act(Act::Select(choices.collect())),
                }]
            }
            Kind::Shell | Kind::Program => {
                let (none, what) = if kind == Kind::Shell {
                    (AUTO, "Path")
                } else {
                    ("", "Program")
                };
                let own = value.as_str().filter(|text| *text != none);
                let found = self.input.editor.filter(|_| kind == Kind::Program);
                let label = found.map_or_else(|| AUTOMATIC.to_owned(), |found| format!("{AUTOMATIC}: {found}"));
                let automatic = self.word(entry, 0, label, Value::String(none.to_owned()), value);
                let label = own.map_or_else(|| what.to_owned(), |path| cut_middle(path, SHOWN_PATH));
                let name = format!(
                    "{} {}{}",
                    entry.title,
                    what.to_lowercase(),
                    own.map(|p| format!(": {p}")).unwrap_or_default()
                );
                let text = own.unwrap_or_default().to_owned();
                vec![automatic, field(id, label, name, own.is_some(), text)]
            }
            Kind::Sound => {
                let now = value.as_str().unwrap_or_default();
                let sound = Moment::of_path(path).map(|moment| self.sound(entry, moment, id, now));
                sound.into_iter().flatten().collect()
            }
            Kind::Environments => Vec::new(),
        }
    }

    /// The select box `id` of the sound for `moment`, now `now`, and the button that plays it.
    fn sound(&self, entry: &Entry, moment: Moment, id: String, now: &str) -> [Cell; 2] {
        let choice = |value: &str| Choice {
            label: sounds::label(value).to_owned(),
            about: sounds::about(value),
            chosen: value == now,
            act: Act::Sound(Ask::Use(moment, value.to_owned())),
        };
        let own = Choice {
            label: sounds::OWN_TITLE.to_owned(),
            about: None,
            chosen: false,
            act: Act::Sound(Ask::File(moment)),
        };
        let choices = sounds::values(moment, now).map(choice).chain([own]).collect();
        let volume = self.input.config.notify.sound_volume;
        let heard = sounds::play(now, volume, true).is_some();
        [
            Cell {
                id,
                name: entry.title.to_owned(),
                label: sounds::label(now).to_owned(),
                look: Look::Select,
                act: self.act(Act::Select(choices)),
            },
            Cell {
                id: format!("settings.play:{}", entry.path),
                name: format!("{}: {}", sounds::PLAY, entry.title),
                label: sounds::PLAY.to_owned(),
                look: Look::Play,
                act: self.act(Act::Sound(Ask::Play(moment))).filter(|_| heard),
            },
        ]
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

    fn shortcut(&self, group: &'static str, action: &'static str, title: &str) -> Row {
        let path = keys_path(action);
        let title = shortcuts::plain_title(title);
        let now = shortcuts::shown(self.input.keymap, action);
        let default = shortcuts::shown(&self.default_keys, action);
        let changed = now != default;
        let mut cells = vec![Cell {
            id: format!("settings.control:{path}"),
            label: now.clone().unwrap_or_else(|| shortcuts::NONE_LABEL.to_owned()),
            name: format!("{title}: {}", now.as_deref().unwrap_or("no shortcut")),
            look: if now.is_some() {
                Look::Field { set: true }
            } else {
                Look::Unset
            },
            act: self.act(Act::Record(action)),
        }];
        if now.is_some() {
            cells.push(Cell {
                id: format!("settings.unbind:{path}"),
                label: shortcuts::REMOVE_LABEL.to_owned(),
                name: format!("{} of {title}", shortcuts::REMOVE_LABEL),
                look: Look::Remove,
                act: self.set(&path, Value::String(crate::vm::keymap::NONE.to_owned())),
            });
        }
        Row {
            about: changed.then(|| format!("Default: {}.", default.as_deref().unwrap_or("none"))),
            problem: self.problems.get(path.as_str()).cloned(),
            keys: now,
            cells,
            reset: self.reset(&path, title, changed),
            title: title.to_owned(),
            group: Some(group),
            id: path,
            ..Row::default()
        }
    }
}
