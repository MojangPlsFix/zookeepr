//! Whose a record is: the environment's whose connection brought it, never the one it names. A core on a server calls
//! itself `native`, and one that lies about it would have its paths taken for this computer's.

use serde::de::DeserializeOwned;
use serde_json::Value;
use zookeepr_proto::model::EnvId;

use super::EnvConn;
use crate::vm::far_picture;

/// The keys under which an answer carries a record of its own (`worktree.create`, `agent.spawn`).
const CARRIED: [&str; 2] = ["worktree", "terminal"];

/// `value` with its records made `env`'s: itself, or the ones a list or an answer holds.
fn owned(mut value: Value, env: &str, icons: bool) -> Value {
    if let Value::Array(rows) = &mut value {
        rows.iter_mut().for_each(|row| own(row, env, icons));
        return value;
    }
    own(&mut value, env, icons);
    for key in CARRIED {
        if let Some(carried) = value.get_mut(key) {
            own(carried, env, icons);
        }
    }
    value
}

fn own(record: &mut Value, env: &str, icons: bool) {
    if let Some(named) = record.get_mut("env").filter(|named| **named != env) {
        *named = env.into();
    }
    if env != EnvId::Native.to_string() {
        far_image(record, env, icons);
        let groups = record.get_mut("groups").and_then(Value::as_array_mut);
        groups
            .into_iter()
            .flatten()
            .for_each(|group| far_image(group, env, icons));
    }
}

/// An icon that is a file elsewhere is never opened here: that would read this computer's disk, or sign in at a share the path
/// names. It is marked as `env`'s, whose core gives it out; of one that does not (`icons`), it is none.
fn far_image(record: &mut Value, env: &str, icons: bool) {
    let Some(icon) = record.get_mut("icon").filter(|icon| icon.get("image").is_some()) else {
        return;
    };
    match icon["image"].as_str().filter(|_| icons) {
        Some(path) => icon["image"] = far_picture::mark(env, path).into(),
        None => *icon = Value::Null,
    }
}

impl EnvConn {
    /// The core's answer `value` as `T`.
    pub(super) fn read<T: DeserializeOwned>(&self, value: Value) -> serde_json::Result<T> {
        serde_json::from_value(owned(value, &self.spec.id, self.gives_icons()))
    }

    /// `value` as a `kind` record, `None` (logged once) when this build cannot read it.
    pub(super) fn record<T: DeserializeOwned>(&mut self, kind: &str, value: Value) -> Option<T> {
        self.skipped.row(kind, owned(value, &self.spec.id, self.gives_icons()))
    }

    /// The readable `kind` records of a listed `value`; `None` when it is no list, so what is held stays.
    pub(super) fn records<T: DeserializeOwned>(&mut self, kind: &str, value: Value) -> Option<Vec<T>> {
        self.skipped.rows(kind, owned(value, &self.spec.id, self.gives_icons()))
    }
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
