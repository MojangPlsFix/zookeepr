//! In which order and how often the dirty worktrees that nobody has selected are counted: one at a time, each at most every
//! [`EVERY`], and git works for them at most one part in [`SHARE`] of the time. What changed in the meantime is counted when its time
//! comes.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use super::{Dirty, ms};

/// A worktree is not counted again sooner.
const EVERY: Duration = Duration::from_secs(10);
/// One part of the time is git's, the others are left to everything else.
const SHARE: u32 = 10;
/// The longest sleep: the window may lose the focus, and then the thread ends.
const NAP: Duration = Duration::from_secs(1);

/// What the counting thread does next.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    Count(Dirty),
    Wait(Duration),
    /// The thread ends.
    Done,
}

#[derive(Default)]
pub(super) struct Others {
    waiting: VecDeque<Dirty>,
    /// When, in ms of the core's clock, the worktree at a path was counted last.
    counted: HashMap<String, u64>,
    /// Until then nothing is counted, for the work that was done.
    rest: u64,
    /// A thread counts.
    running: bool,
}

impl Others {
    /// `of` is to be counted; one that waits already keeps its place.
    pub(super) fn add(&mut self, of: Dirty) {
        if !self.waiting.contains(&of) {
            self.waiting.push_back(of);
        }
    }

    /// Whether a thread is to be started for those that wait.
    pub(super) fn start(&mut self) -> bool {
        !std::mem::replace(&mut self.running, true)
    }

    pub(super) fn stop(&mut self) {
        self.running = false;
        self.waiting.clear();
        self.counted.clear();
    }

    /// The first one whose time has come; `watched` while somebody looks.
    pub(super) fn next(&mut self, watched: bool, now: u64) -> Next {
        if !watched || self.waiting.is_empty() {
            self.running = false;
            self.waiting.clear();
            let recent = |at: &mut u64| now < at.saturating_add(ms(EVERY));
            self.counted.retain(|_, at| recent(at));
            return Next::Done;
        }
        let due = |of: &Dirty| {
            let again = self.counted.get(&of.path).map_or(0, |at| at + ms(EVERY));
            again.max(self.rest)
        };
        let first = (0..self.waiting.len()).min_by_key(|&at| due(&self.waiting[at]));
        let wait = first.map_or(0, |at| due(&self.waiting[at]).saturating_sub(now));
        if wait > 0 {
            return Next::Wait(Duration::from_millis(wait).min(NAP));
        }
        first
            .and_then(|at| self.waiting.remove(at))
            .map_or(Next::Done, Next::Count)
    }

    /// The worktree at `path` is counted, for which git worked so long.
    pub(super) fn counted(&mut self, path: &str, worked: Duration, now: u64) {
        self.counted.insert(path.to_owned(), now);
        self.rest = now + ms(worked * (SHARE - 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirty(name: &str) -> Dirty {
        Dirty {
            root: "/p".to_owned(),
            id: serde_json::from_value(serde_json::json!(format!("w_{name}"))).expect("an id"),
            path: format!("/p/{name}"),
        }
    }

    #[test]
    fn each_has_its_turn_and_git_its_share() {
        let mut others = Others::default();
        others.add(dirty("a"));
        others.add(dirty("b"));
        others.add(dirty("a"));
        assert!(others.start() && !others.start(), "one thread");
        assert_eq!(others.next(true, 1_000), Next::Count(dirty("a")));
        others.counted("/p/a", Duration::from_millis(50), 1_050);
        // 50 ms of work, 450 ms of rest.
        assert_eq!(others.next(true, 1_050), Next::Wait(Duration::from_millis(450)));
        assert_eq!(others.next(true, 1_500), Next::Count(dirty("b")));
        others.counted("/p/b", Duration::ZERO, 1_500);
        // What changed meanwhile waits for its time, and lets one that came later go first.
        others.add(dirty("a"));
        assert_eq!(others.next(true, 1_500), Next::Wait(NAP));
        others.add(dirty("c"));
        assert_eq!(others.next(true, 1_501), Next::Count(dirty("c")));
        assert_eq!(others.next(true, 11_049), Next::Wait(Duration::from_millis(1)));
        assert_eq!(others.next(true, 11_050), Next::Count(dirty("a")));
        assert_eq!(others.next(true, 11_050), Next::Done);
        assert!(others.start(), "the next one starts a thread again");
    }

    #[test]
    fn nobody_looking_ends_it() {
        let mut others = Others::default();
        others.add(dirty("a"));
        assert!(others.start());
        assert_eq!(others.next(false, 0), Next::Done);
        assert_eq!(
            others.next(true, 0),
            Next::Done,
            "what is outdated is asked anew with the focus"
        );
        assert!(others.start());
    }
}
