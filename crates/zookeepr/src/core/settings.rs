//! Daemon settings and display facts (D9; PLAN §State ownership, §State shapes): the app pushes `core.settings`
//! and `display.set` on every connect. In force is what the app the user is at pushed; the daemon keeps that in
//! `core.json` (`settings`, `display`) so a headless run (no app attached, or after `core restart`) uses the same values.
//!
//! Pure: [`Prefs`] holds the current values, decides whether a push changes them (an unchanged push is not
//! written again) and maps them to and from the `core.json` keys. The IO shell (`ipc`) commits `core.json`.

use std::path::Path;

use serde_json::{Map, Value};
use zookeepr_proto::msg::{Display, Settings};

use crate::term::owner;

/// The `core.json` key of the last `core.settings` push.
pub const SETTINGS_KEY: &str = "settings";
/// The `core.json` key of the last `display.set` push.
pub const DISPLAY_KEY: &str = "display";

/// One push from the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Push {
    Settings(Box<Settings>),
    Display(Box<Display>),
}

/// The pushed values; `None` until the first push of that kind (in this run or a previous one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    pub settings: Option<Settings>,
    pub display: Option<Display>,
}

impl Prefs {
    /// The values a previous run left in `core.json`. A value this build cannot read is skipped with a warning:
    /// the defaults apply until the app pushes again.
    pub fn from_record(rest: &Map<String, Value>) -> (Prefs, Vec<String>) {
        let mut warnings = Vec::new();
        let prefs = Prefs {
            settings: read(rest, SETTINGS_KEY, &mut warnings),
            display: read(rest, DISPLAY_KEY, &mut warnings),
        };
        (prefs, warnings)
    }

    /// Puts what an app pushed (`of`) in force; what it never pushed stays. Returns whether anything changed.
    pub fn adopt(&mut self, of: Prefs) -> bool {
        let settings = of
            .settings
            .is_some_and(|settings| replace(&mut self.settings, settings));
        let display = of.display.is_some_and(|display| replace(&mut self.display, display));
        settings || display
    }

    /// An app nobody is at pushed `push` after `before`. It counts when nothing of its kind is in force yet, or when the app
    /// changes the values that are: whoever changes them did it there. Returns whether anything changed.
    pub fn revise(&mut self, before: &Prefs, push: Push) -> bool {
        let counts = match &push {
            Push::Settings(_) => self.settings.is_none() || self.settings == before.settings,
            Push::Display(_) => self.display.is_none() || self.display == before.display,
        };
        counts && self.apply(push)
    }

    /// Applies a push. Returns whether anything changed (only then is `core.json` written).
    pub fn apply(&mut self, push: Push) -> bool {
        match push {
            Push::Settings(settings) => replace(&mut self.settings, *settings),
            Push::Display(display) => replace(&mut self.display, *display),
        }
    }

    /// Writes the pushed values into `core.json`'s keys; keys never pushed are left as they are. A newer build's
    /// additions stay: only what differs from how this build reads the stored value is replaced, at any depth, so
    /// neither a key it does not know nor a word it reads as something else (`auto` for a switch) is lost.
    pub fn store(&self, rest: &mut Map<String, Value>) -> Result<(), String> {
        write(rest, SETTINGS_KEY, self.settings.as_ref())?;
        write(rest, DISPLAY_KEY, self.display.as_ref())
    }

    /// The settings in force: the last push, else the `config.toml` defaults.
    pub fn effective_settings(&self) -> Settings {
        self.settings.clone().unwrap_or_default()
    }
}

fn replace<T: PartialEq>(slot: &mut Option<T>, value: T) -> bool {
    if slot.as_ref() == Some(&value) {
        return false;
    }
    *slot = Some(value);
    true
}

fn read<T: serde::de::DeserializeOwned>(rest: &Map<String, Value>, key: &str, warnings: &mut Vec<String>) -> Option<T> {
    let value = rest.get(key)?;
    T::deserialize(value)
        .inspect_err(|err| warnings.push(format!("core.json {key} is unreadable ({err}); using defaults")))
        .ok()
}

fn write<T: serde::Serialize + serde::de::DeserializeOwned>(
    rest: &mut Map<String, Value>,
    key: &str,
    value: Option<&T>,
) -> Result<(), String> {
    let Some(value) = value else { return Ok(()) };
    let json = |value: &T| serde_json::to_value(value).map_err(|err| format!("core.json {key}: {err}"));
    let new = json(value)?;
    let Some(stored) = rest.get_mut(key) else {
        rest.insert(key.to_owned(), new);
        return Ok(());
    };
    // Those a user took away are gone, not a newer build's.
    if let Some(stored) = stored.as_object_mut() {
        stored.remove("variables");
    }
    let seen = T::deserialize(&*stored).ok().map(|seen| json(&seen)).transpose()?;
    merge(stored, seen.as_ref(), new);
    Ok(())
}

/// Puts `new` into `stored`, object by object, keeping the keys `new` lacks and every value this build already reads
/// as the new one (`seen`: the stored document as this build reads it, `None` when it cannot).
fn merge(stored: &mut Value, seen: Option<&Value>, new: Value) {
    match (stored, new) {
        (Value::Object(stored), Value::Object(new)) => {
            for (key, new) in new {
                match stored.get_mut(&key) {
                    Some(stored) => merge(stored, seen.and_then(|seen| seen.get(&key)), new),
                    None => {
                        stored.insert(key, new);
                    }
                }
            }
        }
        (stored, new) => {
            if seen != Some(&new) {
                *stored = new;
            }
        }
    }
}

/// The `[shell]` value meaning "the default shell" (D24).
pub const AUTO_SHELL: &str = "auto";

/// The grid of a terminal created before the app sent a valid one.
pub const DEFAULT_GRID: (u16, u16) = (80, 24);

/// The grid of an agent spawned before the app sent a valid one (M3.A10): a headless `agent spawn` in a fresh
/// instance gets room for a harness's TUI.
pub const AGENT_GRID: (u16, u16) = (120, 32);

/// The configured shell path; `None` for [`AUTO_SHELL`] (or an empty value).
pub fn configured_shell(settings: &Settings) -> Option<&Path> {
    let shell = settings.shell.as_str();
    (!shell.is_empty() && shell != AUTO_SHELL).then(|| Path::new(shell))
}

/// The grid a new terminal starts with: the one `terminal.new` asked for (the app's terminal area) when it is a
/// valid size, else the app's last grid when that is (kept in `core.json`, so also with no app attached), else
/// `fallback` ([`DEFAULT_GRID`], or [`AGENT_GRID`] for an agent). The app's attach as size owner then sets the
/// tab's real size, a no-op when it was asked for.
pub fn new_grid(requested: (Option<u16>, Option<u16>), display: Option<&Display>, fallback: (u16, u16)) -> (u16, u16) {
    let valid = |&(cols, rows): &(u16, u16)| owner::valid(cols, rows);
    match requested {
        (Some(cols), Some(rows)) => Some((cols, rows)),
        _ => None,
    }
    .filter(valid)
    .or_else(|| display.map(|display| (display.grid[0], display.grid[1])).filter(valid))
    .unwrap_or(fallback)
}

/// The cell size in px for the VT's size reports; 0×0 before the app sent its display facts.
pub fn cell_px(display: Option<&Display>) -> (u32, u32) {
    display.map_or((0, 0), |display| {
        (u32::from(display.cell[0]), u32::from(display.cell[1]))
    })
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
