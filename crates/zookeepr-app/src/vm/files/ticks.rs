//! The changed files he ticked as seen, each with what it was then: once it is changed again, that is another content and
//! the tick is gone, and it is back when the file is again what he saw.

use serde::{Deserialize, Serialize};

/// The most ticks kept for one worktree; the oldest go.
const KEPT: usize = 500;
/// The same of one path, which stands staged, not staged and against a branch.
const OF_ONE: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Tick {
    path: String,
    /// `zookeepr_proto::files::Change::content`.
    content: String,
}

/// The latest last.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticks(Vec<Tick>);

impl Ticks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn has(&self, path: &str, content: &str) -> bool {
        self.0.iter().any(|tick| tick.path == path && tick.content == content)
    }

    pub fn set(&mut self, path: &str, content: &str) {
        self.clear(path, content);
        self.0.push(Tick {
            path: path.to_owned(),
            content: content.to_owned(),
        });
        let older = |tick: &&Tick| tick.path == path;
        if self.0.iter().filter(older).count() > OF_ONE
            && let Some(at) = self.0.iter().position(|tick| tick.path == path)
        {
            self.0.remove(at);
        }
        self.0.drain(..self.0.len().saturating_sub(KEPT));
    }

    pub fn clear(&mut self, path: &str, content: &str) {
        self.0.retain(|tick| tick.path != path || tick.content != content);
    }

    /// The files that have one, in no order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|tick| tick.path.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_ticks_are_kept() {
        let mut ticks = Ticks::default();
        for content in ["1", "2", "3", "2", "4"] {
            ticks.set("a", content);
        }
        let of_a = ["1", "2", "3", "4"].map(|content| ticks.has("a", content));
        assert_eq!(
            of_a,
            [false, true, true, true],
            "three of a file, by when they were made"
        );
        ticks.set("a", "5");
        assert!(!ticks.has("a", "3") && ticks.has("a", "2"));
        for at in 0..KEPT {
            ticks.set(&format!("f{at}"), "1");
        }
        assert_eq!(ticks.paths().count(), KEPT);
        assert!(!ticks.has("a", "5") && ticks.has("f0", "1"));
        ticks.clear("f0", "2");
        assert!(ticks.has("f0", "1"), "another content of it");
        ticks.clear("f0", "1");
        assert!(!ticks.has("f0", "1"));
    }
}
