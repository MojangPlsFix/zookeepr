//! What a newer core sends and this build cannot read: the one row or event is skipped, never the list or the link,
//! and each kind is logged once.

use std::collections::BTreeSet;
use std::fmt::Display;

use serde_json::Value;
use zookeepr_proto::json::Json;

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
    pub(super) fn row<T: Json>(&mut self, kind: &str, value: Value) -> Option<T> {
        T::from_json(value)
            .inspect_err(|err| {
                self.note(kind, err);
            })
            .ok()
    }

    /// The rows of a listed `value` that can be read; `None` when it is no list, so what is held stays.
    pub(super) fn rows<T: Json>(&mut self, kind: &str, value: Value) -> Option<Vec<T>> {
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
    use zookeepr_proto::terminal::Detached;

    use super::*;

    #[test]
    fn keeps_the_readable_rows_and_logs_each_kind_once() {
        let mut skipped = Skipped::default();
        let read = skipped.rows::<Detached>("n", json!([{"programs": []}, "two", {"programs": []}]));
        assert_eq!(read.map(|rows| rows.len()), Some(2));
        assert!(!skipped.note("n", &"again"));
        assert!(skipped.note("other", &"new kind"));
        assert!(skipped.rows::<Detached>("list", json!({"no": "list"})).is_none());
        assert!(!skipped.note("list", &"already logged"));
        let logged = (0..2 * KINDS_MAX).filter(|n| skipped.note(&n.to_string(), &"invented"));
        assert_eq!(logged.count(), KINDS_MAX - 3);
    }
}
