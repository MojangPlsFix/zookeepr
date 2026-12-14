//! Pure: the `version` field, the migration ladder and the "is this file usable" classification.

use serde::de::DeserializeOwned;
use serde_json::Value;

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
    /// Written by a newer build; it must not be touched or quarantined.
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
pub fn parse<T: DeserializeOwned>(bytes: &[u8], schema: &Schema) -> Parsed<T> {
    let doc: Value = match serde_json::from_slice(bytes) {
        Ok(doc) => doc,
        Err(e) => return Parsed::Unusable(format!("not valid JSON: {e}")),
    };
    let Some(from) = version_of(&doc) else {
        return Parsed::Unusable("missing or invalid `version`".to_owned());
    };
    if from > schema.current {
        return Parsed::TooNew(from);
    }
    let (doc, migrated) = if from < schema.current {
        match migrate(doc, from, schema) {
            Ok(doc) => match serde_json::to_vec_pretty(&doc) {
                Ok(mut out) => {
                    out.push(b'\n');
                    (doc, Some(out))
                }
                Err(e) => return Parsed::Unusable(format!("cannot serialize migrated document: {e}")),
            },
            Err(e) => return Parsed::Unusable(e),
        }
    } else {
        (doc, None)
    };
    match serde_json::from_value(doc) {
        Ok(value) => Parsed::Ok { value, from, migrated },
        Err(e) => Parsed::Unusable(format!("unexpected shape: {e}")),
    }
}

/// Pretty JSON with a trailing newline: the bytes every publication writes.
pub fn to_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    let mut out = serde_json::to_vec_pretty(value)?;
    out.push(b'\n');
    Ok(out)
}
