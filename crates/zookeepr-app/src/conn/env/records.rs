//! Whose a record is: the environment's whose connection brought it, never the one it names. A core on a server calls
//! itself `native`, and one that lies about it would have its paths taken for this computer's.

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::EnvConn;
use crate::vm::trust;

/// The keys under which an answer carries a record of its own (`worktree.create`, `agent.spawn`).
const CARRIED: [&str; 2] = ["worktree", "terminal"];

/// `value` with its records made `env`'s: itself, or the ones a list or an answer holds.
fn owned(mut value: Value, env: &str) -> Value {
    if let Value::Array(rows) = &mut value {
        rows.iter_mut().for_each(|row| own(row, env));
        return value;
    }
    own(&mut value, env);
    for key in CARRIED {
        if let Some(carried) = value.get_mut(key) {
            own(carried, env);
        }
    }
    value
}

fn own(record: &mut Value, env: &str) {
    if let Some(named) = record.get_mut("env").filter(|named| **named != env) {
        *named = env.into();
    }
    if trust::is_server(env) {
        drop_image(record);
        let groups = record.get_mut("groups").and_then(Value::as_array_mut);
        groups.into_iter().flatten().for_each(drop_image);
    }
}

/// An icon that is a file of a server is none here: loading it would read this computer's disk, or sign in at a share
/// the path names. The project or group has its default icon.
fn drop_image(record: &mut Value) {
    if let Some(icon) = record.get_mut("icon").filter(|icon| icon.get("image").is_some()) {
        *icon = Value::Null;
    }
}

impl EnvConn {
    /// The core's answer `value` as `T`.
    pub(super) fn read<T: DeserializeOwned>(&self, value: Value) -> serde_json::Result<T> {
        serde_json::from_value(owned(value, &self.spec.id))
    }

    /// `value` as a `kind` record, `None` (logged once) when this build cannot read it.
    pub(super) fn record<T: DeserializeOwned>(&mut self, kind: &str, value: Value) -> Option<T> {
        self.skipped.row(kind, owned(value, &self.spec.id))
    }

    /// The readable `kind` records of a listed `value`; `None` when it is no list, so what is held stays.
    pub(super) fn records<T: DeserializeOwned>(&mut self, kind: &str, value: Value) -> Option<Vec<T>> {
        self.skipped.rows(kind, owned(value, &self.spec.id))
    }
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
