//! The pure half of D53's state files, shared by the core's store and the app's (PLAN §State files): which files
//! there are and their versions, the `version` envelope and migration ladder, what a file's bytes are to this build,
//! the recovery table and the names beside a file. Each side does its own IO.
//!
//! What a newer build wrote is never overwritten, quarantined or replaced with defaults. It is recognised by a higher
//! `version`, by an enum value this build does not have or by anything that reading the file (migrated first, when
//! older) and writing it back would drop.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

macro_rules! state_files {
    ($($(#[$doc:meta])* $file:ident = $version:literal,)*) => {
        /// Every file zookeepr writes and reads back as state, at the version this build writes. A change of what a
        /// file holds (a field, an enum value) raises its version, adds the rung from the one before and commits a
        /// fixture of the new one; the old fixtures stay. Each crate's fixture test matches on every variant.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum StateFile {
            $($(#[$doc])* $file,)*
        }

        impl StateFile {
            pub const ALL: &[StateFile] = &[$(StateFile::$file,)*];

            /// The version this build writes, and the highest it reads.
            pub const fn version(self) -> u32 {
                match self {
                    $(StateFile::$file => $version,)*
                }
            }
        }
    };
}

state_files! {
    /// `workspace.json`: one environment's projects and terminals (core).
    Workspace = 3,
    /// `core.json`: the daemon's own state (core).
    Core = 1,
    /// `usage.json`: readings and backoff (core).
    Usage = 1,
    /// `resume/programs/<terminal>.json`: a terminal's OSC 7577 records (core).
    Programs = 1,
    /// `hooks/<instance8>.json`: an instance that keeps the shared session hook (core; read by every instance).
    Hooks = 1,
    /// `setup.json`: which agents the user set up in the environment (core).
    Setup = 1,
    /// `<run>/h-<key>.json`: a PTY holder's token (core).
    Holder = 1,
    /// `agent-versions.json`: what the harnesses' publishers answered last, what was installed then, and the
    /// updaters that run (core).
    AgentVersions = 2,
    /// `ui.json`: the app's view state.
    Ui = 11,
    /// `envs/<env>.json`: the app's last snapshot of an environment.
    EnvSnapshot = 2,
    /// `errors.json` (core) and `app-errors.json` (app): the errors kept for the user and agents.
    Errors = 1,
    /// `notes.json`: the notes on the changes of the environment's worktrees (core).
    Notes = 1,
    /// `tabs.json`: the closed tabs and the options of agents typed by hand (core).
    Tabs = 1,
    /// `clones.json`: the clones that run (core).
    Clones = 1,
    /// `marks.json`: the icons and colours of worktrees and tabs, and which tabs are pinned (core).
    Marks = 1,
}

/// One rung of the ladder: turns a document at version `from` into one at `from + 1`.
/// The ladder sets the `version` field itself, so `apply` only reshapes the body.
#[derive(Clone, Copy)]
pub struct Migration {
    pub from: u32,
    pub apply: fn(Value) -> Result<Value, String>,
}

/// The versioning contract of one state file.
#[derive(Clone, Copy)]
pub struct Schema {
    /// The version this build reads and writes.
    pub current: u32,
    /// Rungs for versions below `current`; every version in `1..current` needs exactly one.
    pub ladder: &'static [Migration],
}

impl Schema {
    /// A schema that is at `current` with no history to migrate from.
    pub const fn new(current: u32) -> Self {
        Self { current, ladder: &[] }
    }
}

/// What a file's bytes turned out to be.
#[derive(Debug)]
pub enum Parsed<T> {
    /// Not JSON, no integer `version`, a version of 0, no rung for it, a failed rung, or a body `T` rejects.
    Unusable(String),
    /// Written by a newer build (its version, or values this build does not know at this one); it must not be
    /// touched or quarantined.
    TooNew(u32),
    Ok {
        value: T,
        /// The version found on disk.
        from: u32,
        /// The migrated document (serialized) when `from < current`, to be published.
        migrated: Option<Vec<u8>>,
    },
}

/// The pure verdict the recovery table needs, without the payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Missing,
    Unusable,
    TooNew(u32),
    Ok,
}

impl<T> Parsed<T> {
    pub fn kind(&self) -> Kind {
        match self {
            Parsed::Unusable(_) => Kind::Unusable,
            Parsed::TooNew(v) => Kind::TooNew(*v),
            Parsed::Ok { .. } => Kind::Ok,
        }
    }
}

/// The top-level `version` of a JSON document, if it is an object carrying a positive integer one.
pub fn version_of(doc: &Value) -> Option<u32> {
    let v = doc.as_object()?.get("version")?.as_u64()?;
    u32::try_from(v).ok().filter(|v| *v >= 1)
}

/// True when `bytes` is a JSON object with a valid `version`: the envelope every state file shares.
/// Used to decide whether a file is worth copying over `.bak`.
pub fn has_envelope(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes).is_ok_and(|doc| version_of(&doc).is_some())
}

/// Runs the ladder from `from` up to `schema.current`.
pub fn migrate(mut doc: Value, from: u32, schema: &Schema) -> Result<Value, String> {
    let mut at = from;
    while at < schema.current {
        let rung = schema
            .ladder
            .iter()
            .find(|m| m.from == at)
            .ok_or_else(|| format!("no migration from version {at}"))?;
        doc = (rung.apply)(doc).map_err(|e| format!("migration {at} -> {}: {e}", at + 1))?;
        at += 1;
        match doc.as_object_mut() {
            Some(obj) => {
                obj.insert("version".to_owned(), Value::from(at));
            }
            None => return Err(format!("migration {} -> {at} produced a non-object", at - 1)),
        }
    }
    Ok(doc)
}

/// Classifies and decodes `bytes` under `schema`.
pub fn parse<T: DeserializeOwned + Serialize>(bytes: &[u8], schema: &Schema) -> Parsed<T> {
    match serde_json::from_slice(bytes) {
        Ok(doc) => classify(doc, schema),
        Err(e) => Parsed::Unusable(format!("not valid JSON: {e}")),
    }
}

/// [`parse`] for a file that builds before it had a `version` also wrote: an object without one is at version 1.
pub fn parse_unversioned<T: DeserializeOwned + Serialize>(bytes: &[u8], schema: &Schema) -> Parsed<T> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(mut doc) => {
            if let Some(obj) = doc.as_object_mut() {
                obj.entry("version").or_insert_with(|| Value::from(1));
            }
            classify(doc, schema)
        }
        Err(e) => Parsed::Unusable(format!("not valid JSON: {e}")),
    }
}

fn classify<T: DeserializeOwned + Serialize>(doc: Value, schema: &Schema) -> Parsed<T> {
    // Read as `u64`: a version beyond `u32` is still a newer build's.
    if let Some(v) = doc.get("version").and_then(Value::as_u64)
        && v > u64::from(schema.current)
    {
        return Parsed::TooNew(u32::try_from(v).unwrap_or(u32::MAX));
    }
    let Some(from) = version_of(&doc) else {
        return Parsed::Unusable("missing or invalid `version`".to_owned());
    };
    let (doc, migrated) = if from < schema.current {
        match migrate(doc, from, schema) {
            Ok(doc) => match to_bytes(&doc) {
                Ok(out) => (doc, Some(out)),
                Err(e) => return Parsed::Unusable(format!("cannot serialize migrated document: {e}")),
            },
            Err(e) => return Parsed::Unusable(e),
        }
    } else {
        (doc, None)
    };
    match T::deserialize(&doc) {
        // What a rung drops on purpose it removes itself: anything else, in a migrated document too, is a key only
        // another build knows.
        Ok(value) if keeps(&value, &doc) => Parsed::Ok { value, from, migrated },
        Ok(_) => Parsed::TooNew(from),
        // serde's wording for an enum value this build does not have: a newer build's, not a damaged file.
        Err(e) if e.to_string().starts_with("unknown variant") => Parsed::TooNew(from),
        Err(e) => Parsed::Unusable(format!("unexpected shape: {e}")),
    }
}

/// Whether writing `value` back keeps everything `doc` holds.
fn keeps<T: Serialize>(value: &T, doc: &Value) -> bool {
    // Through bytes, not `to_value`: an `f32` then prints as it was read instead of widened.
    serde_json::to_vec(value)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes))
        .is_ok_and(|back| covers(&back, doc))
}

/// Whether `back` holds everything `doc` does. A key `back` leaves out is kept when its value is what a missing key
/// reads as (`null`, `false`, 0, empty).
fn covers(back: &Value, doc: &Value) -> bool {
    match (back, doc) {
        (Value::Object(back), Value::Object(doc)) => doc.iter().all(|(key, value)| match back.get(key) {
            Some(kept) => covers(kept, value),
            None => blank(value),
        }),
        (Value::Array(back), Value::Array(doc)) => {
            back.len() == doc.len() && back.iter().zip(doc).all(|(back, doc)| covers(back, doc))
        }
        // `12` in a float field is written back as `12.0`.
        (Value::Number(back), Value::Number(doc)) => {
            back == doc || (back.is_f64() || doc.is_f64()) && back.as_f64() == doc.as_f64()
        }
        _ => back == doc,
    }
}

fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(set) => !set,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// Pretty JSON with a trailing newline.
pub fn to_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let mut out = serde_json::to_vec_pretty(value)?;
    out.push(b'\n');
    Ok(out)
}

/// What `load` must do, decided from the verdicts on the primary and the `.bak`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// The primary is fine: use it (and publish its migration if it was old).
    UsePrimary,
    /// The primary is missing or unusable: use `.bak`, after quarantining the primary when `quarantine_primary`.
    UseBackup { quarantine_primary: bool },
    /// Nothing usable: start empty; the bad files that exist are quarantined, never deleted.
    Empty {
        quarantine_primary: bool,
        quarantine_bak: bool,
    },
    /// A file was written by a newer build: touch nothing, never write over it, and report.
    Refuse { version: u32 },
}

/// The recovery table (D53):
///
/// | primary   | `.bak`    | plan                                   |
/// |-----------|-----------|----------------------------------------|
/// | ok        | any       | use primary                            |
/// | too new   | any       | refuse                                 |
/// | missing   | ok        | use `.bak`                             |
/// | unusable  | ok        | quarantine primary, use `.bak`         |
/// | missing/unusable | too new | refuse                            |
/// | missing   | missing   | empty                                  |
/// | unusable  | missing   | quarantine primary, empty              |
/// | missing   | unusable  | quarantine `.bak`, empty               |
/// | unusable  | unusable  | quarantine both, empty                 |
pub fn decide(primary: Kind, bak: Kind) -> Plan {
    let quarantine_primary = match primary {
        Kind::Ok => return Plan::UsePrimary,
        Kind::TooNew(version) => return Plan::Refuse { version },
        Kind::Unusable => true,
        Kind::Missing => false,
    };
    match bak {
        Kind::Ok => Plan::UseBackup { quarantine_primary },
        Kind::TooNew(version) => Plan::Refuse { version },
        Kind::Missing => Plan::Empty {
            quarantine_primary,
            quarantine_bak: false,
        },
        Kind::Unusable => Plan::Empty {
            quarantine_primary,
            quarantine_bak: true,
        },
    }
}

/// `<path>.corrupt-<unix>` for `attempt == 0`, then `<path>.corrupt-<unix>-<attempt>`.
pub fn quarantine_name(path: &Path, unix_secs: u64, attempt: u32) -> PathBuf {
    let mut name = suffixed(path, &format!(".corrupt-{unix_secs}"));
    if attempt > 0 {
        name = suffixed(&name, &format!("-{attempt}"));
    }
    name
}

/// `<path>.bak`.
pub fn bak_path(path: &Path) -> PathBuf {
    suffixed(path, ".bak")
}

/// `<path>.tmp.<pid>`.
pub fn tmp_path(path: &Path, pid: u32) -> PathBuf {
    suffixed(path, &format!(".tmp.{pid}"))
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
#[path = "statefile_tests.rs"]
mod tests;
