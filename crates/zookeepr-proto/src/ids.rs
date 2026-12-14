//! Opaque ids: `p_…` projects, `w_…` worktrees, `t_…` terminals, `op_…` long operations (D43, PLAN §Requests).
//!
//! Clients never interpret an id beyond its prefix. A valid id is its prefix followed by one or more ASCII
//! letters or digits.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A string that is not an id of the expected kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdError {
    pub prefix: &'static str,
    pub got: String,
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not a {}… id", self.got, self.prefix)
    }
}

impl std::error::Error for IdError {}

fn valid(prefix: &str, s: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

macro_rules! opaque_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// The id prefix.
            pub const PREFIX: &'static str = $prefix;

            /// The id for 32 random or sequential bits: the prefix and 8 lowercase hex digits.
            pub fn from_u32(bits: u32) -> Self {
                Self(format!("{}{bits:08x}", $prefix))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;

            fn try_from(s: String) -> Result<Self, IdError> {
                if valid($prefix, &s) { Ok(Self(s)) } else { Err(IdError { prefix: $prefix, got: s }) }
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(s: &str) -> Result<Self, IdError> {
                Self::try_from(s.to_owned())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::try_from(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
            }
        }
    };
}

opaque_id!(
    /// A project id, `p_…`.
    ProjectId,
    "p_"
);
opaque_id!(
    /// A worktree id, `w_…`.
    WorktreeId,
    "w_"
);
opaque_id!(
    /// A terminal id, `t_…`.
    TerminalId,
    "t_"
);
opaque_id!(
    /// A long-operation id, `op_…`.
    OpId,
    "op_"
);
