//! Keys that miss what they were typed for. The terminal in front can change without the user: a core connects again, a
//! worktree is removed, an agent shows another one. What he goes on typing was not meant for the terminal that is there now,
//! where a line runs or goes to an agent, so it takes none until he has seen it. Pure.

use std::time::{Duration, Instant};

/// It takes nothing for this long.
const LEAST: Duration = Duration::from_millis(1_000);
/// Nor before he stopped typing for this long.
const QUIET: Duration = Duration::from_millis(700);

/// What the user did last, by which a terminal that gets the keyboard knows whether he brought it there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Last {
    /// He pressed, chose or sent something; `boxed`: with the keyboard in a comment box.
    #[default]
    Acted,
    ActedBoxed,
    /// He was writing, in the terminal of this tab or outside the terminals.
    Wrote(Option<String>),
}

impl Last {
    /// Whether the terminal of tab `now` gets the keyboard without him; `boxed`: it was in a comment box until now.
    pub fn missed(&self, now: &str, boxed: bool) -> bool {
        match self {
            Last::Wrote(tab) => tab.as_deref() != Some(now),
            Last::Acted => boxed,
            Last::ActedBoxed => false,
        }
    }
}

/// While a terminal takes no keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Deaf(Option<Instant>);

impl Deaf {
    pub fn begin(&mut self, now: Instant) {
        self.0 = Some(now + LEAST);
    }

    pub fn end(&mut self) {
        self.0 = None;
    }

    /// Whether it takes no keys at `now`, and nobody typed.
    #[must_use]
    pub fn lasts(self, now: Instant) -> bool {
        self.0.is_some_and(|until| now < until)
    }

    /// Whether a key typed at `now` is dropped.
    pub fn drops(&mut self, now: Instant) -> bool {
        let Some(until) = self.0.filter(|until| now < *until) else {
            self.0 = None;
            return false;
        };
        self.0 = Some(until.max(now + QUIET));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_is_dropped_to_its_end_and_what_comes_after_a_pause_is_taken() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut deaf = Deaf::default();
        assert!(!deaf.drops(at(0)));
        deaf.begin(at(0));
        for ms in (100..5_000).step_by(300) {
            assert!(deaf.drops(at(ms)), "{ms}");
        }
        assert!(!deaf.drops(at(6_000)));
        assert!(!deaf.drops(at(6_050)));
    }

    #[test]
    fn a_terminal_he_went_to_himself_takes_his_keys() {
        let wrote = |tab: Option<&str>| Last::Wrote(tab.map(str::to_owned));
        assert!(wrote(None).missed("t_1", false), "from a page");
        assert!(wrote(Some("t_2")).missed("t_1", false), "from another terminal");
        assert!(!wrote(Some("t_1")).missed("t_1", false), "the same one again");
        assert!(!Last::Acted.missed("t_1", false));
        assert!(Last::Acted.missed("t_1", true), "the box opened, and went without him");
        assert!(!Last::ActedBoxed.missed("t_1", true), "he left the box");
    }
}
