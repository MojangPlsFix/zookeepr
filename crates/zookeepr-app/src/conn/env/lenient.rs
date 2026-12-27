//! What a newer core sends and this build cannot read: the one row or event is skipped, never the list or the link,
//! and each kind is logged once.

use std::collections::BTreeSet;
use std::fmt::Display;

use serde::de::DeserializeOwned;
use serde_json::Value;

/// How many kinds are logged: a core names the events itself.
const KINDS_MAX: usize = 100;

/// The kinds already logged.
#[derive(Debug, Default)]
pub(super) struct Skipped(BTreeSet<String>);

impl Skipped {
    /// A `kind` was skipped because of `why`: logged the first time only. Returns whether it was.
    pub(super) fn note(&mut self, kind: &str, why: &dyn Display) -> bool {
        if self.0.len() >= KINDS_MAX || self.0.contains(kind) {
            return false;
        }
        tracing::warn!(target: "conn", "skipping a {kind} from the core that this build cannot read: {why}");
        self.0.insert(kind.to_owned())
    }

    /// `value` as a `kind` record.
    pub(super) fn row<T: DeserializeOwned>(&mut self, kind: &str, value: Value) -> Option<T> {
        serde_json::from_value(value)
            .inspect_err(|err| {
                self.note(kind, err);
            })
            .ok()
    }

    /// The rows of a listed `value` that can be read; `None` when it is no list, so what is held stays.
    pub(super) fn rows<T: DeserializeOwned>(&mut self, kind: &str, value: Value) -> Option<Vec<T>> {
        let Value::Array(rows) = value else {
            self.note(kind, &"not a list");
            return None;
        };
        Some(rows.into_iter().filter_map(|row| self.row(kind, row)).collect())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn keeps_the_readable_rows_and_logs_each_kind_once() {
        let mut skipped = Skipped::default();
        assert_eq!(skipped.rows::<u8>("n", json!([1, "two", 3])), Some(vec![1, 3]));
        assert!(!skipped.note("n", &"again"));
        assert!(skipped.note("other", &"new kind"));
        assert_eq!(skipped.rows::<u8>("list", json!({"no": "list"})), None);
        assert!(!skipped.note("list", &"already logged"));
        let logged = (0..2 * KINDS_MAX).filter(|n| skipped.note(&n.to_string(), &"invented"));
        assert_eq!(logged.count(), KINDS_MAX - 3);
    }
}
