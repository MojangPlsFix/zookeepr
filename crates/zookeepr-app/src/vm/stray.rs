//! Keys that miss what they were typed for. The terminal in front can change without the user while he types: a worktree is
//! removed, an agent closes a tab. The rest of his sentence was not meant for the terminal that is there now, where a line
//! runs or goes to an agent, so it takes none until he stops. Only then: his own click or chord, wherever it was, and a
//! terminal that comes while he does not type are heard at once. In doubt his keys go through.
//!
//! What a command brings to the front comes when he does not type, so nothing is lost there. Pure.

use std::time::{Duration, Instant};

/// It takes nothing for this long.
const LEAST: Duration = Duration::from_millis(1_000);
/// Nor before he stopped typing for this long.
const QUIET: Duration = Duration::from_millis(700);
/// He is typing until this long after his last key: then what a command brings to the front may come, and is heard.
const PAUSE: Duration = Duration::from_millis(1_000);
/// And waits no longer than this for it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Whether what a command brings to the front may come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Now,
    Wait,
    Never,
}

/// What the user types, and where.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hands {
    /// His last key in a line or a text, its Enter too.
    typed: Option<Instant>,
    /// What he is in the middle of: since when, and the terminal, or none for a text outside them. Whatever he does ends it.
    amid: Option<(Instant, Option<String>)>,
    /// He pressed or chose something since.
    acted: bool,
}

impl Hands {
    /// He wrote in the terminal of `tab`, or outside the terminals.
    pub fn wrote(&mut self, now: Instant, tab: Option<&str>) {
        self.typed = Some(now);
        self.acted = false;
        self.amid = Some((now, tab.map(str::to_owned)));
    }

    /// He ended a line, or gave a terminal a chord: more of that kind may follow, but whatever comes now comes of it.
    pub fn entered(&mut self, now: Instant) {
        self.typed = Some(now);
        self.acted = false;
        self.amid = None;
    }

    /// He pressed or chose something.
    pub fn acted(&mut self) {
        self.acted = true;
        self.amid = None;
    }

    /// He comes from outside the window, by a click there or by going to it.
    pub fn came(&mut self) {
        *self = Hands::default();
    }

    /// Whether the terminal of `tab` gets the keyboard `now` in the middle of what he types elsewhere.
    pub fn missed(&self, tab: &str, now: Instant) -> bool {
        let amid = self.amid.as_ref().filter(|(at, _)| now < *at + PAUSE);
        amid.is_some_and(|(_, own)| own.as_deref() != Some(tab))
    }

    /// How long a question that opens by itself waits: not once he pressed something, which may have asked for it.
    pub fn busy(&self, now: Instant) -> Option<Duration> {
        self.rest(now).filter(|_| !self.acted)
    }

    /// How long until he has stopped, if he types no more.
    pub fn rest(&self, now: Instant) -> Option<Duration> {
        let until = self.typed? + PAUSE;
        (until > now).then(|| until - now)
    }

    /// Whether what waits `since` then may come to the front `now`.
    pub fn turn(&self, since: Instant, now: Instant) -> Turn {
        match self.rest(now) {
            None => Turn::Now,
            Some(_) if now >= since + PATIENCE => Turn::Never,
            Some(_) => Turn::Wait,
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
    fn what_comes_waits_until_he_stops() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut hands = Hands::default();
        assert_eq!((hands.turn(at(0), at(0)), hands.rest(at(0))), (Turn::Now, None));
        hands.entered(at(100));
        assert_eq!(hands.turn(at(200), at(200)), Turn::Wait);
        assert!(hands.busy(at(200)).is_some());
        hands.acted();
        assert_eq!((hands.turn(at(200), at(200)), hands.busy(at(200))), (Turn::Wait, None));
        assert_eq!(hands.rest(at(200)), Some(Duration::from_millis(900)));
        assert_eq!(hands.turn(at(200), at(1_100)), Turn::Now);
        hands.wrote(at(10_100), None);
        assert_eq!(hands.turn(at(200), at(10_199)), Turn::Wait);
        assert_eq!(hands.turn(at(200), at(10_200)), Turn::Never, "he goes on and on");
        hands.came();
        assert_eq!(hands.turn(at(200), at(10_200)), Turn::Now);
    }

    #[test]
    fn only_a_terminal_that_comes_amid_his_typing_misses_it() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut hands = Hands::default();
        assert!(!hands.missed("t_1", at(0)), "he did nothing yet");
        hands.wrote(at(0), None);
        assert!(hands.missed("t_1", at(999)), "amid a comment");
        assert!(!hands.missed("t_1", at(1_000)), "he had stopped");
        hands.wrote(at(0), Some("t_2"));
        assert!(hands.missed("t_1", at(10)), "amid another terminal's line");
        assert!(!hands.missed("t_2", at(10)), "the same one again");
        hands.acted();
        assert!(!hands.missed("t_1", at(10)), "he pressed something");
        hands.wrote(at(0), None);
        hands.entered(at(5));
        assert!(!hands.missed("t_1", at(10)), "his command may have closed the tab");
    }
}
