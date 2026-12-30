//! Every key of `config.toml` and the values it takes. `[keys]` is free-form (action ids) and has no entry here.

use std::fmt::Write as _;

use toml::Value;

use crate::editor_plan::words;
use crate::vm::metrics::{LINE_HEIGHT_MAX, LINE_HEIGHT_MIN};
use crate::vm::sounds::{self, Moment};

/// One value of a [`Kind::Choice`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Text(&'static str),
    Flag(bool),
}

impl Word {
    pub fn value(self) -> Value {
        match self {
            Word::Text(text) => Value::String(text.to_owned()),
            Word::Flag(flag) => Value::Boolean(flag),
        }
    }
}

/// The values a key takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Switch,
    /// A whole number from `min` to `max`.
    Whole {
        min: i64,
        max: i64,
    },
    /// A number the app keeps within `min` and `max` itself, so any finite one is usable.
    Decimal {
        min: f64,
        max: f64,
    },
    Choice(&'static [Word]),
    /// One of these texts, each with what the settings call it: a select box there.
    Select(&'static [(&'static str, &'static str)]),
    /// `"auto"` or the path of a shell.
    Shell,
    /// A program with its arguments, or nothing.
    Program,
    /// A sound of ours, none, or the path of a file ([`sounds::choice`]).
    Sound,
    /// Environment ids.
    Environments,
}

/// A key of `config.toml`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    /// Dotted path, `usage.claude.poll`.
    pub path: &'static str,
    pub kind: Kind,
}

const fn setting(path: &'static str, kind: Kind) -> Setting {
    Setting { path, kind }
}

/// `[log] level`, from quiet to loud.
pub const LOG_LEVELS: [Word; 5] = [
    Word::Text("error"),
    Word::Text("warn"),
    Word::Text("info"),
    Word::Text("debug"),
    Word::Text("trace"),
];

/// `[agents] update_before_resume`.
pub const UPDATE_FIRST: [Word; 3] = [Word::Text("ask"), Word::Text("always"), Word::Text("never")];

/// `[notify] show` ([`crate::vm::config::Show`]).
pub const SHOW: &str = "notify.show";
/// `copy.notify_show`.
pub const SHOWS: [(&str, &str); 4] = [
    ("zookeepr", "zookeepr"),
    ("system", "System"),
    ("sound", "Only sound"),
    ("off", "Off"),
];
/// What alpha 7 had in the place of [`SHOW`]: `false` is `"off"` where the file has no [`SHOW`].
pub const OS_TOASTS: &str = "notify.os_toasts";

/// The limits of the cell metrics as the user writes them: `0.8`, not its nearest `f32`.
const LINE_HEIGHT: (f64, f64) = (0.8, 2.0);
const _: () = assert!(LINE_HEIGHT.0 as f32 == LINE_HEIGHT_MIN && LINE_HEIGHT.1 as f32 == LINE_HEIGHT_MAX);

/// Every key, in file order.
pub const SETTINGS: [Setting; 38] = [
    setting("app.start_at_login", Kind::Switch),
    setting("app.check_updates", Kind::Switch),
    setting("terminal.font_size", Kind::Whole { min: 6, max: 96 }),
    setting(
        "terminal.line_height",
        Kind::Decimal {
            min: LINE_HEIGHT.0,
            max: LINE_HEIGHT.1,
        },
    ),
    setting(
        "terminal.scrollback_lines",
        Kind::Whole {
            min: 0,
            max: 10_000_000,
        },
    ),
    setting("terminal.scrollback_max_bytes", Kind::Whole { min: 0, max: 4 << 30 }),
    setting("terminal.clipboard_write", Kind::Switch),
    setting("terminal.copy_on_select", Kind::Switch),
    setting("terminal.closed_tabs", Kind::Whole { min: 0, max: 100 }),
    setting("terminal.closed_tab_days", Kind::Whole { min: 1, max: 365 }),
    setting("shell.windows", Kind::Shell),
    setting("shell.unix", Kind::Shell),
    setting("shell_integration.enabled", Kind::Switch),
    setting("environments.hidden", Kind::Environments),
    setting("files.editor", Kind::Program),
    setting("resume.enabled", Kind::Switch),
    setting("resume.max_parallel_agents", Kind::Whole { min: 1, max: 32 }),
    setting("resume.harness_hooks", Kind::Switch),
    setting(
        "agents.codex_no_daemon",
        Kind::Choice(&[Word::Text("auto"), Word::Flag(true), Word::Flag(false)]),
    ),
    setting("agents.check_updates", Kind::Switch),
    setting("agents.update_before_resume", Kind::Choice(&UPDATE_FIRST)),
    setting(SHOW, Kind::Select(&SHOWS)),
    setting("notify.asks", Kind::Switch),
    setting("notify.done", Kind::Switch),
    setting("notify.failed", Kind::Switch),
    setting("notify.commands", Kind::Switch),
    setting(Moment::Asks.path(), Kind::Sound),
    setting(Moment::Done.path(), Kind::Sound),
    setting(Moment::Failed.path(), Kind::Sound),
    setting(sounds::VOLUME, Kind::Whole { min: 0, max: 100 }),
    setting("usage.show_remaining", Kind::Switch),
    setting("usage.claude.enabled", Kind::Switch),
    setting("usage.claude.poll", Kind::Switch),
    setting("usage.claude.statusline", Kind::Switch),
    setting("usage.codex.enabled", Kind::Switch),
    setting("usage.copilot.enabled", Kind::Switch),
    setting("ui.reduce_motion", Kind::Switch),
    setting("log.level", Kind::Choice(&LOG_LEVELS)),
];

/// The entry of the key at `path`.
pub fn find(path: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.path == path)
}

impl Kind {
    /// What `value` must be instead, in words that follow the key's name; `None` when the key takes it. A `None`
    /// value is one TOML itself cannot hold (a number out of its range).
    pub fn wrong(&self, value: Option<&Value>) -> Option<String> {
        let ok = match (self, value) {
            (Kind::Switch, Some(Value::Boolean(_))) | (Kind::Shell, Some(Value::String(_))) => true,
            (Kind::Sound, Some(Value::String(text))) => sounds::choice(text).is_some(),
            (Kind::Program, Some(Value::String(text))) => text.trim().is_empty() || words(text).is_ok(),
            (Kind::Whole { min, max }, Some(Value::Integer(n))) => (min..=max).contains(&n),
            (Kind::Decimal { .. }, Some(Value::Integer(_))) => true,
            (Kind::Decimal { .. }, Some(Value::Float(n))) => n.is_finite(),
            (Kind::Choice(all), Some(value)) => all.iter().any(|w| w.value() == *value),
            (Kind::Select(all), Some(Value::String(text))) => all.iter().any(|(value, _)| value == text),
            (Kind::Environments, Some(Value::Array(ids))) => ids.iter().all(Value::is_str),
            _ => false,
        };
        if ok {
            return None;
        }
        Some(match (self, value) {
            (Kind::Switch, _) => "must be true or false".to_owned(),
            (Kind::Whole { min, max }, None | Some(Value::Integer(_))) => format!("must be from {min} to {max}"),
            (Kind::Whole { .. }, Some(Value::Float(_))) => "must be a whole number".to_owned(),
            (Kind::Whole { .. } | Kind::Decimal { .. }, _) => "must be a number".to_owned(),
            (Kind::Choice(all), _) => format!("must be {}", one_of(all)),
            (Kind::Select(all), _) => {
                let words: Vec<Word> = all.iter().map(|(value, _)| Word::Text(value)).collect();
                format!("must be {}", one_of(&words))
            }
            (Kind::Shell, _) => "must be \"auto\" or a path in quotes".to_owned(),
            (Kind::Program, Some(Value::String(text))) => words(text).err().unwrap_or_default().to_owned(),
            (Kind::Program, _) => "must be a program in quotes".to_owned(),
            (Kind::Sound, _) => "must be the name of a sound, \"none\" or the whole path of a WAV file".to_owned(),
            (Kind::Environments, _) => "must be a list such as [\"wsl:Arch\"]".to_owned(),
        })
    }
}

/// `"auto", true or false`.
fn one_of(words: &[Word]) -> String {
    let mut text = String::new();
    for (i, word) in words.iter().enumerate() {
        let gap = match i {
            0 => "",
            _ if i + 1 == words.len() => " or ",
            _ => ", ",
        };
        // Writing to a string cannot fail.
        let _ = write!(text, "{gap}{}", word.value());
    }
    text
}
