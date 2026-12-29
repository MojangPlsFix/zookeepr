//! The settings for an agent (`zookeepr config …`, DECISIONS "Agents and the settings"): which ones it may change, how
//! each is listed, what a typed value means, and what the user reads of a change. Pure; the app writes the key as for the
//! settings page.

use serde_json::json;
use toml::Value;
use zookeepr_proto::app_ask::ConfigRow;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::catalog::{Entry, Item, SECTIONS, SHORTCUTS};
use super::shortcuts::{self, Shortcuts, plain_title};
use super::{shown, value_at};
use crate::vm::config::keys::{self, Kind, SETTINGS};
use crate::vm::config::{Config, Problem, Section, keys_path};
use crate::vm::keymap::{Keymap, NONE};
use crate::vm::programs;
use crate::vm::sounds::{self, Choice, SOUNDS};

/// Whose a setting is to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Right {
    /// Looks and amounts: a wrong one is seen, and undone with another value.
    Agent,
    /// It starts programs, uses a login, reaches the network or answers a question for the user; why, after "it".
    User(&'static str),
    /// Another command changes it, which asks for more.
    Command(&'static str),
}

const NETWORK: &str = "decides what zookeepr asks the internet for";
const LOGIN: &str = "decides whether zookeepr uses the login of an agent program";
const STARTS: &str = "decides which programs start, or how";

/// Every key of `config.toml`. One without a line here is the user's ([`right`]), and a test fails.
const RIGHTS: [(&str, Right); 39] = [
    ("app.start_at_login", Right::User(STARTS)),
    ("app.check_updates", Right::User(NETWORK)),
    ("terminal.font_size", Right::Agent),
    ("terminal.line_height", Right::Agent),
    ("terminal.scrollback_lines", Right::Agent),
    ("terminal.scrollback_max_bytes", Right::Agent),
    (
        "terminal.clipboard_write",
        Right::User("decides what programs may do with your clipboard"),
    ),
    ("terminal.copy_on_select", Right::Agent),
    ("terminal.closed_tabs", Right::Agent),
    ("terminal.closed_tab_days", Right::Agent),
    ("shell.windows", Right::User(STARTS)),
    ("shell.unix", Right::User(STARTS)),
    ("shell_integration.enabled", Right::Agent),
    (
        super::HIDDEN,
        Right::Command("zookeepr env hide ENV, or zookeepr env show ENV"),
    ),
    ("files.editor", Right::User(STARTS)),
    ("resume.enabled", Right::User(STARTS)),
    ("resume.max_parallel_agents", Right::Agent),
    (
        "resume.harness_hooks",
        Right::User("decides what zookeepr writes into the settings of agent programs"),
    ),
    ("agents.codex_no_daemon", Right::User(STARTS)),
    ("agents.check_updates", Right::User(NETWORK)),
    (
        "agents.update_before_resume",
        Right::User("answers a question that zookeepr asks the user"),
    ),
    ("notify.os_toasts", Right::Agent),
    ("notify.asks", Right::Agent),
    ("notify.done", Right::Agent),
    ("notify.failed", Right::Agent),
    ("notify.commands", Right::Agent),
    ("notify.sound", Right::Agent),
    ("notify.sound_asks", Right::Agent),
    ("notify.sound_done", Right::Agent),
    ("notify.sound_failed", Right::Agent),
    ("notify.sound_volume", Right::Agent),
    ("usage.show_remaining", Right::Agent),
    ("usage.claude.enabled", Right::User(LOGIN)),
    ("usage.claude.poll", Right::User(LOGIN)),
    (
        "usage.claude.statusline",
        Right::User("decides what zookeepr adds to the settings of Claude"),
    ),
    ("usage.codex.enabled", Right::User(LOGIN)),
    ("usage.copilot.enabled", Right::User(LOGIN)),
    ("ui.reduce_motion", Right::Agent),
    ("log.level", Right::Agent),
];

fn right(path: &str) -> Right {
    let known = RIGHTS.iter().find(|(key, _)| *key == path);
    known.map_or(Right::User("has not been cleared for agents"), |(_, right)| *right)
}

/// The settings as they are.
pub struct Settings<'a> {
    pub config: &'a Config,
    /// Whether the file sets the key at a path.
    pub is_set: &'a dyn Fn(&str) -> bool,
    pub problems: &'a [Problem],
    pub shortcuts: &'a Shortcuts<'a>,
}

/// A key an agent named.
enum Named {
    Setting(&'static keys::Setting, &'static str, Entry),
    /// The shortcut of this action, with its title.
    Shortcut(&'static str, &'static str),
}

fn refused(code: ErrorCode, message: impl Into<String>, hint: impl Into<String>) -> ErrorBody {
    ErrorBody::new(code, message).with_hint(hint)
}

/// The key at `path`, as far as `config.toml` knows it.
fn named(path: &str, shortcuts: &Shortcuts<'_>) -> Result<Named, ErrorBody> {
    if let Some(action) = path.strip_prefix(&keys_path("")) {
        let known = shortcuts.actions.iter().find(|(id, _)| *id == action);
        return known.map(|(id, title)| Named::Shortcut(id, title)).ok_or_else(|| {
            let none = format!("there is no action {action}");
            refused(ErrorCode::BadRequest, none, "zookeepr config list keys has them all")
        });
    }
    let entry = SECTIONS.iter().find_map(|section| {
        let mut entries = section.items.iter().filter_map(|item| match item {
            Item::Key(entry) => Some(entry),
            Item::Action(_) => None,
        });
        entries
            .find(|entry| entry.path == path)
            .map(|entry| (section.title, *entry))
    });
    if let (Some(setting), Some((title, entry))) = (keys::find(path), entry) {
        return Ok(Named::Setting(setting, title, entry));
    }
    let hint = match path.split('.').next() {
        Some(first) if first == Section::Servers.name() || first == Section::Environments.name() => {
            "zookeepr env list, add, edit, hide and remove are about environments and servers"
        }
        Some(first) if first == Section::Programs.name() => {
            "the user's own programs are his to change, in config.toml; zookeepr terminal new --program NAME starts one"
        }
        _ => "zookeepr config list has them all",
    };
    Err(refused(
        ErrorCode::BadRequest,
        format!("there is no setting {path}"),
        hint,
    ))
}

impl Named {
    /// Its name on the settings page.
    fn title(&self) -> &'static str {
        match self {
            Named::Setting(_, _, entry) => entry.title,
            Named::Shortcut(_, title) => plain_title(title),
        }
    }

    fn right(&self) -> Right {
        match self {
            Named::Setting(setting, ..) => right(setting.path),
            // A key that starts a program would start it when the user means something else.
            Named::Shortcut(action, _) if programs::of_action(action).is_some() => Right::User(STARTS),
            Named::Shortcut(..) => Right::Agent,
        }
    }

    /// What stands in an agent's way, and what to do instead.
    fn refusal(&self) -> Option<(ErrorCode, String, String)> {
        let title = self.title();
        match self.right() {
            Right::Agent => None,
            Right::User(why) => {
                let section = match self {
                    Named::Setting(_, section, _) => section,
                    Named::Shortcut(..) => SHORTCUTS,
                };
                Some((
                    ErrorCode::NeedsUser,
                    format!("“{title}” is the user's to change: it {why}"),
                    format!("he changes it in zookeepr's settings under {section}, or in config.toml"),
                ))
            }
            Right::Command(command) => Some((
                ErrorCode::BadRequest,
                format!("“{title}” has a command of its own"),
                command.to_owned(),
            )),
        }
    }
}

/// What a key takes, for a program to read: the values, or the least and the greatest one, or a sentence.
fn allowed(kind: Kind) -> serde_json::Value {
    match kind {
        Kind::Switch => json!([true, false]),
        Kind::Whole { min, max } => json!({"min": min, "max": max}),
        Kind::Decimal { min, max } => json!({"min": min, "max": max}),
        Kind::Choice(words) => words.iter().map(|word| json!(word.value())).collect(),
        Kind::Shell => json!("auto, or the path of a shell"),
        Kind::Program => json!("a program with its options, or empty for automatic"),
        // A file is the user's to choose.
        Kind::Sound => SOUNDS.iter().map(|sound| sound.id).chain([sounds::NONE]).collect(),
        Kind::Environments => json!("a list of environment ids"),
    }
}

impl Settings<'_> {
    /// The settings of `section`, the first part of their keys; without one, all but the shortcuts.
    pub fn list(&self, section: Option<&str>) -> Result<Vec<ConfigRow>, ErrorBody> {
        let keys = Section::Keys.name();
        let paths: Vec<String> = match section {
            Some(section) if section == keys => self.shortcuts.actions.iter().map(|(id, _)| keys_path(id)).collect(),
            section => {
                let paths = SETTINGS.iter().map(|setting| setting.path);
                let wanted = |path: &&str| section.is_none_or(|section| path.split('.').next() == Some(section));
                paths.filter(wanted).map(str::to_owned).collect()
            }
        };
        if let Some(section) = section.filter(|_| paths.is_empty()) {
            let mut sections: Vec<&str> = SETTINGS.iter().filter_map(|s| s.path.split('.').next()).collect();
            sections.dedup();
            sections.push(keys);
            let there = format!("there are: {}", sections.join(", "));
            let none = format!("there are no settings under {section}");
            return Err(refused(ErrorCode::BadRequest, none, there));
        }
        paths.iter().map(|path| self.get(path)).collect()
    }

    pub fn get(&self, path: &str) -> Result<ConfigRow, ErrorBody> {
        let named = named(path, self.shortcuts)?;
        let (value, default, allowed, about) = match &named {
            Named::Setting(setting, _, entry) => (
                json!(self.value(path)),
                json!(value_of(&Config::default(), path)),
                allowed(setting.kind),
                format!("{}{}", entry.about, entry.from.text()),
            ),
            Named::Shortcut(action, title) => (
                json!(self.shortcuts.now(action)),
                json!(chords(&Keymap::defaults(), action)),
                json!("a shortcut such as Ctrl+Shift+Y, or none"),
                format!("The shortcut of “{}”.", plain_title(title)),
            ),
        };
        let instead = named.refusal().map(|(_, why, hint)| format!("{why}; {hint}"));
        let problem = self.problems.iter().find(|p| p.key.as_deref() == Some(path));
        Ok(ConfigRow {
            key: path.to_owned(),
            value,
            default,
            set: (self.is_set)(path),
            allowed,
            title: named.title().to_owned(),
            about,
            problem: problem.map(|p| format!("{}. {}.", p.what, p.instead)),
            changeable: instead.is_none(),
            instead,
        })
    }

    fn value(&self, path: &str) -> Option<Value> {
        value_of(self.config, path)
    }
}

fn value_of(config: &Config, path: &str) -> Option<Value> {
    value_at(&toml::Table::try_from(config).ok()?, path)
}

fn chords(keymap: &Keymap, action: &str) -> String {
    shortcuts::shown(keymap, action).unwrap_or_else(|| NONE.to_owned())
}

/// Refuses a key that is not an agent's to change, or none at all.
pub fn may_change(path: &str, shortcuts: &Shortcuts<'_>) -> Result<(), ErrorBody> {
    match named(path, shortcuts)?.refusal() {
        Some((code, message, hint)) => Err(refused(code, message, hint)),
        None => Ok(()),
    }
}

/// The value `text`, written as in `config.toml`, a word also without its quotes, means for the key at `path`.
pub fn value(path: &str, text: &str, shortcuts: &Shortcuts<'_>) -> Result<Value, String> {
    if let Some(action) = path.strip_prefix(&keys_path("")) {
        return shortcuts.written(action, text).map(Value::String);
    }
    let Some(setting) = keys::find(path) else {
        return Err(format!("there is no setting {path}"));
    };
    let text = text.trim();
    let mut read: toml::Table = format!("v = {text}").parse().unwrap_or_default();
    let value = read.remove("v").filter(|_| read.is_empty());
    let value = value.unwrap_or_else(|| Value::String(text.to_owned()));
    if let Some(wrong) = setting.kind.wrong(Some(&value)) {
        return Err(format!("{path} {wrong}"));
    }
    match (setting.kind, value) {
        // Reading it could reach another computer (`\\\\server\\share`), with the user's sign-in.
        (Kind::Sound, Value::String(own)) if matches!(sounds::choice(&own), Some(Choice::Own(_))) => Err(format!(
            "{path}: a file of his own is the user's to choose, in zookeepr's settings"
        )),
        (Kind::Decimal { min, max }, value) => {
            let n = value.as_float().or_else(|| Some(value.as_integer()? as f64));
            let within = n.filter(|n| (min..=max).contains(n));
            within
                .map(Value::Float)
                .ok_or_else(|| format!("{path} must be from {min} to {max}"))
        }
        (_, value) => Ok(value),
    }
}

/// The value of the key at `path` in `config`, as the settings page reads it.
pub fn words(path: &str, config: &Config, shortcuts: &Shortcuts<'_>) -> String {
    match (path.strip_prefix(&keys_path("")), keys::find(path)) {
        (Some(action), _) => shortcuts.now(action),
        (None, Some(setting)) => {
            value_of(config, path).map_or_else(String::new, |value| shown(path, setting.kind, &value))
        }
        (None, None) => String::new(),
    }
}

/// `copy.agent_settings`: the user reads which setting `who` changed, and what it was.
pub fn changed(who: &str, path: &str, (old, new): (&str, &str), shortcuts: &Shortcuts<'_>) -> String {
    match named(path, shortcuts) {
        Ok(Named::Shortcut(_, title)) => shortcut_changed(who, plain_title(title), old, new),
        Ok(setting) => setting_changed(who, setting.title(), old, new),
        Err(_) => setting_changed(who, path, old, new),
    }
}

fn setting_changed(who: &str, title: &str, old: &str, new: &str) -> String {
    format!("{who} changed the setting “{title}” from {old} to {new}.")
}

fn shortcut_changed(who: &str, title: &str, old: &str, new: &str) -> String {
    format!("{who} changed the shortcut of “{title}” from {old} to {new}.")
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
