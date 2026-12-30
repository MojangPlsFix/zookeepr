//! What waits before it is told: for its moment, for the limit of its terminal, and for its tab to be listed.

use super::*;

const TAB: &str = "t_updateuiplan";
/// Longer than this no state may stand untold: the limit, and its moment.
const SURE_MS: u64 = RATE_LIMIT_MS + SETTLE_MS;

/// The app over a daemon with one agent, whose screen nobody watches unless said.
struct App {
    n: Notifier,
    view: StatusView,
    listed: Vec<Session>,
    watched: bool,
    quiet: bool,
    now_ms: u64,
    /// When the daemon raised its last `attention`.
    raised_ms: Option<u64>,
    told: Vec<(u64, Kind)>,
}

impl App {
    fn new() -> App {
        App {
            n: notifier(),
            view: says(Word::Working, 0),
            listed: c3(),
            watched: false,
            quiet: false,
            now_ms: 0,
            raised_ms: None,
            told: Vec::new(),
        }
    }

    fn look(&mut self) {
        let (now_ms, watched) = (self.now_ms, self.watched);
        let session = self.listed.first();
        let facts = |_: &str, _: &str, _| Facts {
            watched,
            ..facts(session, now_ms)
        };
        let toasts = self
            .n
            .look(now_ms, |_, _| (Now::Open(Some(&self.view)), self.quiet), facts);
        self.told.extend(toasts.into_iter().map(|t| (now_ms, t.kind)));
    }

    /// Time passes, with the looks the app itself asks for.
    fn pass(&mut self, ms: u64) {
        let end = self.now_ms + ms;
        while let Some(at) = self
            .n
            .next_due(self.now_ms)
            .map(|wait| self.now_ms + wait)
            .filter(|at| *at <= end)
        {
            self.now_ms = at;
            self.look();
        }
        self.now_ms = end;
    }

    /// The agent says `word`; the daemon raises that within its own limit (`zookeepr/src/status/attention.rs`).
    fn says(&mut self, word: Word) {
        let result = matches!(word, Word::Done | Word::Error);
        self.view = says(word, self.view.status.completion_gen + u32::from(result));
        let reason = match word {
            Word::Blocked => Some(AttentionReason::Blocked),
            Word::Error => Some(AttentionReason::Error),
            Word::Done if !self.quiet => Some(AttentionReason::Done),
            _ => None,
        };
        let silent = self.watched || self.raised_ms.is_some_and(|at| self.now_ms - at < 5_000);
        if let Some(reason) = reason.filter(|_| !silent) {
            self.raised_ms = Some(self.now_ms);
            self.n.on_attention(UBUNTU, &attention(TAB, reason), self.now_ms);
        }
        self.look();
    }

    fn told(&mut self) -> Vec<(u64, Kind)> {
        std::mem::take(&mut self.told)
    }
}

/// AC-NOTIF-26, AC-NOTIF-19: over random runs of an agent: one that asks for good is told of, exactly once, whatever came before
/// it; as soon as its moment is over where nothing was told before; nothing is told that is over; and two are never less
/// than 5 s apart.
#[test]
fn whoever_waits_for_good_is_told_of_once() {
    let mut seed = 7_u64;
    let mut random = |below: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % below
    };
    let words = [Word::Working, Word::Blocked, Word::Done, Word::Error];
    let times = [1, 50, 300, 999, 1_000, 1_001, 3_000, 4_999, 5_000, 5_001, 6_000, 9_000];
    for run in 0..3_000 {
        let mut app = App::new();
        let mut states = Vec::new();
        for step in 0..12 {
            // Never the same again: that is no change.
            let last = states.last().map_or(0, |(_, _, word): &(u64, u64, usize)| *word);
            let word = (last + 1 + random(3)) % 4;
            let ms = if step == 11 { 30_000 } else { times[random(times.len())] };
            let from = app.now_ms;
            app.says(words[word]);
            app.pass(ms);
            states.push((from, app.now_ms, word));
        }
        let told = app.told();
        assert!(
            told.windows(2).all(|two| two[1].0 - two[0].0 >= RATE_LIMIT_MS),
            "{run}: {told:?} of {states:?}"
        );
        let mut last = None;
        for (from, to, word) in &states {
            // A look at the very end of a state still sees it.
            let of: Vec<_> = told
                .iter()
                .filter(|(at, _)| (*from..=*to).contains(at))
                .filter(|(at, kind)| {
                    *kind == [Kind::Notify, Kind::Blocked, Kind::Done, Kind::Error][*word] && Some(*at) != last
                })
                .collect();
            let why = format!("{run}: {word} from {from} to {to}, {told:?} of {states:?}");
            assert!(of.len() <= 1, "{why}");
            assert!(*word == 0 || of.len() == 1 || to - from < SURE_MS, "{why}");
            let settle = if *word == 3 { 0 } else { SETTLE_MS };
            if *word != 0 && to - from >= settle && last.is_none_or(|at| from + settle >= at + RATE_LIMIT_MS) {
                assert_eq!(of.first().map(|(at, _)| *at), Some(from + settle), "{why}");
            }
            last = of.first().map(|(at, _)| *at).or(last);
        }
        assert_eq!(
            told.len(),
            {
                let within = |at: u64, word: usize| {
                    states
                        .iter()
                        .any(|(from, to, w)| *w == word && (*from..=*to).contains(&at))
                };
                told.iter()
                    .filter(|(at, kind)| {
                        within(
                            *at,
                            match kind {
                                Kind::Blocked => 1,
                                Kind::Done => 2,
                                _ => 3,
                            },
                        )
                    })
                    .count()
            },
            "{run}: what is told stands: {told:?} of {states:?}"
        );
    }
}

/// AC-NOTIF-26: the short waits before a long one, as an agent that takes a queued message has them.
#[test]
fn a_short_wait_does_not_hide_the_long_one() {
    for short in [Word::Blocked, Word::Done] {
        let mut app = App::new();
        app.says(short);
        app.pass(300);
        app.says(Word::Working);
        app.pass(2_700);
        app.says(Word::Blocked);
        app.pass(20_000);
        assert_eq!(app.told(), [(4_000, Kind::Blocked)], "{short:?}");
    }
}

/// An event and the status it speaks of may come one after the other: a result is told once by its number, while an agent that
/// waits again, whose going on was never seen, is told of again.
#[test]
fn an_event_after_its_status_tells_nothing_twice() {
    let again = |word: Word, reason| {
        let mut app = App::new();
        app.says(Word::Blocked);
        app.pass(1_000);
        assert_eq!(app.told().len(), 1);
        app.pass(4_900);
        if word != Word::Blocked {
            // The daemon's event is still on its way.
            app.raised_ms = Some(app.now_ms);
            app.says(word);
        }
        app.pass(50);
        let before = app.told().len();
        app.n.on_attention(UBUNTU, &attention(TAB, reason), app.now_ms);
        app.look();
        app.pass(20_000);
        (before, app.told().len())
    };
    assert_eq!(again(Word::Error, AttentionReason::Error), (0, 1));
    assert_eq!(again(Word::Blocked, AttentionReason::Blocked), (0, 1));
}

/// A terminal is watched for as long as the daemon may be silent about it, and a moment more; not for good.
#[test]
fn the_watch_ends() {
    let mut app = App::new();
    app.says(Word::Blocked);
    app.pass(WATCH_MS - 1);
    app.look();
    assert!(app.n.watches());
    app.pass(1);
    app.look();
    assert!(!app.n.watches());
}

/// AC-NOTIF-04: what begins before the user's eyes, or is over the limit's time still before them, is not told when he goes.
#[test]
fn what_he_watches_is_not_told_later() {
    let mut app = App::new();
    app.says(Word::Blocked);
    app.pass(300);
    app.watched = true;
    app.says(Word::Working);
    app.says(Word::Blocked);
    app.watched = false;
    app.pass(20_000);
    assert_eq!(app.told(), []);
    app.says(Word::Working);
    app.says(Word::Blocked);
    app.watched = true;
    app.pass(1_000);
    app.watched = false;
    app.pass(20_000);
    assert_eq!(app.told(), []);
}

/// AC-CLI: a finished turn of a quiet agent is not told either while the daemon is silent about it.
#[test]
fn a_quiet_agent_that_asked_is_still_quiet_when_done() {
    let mut app = App::new();
    app.quiet = true;
    app.says(Word::Blocked);
    app.pass(300);
    app.says(Word::Done);
    app.pass(20_000);
    assert_eq!(app.told(), []);
    app.says(Word::Error);
    app.pass(1);
    assert_eq!(app.told().len(), 1);
}

/// AC-NOTIF-26: a result that was seen meanwhile is not told; the reason of a newer daemon, and one of an environment that says
/// nothing now, are told as they were said.
#[test]
fn what_is_told_is_what_stands() {
    let all = c3();
    let told = |reason, now: Now<'_>| {
        let mut n = notifier();
        n.on_attention(UBUNTU, &attention(TAB, reason), 5_000);
        let mut look = |at| {
            n.look(at, |_, _| (now, false), |_, _, _| facts(Some(&all[0]), at))
                .len()
        };
        assert_eq!(look(5_000 + SETTLE_MS - 1), 0, "too early");
        let told = look(5_000 + SETTLE_MS);
        assert_eq!(look(20_000), 0, "once");
        told
    };
    use AttentionReason::{Blocked, Done, Unknown};
    let (working, seen) = (
        says(Word::Working, 0),
        StatusView {
            seen: true,
            ..says(Word::Done, 1)
        },
    );
    for (reason, now, count) in [
        (Done, Now::Open(Some(&seen)), 0),
        (Blocked, Now::Open(Some(&working)), 0),
        (Blocked, Now::Open(None), 0),
        (Unknown, Now::Open(Some(&working)), 1),
        (Blocked, Now::Unknown, 1),
        (Blocked, Now::Gone, 1),
    ] {
        assert_eq!(told(reason, now), count, "{reason:?} {now:?}");
    }
}

/// A terminal the app does not list yet raises nothing (nothing to name or open): it waits for that, up to `DEFER_MS`.
#[test]
fn attention_before_the_tab_is_listed_waits_for_it() {
    let all = c3();
    for (listed_ms, count) in [(DEFER_MS - 1, 1), (DEFER_MS, 0)] {
        let mut n = notifier();
        n.on_attention(UBUNTU, &attention("t_logincodex", AttentionReason::Blocked), 0);
        let mut look = |at, session: Option<&Session>| {
            n.look(at, |_, _| (Now::Gone, false), |_, _, _| facts(session, at))
                .len()
        };
        assert_eq!(look(SETTLE_MS, None), 0);
        if count == 0 {
            assert_eq!(look(listed_ms, None), 0);
        }
        assert_eq!(look(listed_ms, Some(&all[2])), count, "{listed_ms}");
        assert!(count == 1 || !n.watches());
    }
}

/// AC-NOTIF-26: the next look is when the first one's moment is over, counted from the look before; one that only waits for
/// its tab needs none.
#[test]
fn a_look_follows_while_one_is_to_be_told() {
    let mut n = notifier();
    assert_eq!(n.next_due(0), None);
    n.on_attention(UBUNTU, &attention("t_1", AttentionReason::Blocked), 0);
    n.on_attention(UBUNTU, &attention("t_2", AttentionReason::Done), 400);
    let look = |n: &mut Notifier, at| {
        assert!(
            n.look(at, |_, _| (Now::Gone, false), |_, _, _| facts(None, at))
                .is_empty()
        )
    };
    for (at, wait) in [(400, Some(600)), (999, Some(1)), (1_000, Some(400)), (1_400, None)] {
        look(&mut n, at);
        assert_eq!(n.next_due(at), wait, "{at}");
    }
    assert!(n.watches(), "both wait for their tabs");
}

/// The same terminal id in two environments is two; and a bounded number of an environment is watched, the oldest goes first.
#[test]
fn what_is_watched_is_bounded_per_environment() {
    let mut n = notifier();
    let blocked = |i: usize| attention(&format!("t_x{i}"), AttentionReason::Blocked);
    n.on_attention(NATIVE, &blocked(0), 0);
    for i in (0..WATCHED + 4).chain([WATCHED]) {
        n.on_attention(UBUNTU, &blocked(i), 0);
    }
    assert_eq!(n.watched.len(), 1 + WATCHED);
    assert_eq!(
        (n.watched[0].env.as_str(), n.watched[1].terminal.as_str()),
        (NATIVE, "t_x4")
    );
}
