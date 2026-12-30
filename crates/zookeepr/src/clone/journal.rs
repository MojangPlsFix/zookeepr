//! `clones.json` (PLAN §State files): the clones that run, so that a core which follows one that died ends their git and
//! deletes what they left. Pure.

use serde::{Deserialize, Serialize};
use zookeepr_proto::statefile::{Schema, StateFile};

pub const FILE: &str = "clones.json";
pub const SCHEMA: Schema = Schema::new(StateFile::Clones.version());

/// What the folder git writes to is called, with 8 hex digits behind it. Nothing else is ever deleted.
const WORK: &str = ".zookeepr-clone-";

/// What the checkout is called in there, whatever the repository is called: nothing that comes from outside names a folder
/// there, and a core that follows one that died finds it.
pub const CHECKOUT: &str = "checkout";
/// The repository beside it that git's configuration is read from.
pub const PROBE: &str = "probe";

/// The name of the working folder `bits`.
#[must_use]
pub fn work_name(bits: u32) -> String {
    format!("{WORK}{bits:08x}")
}

/// Whether `name` is one of [`work_name`].
#[must_use]
pub fn is_work_name(name: &str) -> bool {
    name.strip_prefix(WORK)
        .is_some_and(|bits| bits.len() == 8 && bits.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The first process of a git that outlives its core.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Process {
    pub pid: u32,
    /// Its start, which tells it from a later one with that id.
    pub start: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<String>,
}

/// A clone that runs, or ran when its core died.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The working folder ([`work_name`]).
    pub work: String,
    /// The folder the clone becomes.
    pub target: String,
    /// The folders above that were made for it, the uppermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<String>,
    /// Git was done, and what it cloned is being moved into the empty folder that was at `target`: the next core goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub filling: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<Process>,
}

/// The bytes of `clones.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clones: Vec<Entry>,
}

impl Default for Book {
    fn default() -> Self {
        Book {
            version: SCHEMA.current,
            clones: Vec::new(),
        }
    }
}

impl Book {
    /// `entry` is what is known of its clone now.
    pub fn note(&mut self, entry: &Entry) {
        match self.clones.iter_mut().find(|known| known.work == entry.work) {
            Some(known) => known.clone_from(entry),
            None => self.clones.push(entry.clone()),
        }
    }

    /// Nothing is left of the clone in `work`.
    pub fn forget(&mut self, work: &str) {
        self.clones.retain(|entry| entry.work != work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_of_ours_is_known_for_one() {
        assert_eq!(work_name(0x1a2b), ".zookeepr-clone-00001a2b");
        assert!(is_work_name(&work_name(u32::MAX)));
        for name in [
            "",
            "zoo",
            ".zookeepr-clone-",
            ".zookeepr-clone-1a2b",
            ".zookeepr-clone-00001a2b0",
            ".zookeepr-clone-0000zzzz",
            "x.zookeepr-clone-00001a2b",
        ] {
            assert!(!is_work_name(name), "{name}");
        }
    }

    #[test]
    fn each_clone_is_noted_once() {
        let entry = |work: &str, filling| Entry {
            work: work.into(),
            target: "/p/zoo".into(),
            filling,
            ..Entry::default()
        };
        let mut book = Book::default();
        book.note(&entry("/p/a", false));
        book.note(&entry("/p/b", false));
        book.note(&entry("/p/a", true));
        assert_eq!(book.clones, [entry("/p/a", true), entry("/p/b", false)]);
        book.forget("/p/a");
        assert_eq!(book.clones, [entry("/p/b", false)]);
    }
}
