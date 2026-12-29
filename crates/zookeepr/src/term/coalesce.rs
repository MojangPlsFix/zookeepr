//! Rate limits for what a terminal's VT reports (M1.T8, PLAN §Events): title and cwd changes reach clients at
//! most 4 times a second per field, `activity` at most once a second per terminal. Pure: every call takes the
//! time, so tests drive it with an injected clock.
//!
//! - A field is coalesced on the trailing edge. A change after a quiet period opens a window of
//!   [`FIELD_INTERVAL`]; later changes inside the window only replace the pending value; once the window ends
//!   the latest value is emitted, unless it equals the last emitted one. Emissions of one field are therefore at
//!   least [`FIELD_INTERVAL`] apart and the last one always carries the final value.
//! - A clipboard write after a quiet spell goes at once; further ones at most every [`FIELD_INTERVAL`], the latest
//!   winning. The same text is sent again: the clipboard may hold something else by now.
//! - `activity` is a pulse on the leading edge: the first output after [`ACTIVITY_INTERVAL`] of no pulse emits one. What
//!   comes before the interval is over is told by one more at its end, so the last word of a program is never missed.

use std::time::{Duration, Instant};

use zookeepr_proto::terminal::CommandState;

/// Shortest time between two emissions of one field (≤ 4 Hz).
pub const FIELD_INTERVAL: Duration = Duration::from_millis(250);

/// Shortest time between two `activity` pulses of one terminal (≤ 1 Hz).
pub const ACTIVITY_INTERVAL: Duration = Duration::from_secs(1);

/// One coalesced field.
#[derive(Debug)]
pub struct Field<T> {
    /// The value clients have.
    emitted: Option<T>,
    /// The latest change and the end of its window.
    pending: Option<(T, Instant)>,
}

impl<T: PartialEq + Clone> Field<T> {
    pub const fn new() -> Field<T> {
        Field {
            emitted: None,
            pending: None,
        }
    }

    /// Records a change at `now`. Returns the end of the window when this change opened one: the caller flushes
    /// at that time. A change while a window is open, or one back to the emitted value with none open, schedules
    /// nothing.
    pub fn set(&mut self, value: T, now: Instant) -> Option<Instant> {
        match &mut self.pending {
            Some((pending, _)) => {
                *pending = value;
                None
            }
            None if self.emitted.as_ref() == Some(&value) => None,
            None => {
                let due = now + FIELD_INTERVAL;
                self.pending = Some((value, due));
                Some(due)
            }
        }
    }

    /// The value to emit at `now`: the pending one once its window has ended, unless it equals the emitted one.
    pub fn flush(&mut self, now: Instant) -> Option<T> {
        let (value, due) = self.pending.take()?;
        if now < due {
            self.pending = Some((value, due));
            return None;
        }
        if self.emitted.as_ref() == Some(&value) {
            return None;
        }
        self.emitted = Some(value.clone());
        Some(value)
    }

    /// End of the open window, if any.
    pub fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|&(_, due)| due)
    }
}

impl<T: PartialEq + Clone> Default for Field<T> {
    fn default() -> Field<T> {
        Field::new()
    }
}

/// The `activity` pulse limiter.
#[derive(Debug, Default)]
pub struct Pulse {
    last: Option<Instant>,
    /// Output came since the last pulse: the next one goes out then.
    due: Option<Instant>,
}

/// What an output chunk does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beat {
    Now,
    /// The first within the interval: the caller flushes at that time.
    Due(Instant),
    Held,
}

impl Pulse {
    /// Output at `now`.
    pub fn hit(&mut self, now: Instant) -> Beat {
        if self.due.take_if(|due| *due <= now).is_none() && self.due.is_some() {
            return Beat::Held;
        }
        match self.last.map(|last| last + ACTIVITY_INTERVAL).filter(|due| *due > now) {
            Some(due) => {
                self.due = Some(due);
                Beat::Due(due)
            }
            None => {
                self.last = Some(now);
                Beat::Now
            }
        }
    }

    fn flush(&mut self, now: Instant) -> bool {
        let beats = self.due.take_if(|due| *due <= now).is_some();
        if beats {
            self.last = Some(now);
        }
        beats
    }
}

/// What becomes of a clipboard write.
#[derive(Debug, PartialEq, Eq)]
pub enum Copy {
    Now(String),
    /// Held until then; the caller flushes at that time.
    Due(Instant),
    /// Held in place of the one already waiting.
    Held,
}

/// The clipboard writes of one terminal.
#[derive(Debug, Default)]
struct Copies {
    sent: Option<Instant>,
    pending: Option<(String, Instant)>,
}

impl Copies {
    fn set(&mut self, text: String, now: Instant) -> Copy {
        if let Some((pending, _)) = &mut self.pending {
            *pending = text;
            return Copy::Held;
        }
        match self.sent.map(|sent| sent + FIELD_INTERVAL).filter(|due| *due > now) {
            Some(due) => {
                self.pending = Some((text, due));
                Copy::Due(due)
            }
            None => {
                self.sent = Some(now);
                Copy::Now(text)
            }
        }
    }

    fn flush(&mut self, now: Instant) -> Option<String> {
        if self.pending.as_ref().is_none_or(|(_, due)| now < *due) {
            return None;
        }
        self.sent = Some(now);
        self.pending.take().map(|(text, _)| text)
    }
}

/// A coalesced change of one terminal field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Title(String),
    Cwd(String),
    Clipboard(String),
    Command(CommandState),
    Activity,
}

/// Everything rate-limited about one terminal.
#[derive(Debug, Default)]
pub struct Coalescer {
    title: Field<String>,
    cwd: Field<String>,
    command: Field<CommandState>,
    activity: Pulse,
    copies: Copies,
}

impl Coalescer {
    pub fn new() -> Coalescer {
        Coalescer::default()
    }

    /// A title change (OSC 0/2, or empty after a reset); see [`Field::set`] for the result.
    pub fn title(&mut self, title: &str, now: Instant) -> Option<Instant> {
        self.title.set(title.to_owned(), now)
    }

    /// A cwd report; see [`Field::set`] for the result.
    pub fn cwd(&mut self, cwd: &str, now: Instant) -> Option<Instant> {
        self.cwd.set(cwd.to_owned(), now)
    }

    /// A command began or ended; one that is over within the window leaves only its end, and nothing when that is what
    /// clients have.
    pub fn command(&mut self, state: CommandState, now: Instant) -> Option<Instant> {
        self.command.set(state, now)
    }

    /// A clipboard write.
    pub fn copy(&mut self, text: String, now: Instant) -> Copy {
        self.copies.set(text, now)
    }

    /// An output chunk: what becomes of its `activity` pulse.
    pub fn output(&mut self, now: Instant) -> Beat {
        self.activity.hit(now)
    }

    /// The changes due at `now`, title first.
    pub fn flush(&mut self, now: Instant) -> impl Iterator<Item = Change> + use<> {
        let title = self.title.flush(now).map(Change::Title);
        let cwd = self.cwd.flush(now).map(Change::Cwd);
        let copy = self.copies.flush(now).map(Change::Clipboard);
        let command = self.command.flush(now).map(Change::Command);
        let activity = self.activity.flush(now).then_some(Change::Activity);
        title.into_iter().chain(cwd).chain(copy).chain(command).chain(activity)
    }

    /// The earliest end of an open window, if any.
    pub fn deadline(&self) -> Option<Instant> {
        let copy = self.copies.pending.as_ref().map(|&(_, due)| due);
        [
            self.title.deadline(),
            self.cwd.deadline(),
            copy,
            self.command.deadline(),
            self.activity.due,
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Whether an OSC 7 report's host names this machine: none, empty, `localhost` or `hostname` (ASCII case is
/// ignored). A report from another host (a shell over ssh) is not this terminal's cwd.
pub fn is_local_host(host: Option<&str>, hostname: &str) -> bool {
    match host {
        None => true,
        Some(host) => host.is_empty() || host.eq_ignore_ascii_case("localhost") || host.eq_ignore_ascii_case(hostname),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn first_change_opens_a_window_and_emits_at_its_end() {
        let t0 = Instant::now();
        let mut field = Field::new();
        assert_eq!(field.set("a", t0), Some(at(t0, 250)));
        assert_eq!(field.deadline(), Some(at(t0, 250)));
        assert_eq!(field.flush(at(t0, 249)), None);
        assert_eq!(
            field.deadline(),
            Some(at(t0, 250)),
            "an early flush keeps the pending value"
        );
        assert_eq!(field.flush(at(t0, 250)), Some("a"));
        assert_eq!(field.deadline(), None);
        assert_eq!(field.flush(at(t0, 900)), None, "emitted once");
    }

    #[test]
    fn changes_inside_a_window_keep_only_the_latest() {
        let t0 = Instant::now();
        let mut field = Field::new();
        assert_eq!(field.set("a", t0), Some(at(t0, 250)));
        assert_eq!(field.set("b", at(t0, 100)), None);
        assert_eq!(field.set("c", at(t0, 249)), None);
        assert_eq!(
            field.deadline(),
            Some(at(t0, 250)),
            "later changes do not extend the window"
        );
        assert_eq!(field.flush(at(t0, 250)), Some("c"));
    }

    #[test]
    fn unchanged_values_emit_nothing() {
        let t0 = Instant::now();
        let mut field = Field::new();
        field.set("a", t0);
        assert_eq!(field.flush(at(t0, 250)), Some("a"));
        assert_eq!(field.set("a", at(t0, 300)), None, "same as emitted: no window");
        assert_eq!(field.deadline(), None);
        assert_eq!(field.set("b", at(t0, 400)), Some(at(t0, 650)));
        assert_eq!(field.set("a", at(t0, 500)), None);
        assert_eq!(
            field.flush(at(t0, 650)),
            None,
            "back to the emitted value before the window ended"
        );
        assert_eq!(field.deadline(), None);
        assert_eq!(
            field.set("b", at(t0, 700)),
            Some(at(t0, 950)),
            "a new window opens after the dropped one"
        );
    }

    /// AC-VT-17 (pure half): 100 changes within 1 s give ≤ 4 emissions, the last carrying the final value.
    #[test]
    fn hundred_changes_in_a_second_emit_at_most_four() {
        let t0 = Instant::now();
        let mut field = Field::new();
        let mut emitted = Vec::new();
        let mut deadline = None;
        for i in 0..100u64 {
            let now = at(t0, i * 10);
            if deadline.is_some_and(|due| due <= now) {
                emitted.extend(field.flush(now));
                deadline = None;
            }
            deadline = field.set(format!("t{i}"), now).or(deadline);
        }
        let due = deadline.expect("the last changes are pending");
        emitted.extend(field.flush(due));
        assert!(emitted.len() <= 4, "{emitted:?}");
        assert_eq!(emitted.last().map(String::as_str), Some("t99"));
        assert!(due <= at(t0, 1000));
    }

    #[test]
    fn pulse_at_most_once_a_second_and_never_misses_the_last_output() {
        let t0 = Instant::now();
        let mut pulse = Pulse::default();
        assert_eq!(pulse.hit(t0), Beat::Now);
        assert_eq!(pulse.hit(at(t0, 1)), Beat::Due(at(t0, 1000)));
        assert!((2..1000u64).all(|ms| pulse.hit(at(t0, ms)) == Beat::Held));
        assert!(!pulse.flush(at(t0, 999)));
        assert!(pulse.flush(at(t0, 1000)));
        assert!(!pulse.flush(at(t0, 2500)), "told once, and nothing while it is quiet");
        assert_eq!(pulse.hit(at(t0, 1999)), Beat::Due(at(t0, 2000)));
        assert!(pulse.flush(at(t0, 2000)));
        assert_eq!(pulse.hit(at(t0, 3000)), Beat::Now);
        assert_eq!(
            pulse.hit(t0),
            Beat::Due(at(t0, 4000)),
            "a clock going backwards emits nothing"
        );
    }

    #[test]
    fn coalescer_keeps_fields_apart() {
        let t0 = Instant::now();
        let mut c = Coalescer::new();
        assert_eq!(c.deadline(), None);
        assert_eq!(c.title("t", t0), Some(at(t0, 250)));
        assert_eq!(c.cwd("/a", at(t0, 100)), Some(at(t0, 350)));
        assert_eq!(c.deadline(), Some(at(t0, 250)));
        assert_eq!(c.flush(at(t0, 250)).collect::<Vec<_>>(), [Change::Title("t".into())]);
        assert_eq!(c.deadline(), Some(at(t0, 350)));
        assert_eq!(c.title("u", at(t0, 300)), Some(at(t0, 550)));
        assert_eq!(c.deadline(), Some(at(t0, 350)));
        assert_eq!(c.flush(at(t0, 350)).collect::<Vec<_>>(), [Change::Cwd("/a".into())]);
        assert_eq!(c.deadline(), Some(at(t0, 550)));
        assert_eq!(c.cwd("/b", at(t0, 400)), Some(at(t0, 650)));
        assert_eq!(c.deadline(), Some(at(t0, 550)), "the earlier window first");
        assert_eq!(
            c.flush(at(t0, 700)).collect::<Vec<_>>(),
            [Change::Title("u".into()), Change::Cwd("/b".into())]
        );
        assert_eq!(c.output(t0), Beat::Now);
        assert_eq!(c.output(at(t0, 999)), Beat::Due(at(t0, 1000)));
        assert_eq!(c.deadline(), Some(at(t0, 1000)));
        assert_eq!(c.flush(at(t0, 1000)).collect::<Vec<_>>(), [Change::Activity]);
    }

    #[test]
    fn local_hosts() {
        assert!(is_local_host(None, "box"));
        assert!(is_local_host(Some(""), "box"));
        assert!(is_local_host(Some("LocalHost"), "box"));
        assert!(is_local_host(Some("BOX"), "box"));
        assert!(!is_local_host(Some("other"), "box"));
        assert!(!is_local_host(Some("box2"), "box"));
    }

    #[test]
    fn a_copy_goes_at_once_and_a_burst_of_them_ends_with_the_last() {
        let t0 = Instant::now();
        let mut c = Coalescer::new();
        assert_eq!(c.copy("a".into(), t0), Copy::Now("a".into()));
        assert_eq!(c.copy("b".into(), at(t0, 100)), Copy::Due(at(t0, 250)));
        assert_eq!(c.copy("c".into(), at(t0, 249)), Copy::Held);
        assert_eq!(c.deadline(), Some(at(t0, 250)));
        assert_eq!(c.flush(at(t0, 249)).count(), 0);
        assert_eq!(
            c.flush(at(t0, 250)).collect::<Vec<_>>(),
            [Change::Clipboard("c".into())]
        );
        // The same text later is sent again: something else may be on the clipboard by now.
        assert_eq!(c.copy("c".into(), at(t0, 900)), Copy::Now("c".into()));
        // A title that waits longer than a copy stays due after the copy went.
        assert_eq!(c.title("t", at(t0, 1000)), Some(at(t0, 1250)));
        assert_eq!(c.copy("d".into(), at(t0, 1100)), Copy::Due(at(t0, 1150)));
        assert_eq!(c.flush(at(t0, 1150)).count(), 1);
        assert_eq!(c.deadline(), Some(at(t0, 1250)));
    }

    /// AC-TABS-41: a command that is over at once leaves only its end, and the same end again nothing.
    #[test]
    fn a_short_command_tells_only_how_it_ended() {
        let t0 = Instant::now();
        let mut c = Coalescer::new();
        let ended = |code| CommandState::Ended { code: Some(code) };
        assert_eq!(c.command(CommandState::Running, t0), Some(at(t0, 250)));
        assert_eq!(c.command(ended(0), at(t0, 10)), None);
        assert_eq!(c.deadline(), Some(at(t0, 250)));
        assert_eq!(c.flush(at(t0, 250)).collect::<Vec<_>>(), [Change::Command(ended(0))]);
        c.command(CommandState::Running, at(t0, 300));
        c.command(ended(0), at(t0, 310));
        assert_eq!(c.flush(at(t0, 550)).count(), 0);
        c.command(CommandState::Running, at(t0, 600));
        let long = c.flush(at(t0, 850)).collect::<Vec<_>>();
        assert_eq!(long, [Change::Command(CommandState::Running)]);
    }
}
