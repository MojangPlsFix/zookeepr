//! The files he opened last in a worktree, for `Find a file`.

use serde::{Deserialize, Serialize};

use crate::vm::new_worktree::age;

/// So many are remembered for one worktree.
const KEPT: usize = 20;
const MINUTE_MS: u64 = 60_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    pub path: String,
    /// When, in Unix ms.
    pub at_ms: u64,
}

/// The latest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent(Vec<Opened>);

impl Recent {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Opened> {
        self.0.iter()
    }

    pub fn note(&mut self, path: &str, at_ms: u64) {
        self.forget(path);
        self.0.insert(
            0,
            Opened {
                path: path.to_owned(),
                at_ms,
            },
        );
        self.0.truncate(KEPT);
    }

    /// There is no such file any more.
    pub fn forget(&mut self, path: &str) {
        self.0.retain(|opened| opened.path != path);
    }
}

/// How long ago he opened it, as its row says it: `now`, `5m`, `2h`.
pub fn told(now_ms: u64, at_ms: u64) -> String {
    if now_ms.saturating_sub(at_ms) < MINUTE_MS {
        return "now".to_owned();
    }
    age(now_ms, at_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_opened_again_is_the_first_and_there_are_not_many() {
        let mut recent = Recent::default();
        for (at, path) in ["a", "b", "a"].iter().enumerate() {
            recent.note(path, at as u64);
        }
        let paths = |recent: &Recent| recent.iter().map(|opened| opened.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&recent), ["a", "b"]);
        assert_eq!(recent.iter().next().map(|opened| opened.at_ms), Some(2));
        recent.forget("a");
        assert_eq!(paths(&recent), ["b"]);
        (0..KEPT).for_each(|at| recent.note(&format!("f{at}"), 9));
        assert_eq!(
            (paths(&recent).len(), recent.iter().any(|opened| opened.path == "b")),
            (KEPT, false)
        );
        assert_eq!([told(59_999, 0), told(60_000, 0), told(0, 5)], ["now", "1m", "now"]);
    }
}
