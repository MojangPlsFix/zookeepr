//! When the sidebar asks again. Of each question one is on its way at a time: what makes it outdated meanwhile is
//! remembered and asked once it is answered, and the answer to a question that was replaced is not heard.

/// While an agent works, what is shown is asked for again this long after the last answer.
pub const POLL_MS: u64 = 3_000;
/// Without one, while the user is at the window: what an editor or another program wrote is told by nobody.
pub const IDLE_POLL_MS: u64 = 10_000;
/// The longest wait of [`poll_after`].
const POLL_MAX_MS: u64 = 60_000;

/// How long after an answer that took `took` ms to ask again: a slow repository is asked for a tenth of the time at most.
pub fn poll_after(took: u64) -> u64 {
    took.saturating_mul(10).clamp(POLL_MS, POLL_MAX_MS)
}

/// What an answer is worth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// To a question that was replaced.
    Stale,
    /// To the current one; `again`: it was outdated meanwhile.
    Fresh { again: bool },
}

/// One question that is asked over and over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topic {
    /// The serial of the question on its way, and when it left.
    flight: Option<(u64, u64)>,
    again: bool,
    /// When the last answer came, and how long it took.
    heard: Option<(u64, u64)>,
}

impl Topic {
    /// The question is to be asked: true when it goes now, false when the one on its way comes first.
    pub fn want(&mut self) -> bool {
        self.again = self.flight.is_some();
        !self.again
    }

    pub fn sent(&mut self, serial: u64, now: u64) {
        self.flight = Some((serial, now));
        self.again = false;
    }

    /// The question reads otherwise now: the answer on its way is not heard any more.
    pub fn replace(&mut self) {
        self.flight = None;
        self.again = false;
    }

    pub fn answered(&mut self, serial: u64, now: u64) -> Heard {
        match self.flight {
            Some((asked, at)) if asked == serial => {
                self.flight = None;
                self.heard = Some((now, now.saturating_sub(at)));
                Heard::Fresh {
                    again: std::mem::take(&mut self.again),
                }
            }
            _ => Heard::Stale,
        }
    }

    /// Whether it was asked or answered in the last `within` ms.
    pub fn is_fresh(&self, now: u64, within: u64) -> bool {
        let (asked, heard) = (self.flight.map(|(_, at)| at), self.heard.map(|(at, _)| at));
        asked.max(heard).is_some_and(|at| now < at + within)
    }

    pub fn waits(&self) -> bool {
        self.flight.is_some()
    }

    /// When a poll of it is due, `least` after the last answer; `None` while one is on its way or before the first.
    pub fn due(&self, least: u64) -> Option<u64> {
        let (at, took) = self.heard.filter(|_| self.flight.is_none())?;
        Some(at + poll_after(took).max(least))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_to_a_replaced_question_is_not_heard() {
        let mut topic = Topic::default();
        assert!(topic.want());
        topic.sent(1, 0);
        topic.replace();
        assert!(topic.want());
        topic.sent(2, 5);
        assert_eq!(topic.answered(1, 9), Heard::Stale);
        assert_eq!(topic.answered(2, 9), Heard::Fresh { again: false });
        assert_eq!(topic.answered(2, 9), Heard::Stale, "answered once");
    }

    #[test]
    fn many_changes_during_one_question_ask_once_more() {
        let mut topic = Topic::default();
        topic.sent(1, 0);
        assert!(!topic.want() && !topic.want());
        assert_eq!(topic.answered(1, 40), Heard::Fresh { again: true });
        assert!(topic.want());
        topic.sent(2, 40);
        assert_eq!(topic.answered(2, 50), Heard::Fresh { again: false });
    }

    #[test]
    fn a_slow_answer_slows_the_poll() {
        assert_eq!((poll_after(0), poll_after(300), poll_after(900)), (3_000, 3_000, 9_000));
        assert_eq!(poll_after(u64::MAX), 60_000);
        let mut topic = Topic::default();
        assert_eq!(topic.due(0), None);
        topic.sent(1, 100);
        assert_eq!(topic.due(0), None);
        topic.answered(1, 1_100);
        assert_eq!(topic.due(0), Some(11_100));
    }
}
