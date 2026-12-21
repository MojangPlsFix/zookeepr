//! Values a newer build may send. Every enum this crate reads has an unknown case, so one new value never makes a
//! whole message unreadable (`tests/envelope.rs` checks each). Plain string and tagged enums use `#[serde(other)]`;
//! an enum whose variants carry data ends with an untagged `Unknown(Unrecognized)`.

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The payload of an unknown case in an enum whose variants carry data. What was sent is dropped, so it is
/// written back as `"unknown"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Unrecognized;

impl Serialize for Unrecognized {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("unknown")
    }
}

impl<'de> Deserialize<'de> for Unrecognized {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        IgnoredAny::deserialize(deserializer).map(|_| Unrecognized)
    }
}
