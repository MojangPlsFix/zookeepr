use super::*;

const T0: i64 = 1_700_000_000_000;
const S: i64 = 1_000;
const MIN: i64 = 60 * S;
const NONE: SeenAll = [None; 3];

fn watched() -> Scheduler {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.set_watched(true, T0);
    s
}

fn ix(p: Provider) -> usize {
    index(p)
}

fn fail(failure: Failure, auth: bool, retry_after_ms: Option<i64>) -> FetchError {
    let mut err = FetchError::new(failure, Source::CodexHttp);
    err.auth = auth;
    err.retry_after_ms = retry_after_ms;
    err
}

fn unauthorized() -> FetchError {
    fail(Failure::StaleToken, true, None)
}

fn network() -> FetchError {
    fail(Failure::Network, false, None)
}

/// A scheduler driven the way the thread does: sleep to the next deadline, fetch what is due, record the answer
/// the script gives for that provider.
struct Sim {
    s: Scheduler,
    seen: SeenAll,
    now: i64,
    log: Vec<(Provider, i64)>,
    script: [Result<(), FetchError>; 3],
}

impl Sim {
    fn new(s: Scheduler) -> Self {
        Self {
            s,
            seen: NONE,
            now: T0,
            log: Vec::new(),
            script: [Ok(()), Ok(()), Ok(())],
        }
    }

    fn calls(&self, p: Provider) -> Vec<i64> {
        self.log.iter().filter(|(q, _)| *q == p).map(|(_, at)| *at).collect()
    }

    fn complete(&mut self, p: Provider) {
        self.log.push((p, self.now));
        let result = self.script[ix(p)].clone();
        self.s.finish(p, result.as_ref().copied(), self.now);
        self.s.end_flight(p);
        self.seen[ix(p)] = Some(Seen {
            checked_at_ms: self.now,
            statusline: false,
        });
    }

    fn run_until(&mut self, end: i64) {
        for _ in 0..10_000 {
            let Some(at) = self.s.next_deadline(&self.seen) else {
                break;
            };
            if at > end {
                break;
            }
            self.now = self.now.max(at);
            for p in self.s.due(self.now, &self.seen) {
                self.complete(p);
            }
        }
        self.now = self.now.max(end);
    }
}

fn codex_only() -> Sim {
    Sim::new(Scheduler::new(&[Provider::Codex], UsageSwitches::default()))
}

#[test]
fn unwatched_has_no_timer_and_no_fetch() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    assert!(!s.watched());
    assert_eq!(
        s.next_deadline(&NONE),
        None,
        "no deadline, so the thread blocks in recv()"
    );
    assert!(s.due(T0 + 30 * MIN, &NONE).is_empty());
    s.set_watched(true, T0);
    assert!(s.watched());
    assert_eq!(s.next_deadline(&NONE), Some(T0 + S));
    s.set_watched(false, T0 + 5);
    assert_eq!(s.next_deadline(&NONE), None, "EOF or focus lost drops the timer");
    assert!(s.due(T0 + 30 * MIN, &NONE).is_empty());
    assert!(!s.any_in_flight());
}

#[test]
fn watching_twice_keeps_the_first_start() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.set_watched(true, T0);
    s.set_watched(true, T0 + 10 * S);
    assert_eq!(s.next_deadline(&NONE), Some(T0 + S));
}

#[test]
fn new_install_fetches_every_provider_one_second_after_the_watch_began() {
    let mut s = watched();
    assert!(s.due(T0 + S - 1, &NONE).is_empty());
    assert_eq!(s.due(T0 + S, &NONE), Provider::ALL);
    assert!(s.any_in_flight());
    assert!(
        s.due(T0 + S, &NONE).is_empty(),
        "a provider in flight is not fetched twice"
    );
    assert_eq!(s.next_deadline(&NONE), None);
}

#[test]
fn only_registered_providers_are_scheduled() {
    let mut s = Scheduler::new(&[Provider::Codex], UsageSwitches::default());
    s.set_watched(true, T0);
    assert_eq!(s.due(T0 + S, &NONE), [Provider::Codex]);
}

#[test]
fn a_provider_registered_later_is_scheduled_from_then_on() {
    let mut s = Scheduler::new(&[], UsageSwitches::default());
    s.set_watched(true, T0);
    assert!(s.due(T0 + S, &NONE).is_empty());
    s.register(Provider::Copilot);
    assert_eq!(s.due(T0 + S, &NONE), [Provider::Copilot]);
}

#[test]
fn regular_cadence_15_min() {
    let mut sim = Sim::new(watched());
    sim.run_until(T0 + S + 60 * MIN);
    for p in Provider::ALL {
        let expected: Vec<i64> = (0..5).map(|k| T0 + S + k * 15 * MIN).collect();
        assert_eq!(sim.calls(p), expected, "{p:?}: the first fetch, then one every 15 min");
    }
}

#[test]
fn refocus_refetch_threshold() {
    // 4 min 59 s old: not fetched; the cadence carries on from its last check.
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.set_watched(true, T0);
    let fresh = [Some(Seen {
        checked_at_ms: T0 - 5 * MIN + S,
        statusline: false,
    }); 3];
    assert!(s.due(T0 + 10 * S, &fresh).is_empty());
    assert_eq!(s.next_deadline(&fresh), Some(T0 - 5 * MIN + S + 15 * MIN));
    // 5 min old: fetched once, one second after the watch began.
    let old = [Some(Seen {
        checked_at_ms: T0 - 5 * MIN,
        statusline: false,
    }); 3];
    assert_eq!(s.next_deadline(&old), Some(T0 + S));
    assert_eq!(s.due(T0 + S, &old), Provider::ALL);
}

#[test]
fn refocusing_ten_times_within_five_minutes_adds_no_calls() {
    let mut sim = Sim::new(Scheduler::new(&Provider::ALL, UsageSwitches::default()));
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + 10 * S);
    assert_eq!(sim.log.len(), 3);
    for k in 1..=10 {
        sim.s.set_watched(false, sim.now);
        sim.run_until(sim.now + 5 * S);
        sim.s.set_watched(true, sim.now);
        sim.run_until(sim.now + 15 * S);
        assert_eq!(sim.log.len(), 3, "refocus {k}");
    }
    assert!(sim.now - T0 < 5 * MIN);
}

#[test]
fn credential_change_while_unwatched_no_fetch() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    let sig = |len| [Some(Signature { len, mtime_ms: 5 })];
    assert!(!s.observe(Provider::Codex, &sig(10)), "the first look is a baseline");
    // A failure with a long `Retry-After` and a strike on record.
    s.finish(
        Provider::Codex,
        Err(&fail(Failure::StaleToken, true, Some(600_000))),
        T0,
    );
    assert_eq!(
        s.manual(&[Provider::Codex], &UsageSwitches::default(), T0 + MIN)
            .throttled
            .len(),
        1
    );
    assert!(s.observe(Provider::Codex, &sig(11)), "a changed length");
    assert_eq!(
        s.next_deadline(&NONE),
        None,
        "invalidated while unwatched: nothing is scheduled"
    );
    assert!(s.due(T0 + 30 * MIN, &NONE).is_empty(), "and nothing is fetched");
    // The backoff and `Retry-After` are gone: a manual reload goes through.
    let plan = s.manual(&[Provider::Codex], &UsageSwitches::default(), T0 + 2 * MIN);
    assert_eq!((plan.fetch, plan.throttled.len()), (vec![Provider::Codex], 0));
    s.end_flight(Provider::Codex);
    // On the next watch the provider has no reading: fetched one second after it began.
    s.set_watched(true, T0 + 40 * MIN);
    assert_eq!(s.next_deadline(&NONE), Some(T0 + 40 * MIN + S));
}

#[test]
fn a_second_credential_file_counts_and_a_steady_one_does_not() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    let a = Some(Signature { len: 1, mtime_ms: 1 });
    let b = Some(Signature { len: 2, mtime_ms: 2 });
    assert!(!s.observe(Provider::Copilot, &[a, b]));
    assert!(!s.observe(Provider::Copilot, &[a, b]));
    assert!(s.observe(Provider::Copilot, &[a, None]), "the second file went away");
    assert!(!s.observe(Provider::Copilot, &[a, None]));
    assert!(!s.observe(Provider::Claude, &[a, b]), "files are watched per provider");
}

#[test]
fn failure_backoff_sequence() {
    for failure in [Failure::Network, Failure::Server, Failure::Parse, Failure::RateLimited] {
        let mut sim = codex_only();
        sim.script[ix(Provider::Codex)] = Err(fail(failure, false, None));
        sim.s.set_watched(true, T0);
        sim.run_until(T0 + S + 8 * 60 * MIN);
        let calls = sim.calls(Provider::Codex);
        let gaps: Vec<i64> = calls.windows(2).map(|w| (w[1] - w[0]) / S).collect();
        assert_eq!(gaps[..6], [30, 60, 120, 240, 480, 900], "{failure:?}");
        assert_eq!(gaps[6], 900, "capped at 15 min");
    }
}

#[test]
fn authentication_failures_use_the_same_delays_until_the_hold() {
    let mut sim = codex_only();
    sim.script[ix(Provider::Codex)] = Err(unauthorized());
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + 60 * MIN);
    let calls = sim.calls(Provider::Codex);
    assert_eq!(
        calls,
        [T0 + S, T0 + 31 * S, T0 + 91 * S],
        "30 s then 60 s, then the hold"
    );
}

#[test]
fn success_resets_the_streak_and_the_cadence_returns() {
    let mut sim = codex_only();
    sim.script[ix(Provider::Codex)] = Err(network());
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + S + 31 * S);
    assert_eq!(sim.calls(Provider::Codex).len(), 2);
    sim.script[ix(Provider::Codex)] = Ok(());
    sim.run_until(T0 + S + 31 * S + 60 * S);
    assert_eq!(
        sim.calls(Provider::Codex).len(),
        3,
        "the third try, 60 s after the second"
    );
    assert_eq!(sim.s.next_deadline(&sim.seen), Some(T0 + 91 * S + 15 * MIN));
    sim.script[ix(Provider::Codex)] = Err(network());
    sim.run_until(T0 + 91 * S + 15 * MIN);
    sim.run_until(T0 + 91 * S + 15 * MIN + 30 * S);
    let calls = sim.calls(Provider::Codex);
    assert_eq!(
        calls[4] - calls[3],
        30 * S,
        "a failure after a success starts at 30 s again"
    );
}

#[test]
fn no_retry_answers_end_automatic_fetching_until_the_credentials_change() {
    for failure in [Failure::MissingScope, Failure::NoSubscription, Failure::Unavailable] {
        let mut sim = codex_only();
        sim.script[ix(Provider::Codex)] = Err(fail(failure, false, None));
        sim.s.set_watched(true, T0);
        sim.run_until(T0 + 120 * MIN);
        assert_eq!(sim.calls(Provider::Codex), [T0 + S], "{failure:?}");
        assert_eq!(sim.s.next_deadline(&sim.seen), None);
        sim.s
            .observe(Provider::Codex, &[Some(Signature { len: 1, mtime_ms: 1 })]);
        sim.s
            .observe(Provider::Codex, &[Some(Signature { len: 2, mtime_ms: 1 })]);
        sim.seen = NONE;
        assert!(sim.s.next_deadline(&sim.seen).is_some(), "{failure:?}");
    }
}

#[test]
fn retry_after_binding_and_capped() {
    let all = UsageSwitches::default();
    let mut sim = codex_only();
    sim.script[ix(Provider::Codex)] = Err(fail(Failure::RateLimited, false, Some(120 * S)));
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + S + 119 * S);
    assert_eq!(sim.calls(Provider::Codex), [T0 + S], "binding over the 30 s backoff");
    let plan = sim.s.manual(&[Provider::Codex], &all, T0 + 60 * S);
    assert_eq!(
        plan.throttled,
        [Throttled {
            provider: Provider::Codex,
            until_ms: T0 + S + 120 * S,
            reason: ThrottleReason::RetryAfter
        }]
    );
    assert!(plan.fetch.is_empty());
    sim.run_until(T0 + S + 120 * S);
    assert_eq!(sim.calls(Provider::Codex), [T0 + S, T0 + S + 120 * S]);

    // A manual reload is bound too, and goes through at the very end of it.
    let mut s = Scheduler::new(&Provider::ALL, all);
    let saved = s.finish(
        Provider::Codex,
        Err(&fail(Failure::RateLimited, false, Some(120 * S))),
        T0,
    );
    assert_eq!(saved.retry_at_ms, Some(T0 + 120 * S));
    assert!(s.manual(&[Provider::Codex], &all, T0 + 120 * S - 1).fetch.is_empty());
    assert_eq!(
        s.manual(&[Provider::Codex], &all, T0 + 120 * S).fetch,
        [Provider::Codex]
    );

    // Capped at 24 h.
    let mut s = Scheduler::new(&Provider::ALL, all);
    let day = 24 * 60 * MIN;
    let saved = s.finish(
        Provider::Codex,
        Err(&fail(Failure::RateLimited, false, Some(3 * day))),
        T0,
    );
    assert_eq!(saved.retry_at_ms, Some(T0 + day));
    let plan = s.manual(&[Provider::Codex], &all, T0 + MIN);
    assert_eq!(plan.throttled[0].until_ms, T0 + day);
}

#[test]
fn manual_min_interval_30s() {
    let all = UsageSwitches::default();
    let mut s = Scheduler::new(&Provider::ALL, all);
    let wanted = [Provider::Codex, Provider::Copilot];
    assert!(!s.watched(), "a manual reload does not need the watch");
    let first = s.manual(&wanted, &all, T0);
    assert_eq!(first.fetch, wanted);
    s.end_flight(Provider::Codex);
    s.end_flight(Provider::Copilot);
    let second = s.manual(&wanted, &all, T0 + 10 * S);
    assert!(second.fetch.is_empty());
    assert_eq!(
        second.throttled,
        [Provider::Codex, Provider::Copilot].map(|provider| Throttled {
            provider,
            until_ms: T0 + 30 * S,
            reason: ThrottleReason::MinInterval
        })
    );
    assert_eq!(s.manual(&wanted, &all, T0 + 30 * S - 1).throttled.len(), 2);
    assert_eq!(s.manual(&wanted, &all, T0 + 30 * S).fetch, wanted);
}

#[test]
fn a_throttled_manual_reload_does_not_restart_the_gap() {
    let all = UsageSwitches::default();
    let mut s = Scheduler::new(&Provider::ALL, all);
    s.manual(&[Provider::Codex], &all, T0);
    s.end_flight(Provider::Codex);
    assert!(s.manual(&[Provider::Codex], &all, T0 + 20 * S).fetch.is_empty());
    assert_eq!(s.manual(&[Provider::Codex], &all, T0 + 30 * S).fetch, [Provider::Codex]);
}

#[test]
fn manual_reload_respects_the_provider_switches() {
    let mut off = UsageSwitches::default();
    off.codex.enabled = false;
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    let plan = s.manual(&[Provider::Codex, Provider::Claude], &off, T0);
    assert_eq!(
        (plan.disabled, plan.fetch),
        (vec![Provider::Codex], vec![Provider::Claude])
    );
    assert!(!s.in_flight(Provider::Codex));
}

#[test]
fn manual_joins_in_flight() {
    let all = UsageSwitches::default();
    let mut s = Scheduler::new(&Provider::ALL, all);
    let first = s.manual(&[Provider::Codex], &all, T0);
    assert_eq!(first.fetch, [Provider::Codex]);
    let second = s.manual(&[Provider::Codex], &all, T0 + 100);
    assert_eq!((second.fetch, second.join), (vec![], vec![Provider::Codex]));
    assert!(s.in_flight(Provider::Codex));
    // An automatic fetch in flight is joined by a manual reload as well, and the other way round.
    let mut s = watched();
    assert_eq!(s.due(T0 + S, &NONE).len(), 3);
    let plan = s.manual(&[Provider::Claude], &all, T0 + S + 1);
    assert_eq!((plan.fetch, plan.join), (vec![], vec![Provider::Claude]));
    s.end_flight(Provider::Claude);
    let mut s = watched();
    s.manual(&[Provider::Claude], &all, T0 + S);
    assert_eq!(s.due(T0 + S, &NONE), [Provider::Codex, Provider::Copilot]);
}

/// Copilot's refused sign-in: nothing here shows that the same account signed in again, so asking never ends.
#[test]
fn a_sign_in_that_cannot_be_seen_to_return_is_asked_for_ever() {
    let mut sim = codex_only();
    sim.script[ix(Provider::Codex)] = Err(fail(Failure::MissingCredentials, false, None));
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + 10 * 60 * MIN);
    let next = sim.s.next_deadline(&sim.seen).expect("asked again");
    assert!(next <= sim.now + 16 * MIN);
}

#[test]
fn auth_hold_strikes_and_manual_retry() {
    let all = UsageSwitches::default();
    let mut sim = codex_only();
    sim.script[ix(Provider::Codex)] = Err(unauthorized());
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + S + 30 * S);
    assert!(sim.s.next_deadline(&sim.seen).is_some(), "two strikes are not a hold");
    sim.run_until(T0 + 120 * MIN);
    assert_eq!(sim.calls(Provider::Codex).len(), 3, "the third strike holds the token");
    assert_eq!(sim.s.next_deadline(&sim.seen), None);

    // One manual reload may send; the next is refused.
    let at = sim.now;
    let manual = sim.s.manual(&[Provider::Codex], &all, at);
    assert_eq!(manual.fetch, [Provider::Codex]);
    sim.s.finish(Provider::Codex, Err(&unauthorized()), at);
    sim.s.end_flight(Provider::Codex);
    let again = sim.s.manual(&[Provider::Codex], &all, at + 31 * S);
    assert!(again.fetch.is_empty());
    assert_eq!(again.throttled.len(), 1);
    assert_eq!(again.throttled[0].reason, ThrottleReason::AuthHold);
    assert_eq!(sim.s.next_deadline(&sim.seen), None, "still held for automatic fetches");

    // A credential change releases it.
    sim.s
        .observe(Provider::Codex, &[Some(Signature { len: 1, mtime_ms: 1 })]);
    assert!(
        sim.s
            .observe(Provider::Codex, &[Some(Signature { len: 2, mtime_ms: 2 })])
    );
    assert_eq!(
        sim.s.manual(&[Provider::Codex], &all, at + 62 * S).fetch,
        [Provider::Codex]
    );
    sim.s.end_flight(Provider::Codex);
    sim.seen = NONE;
    assert!(sim.s.next_deadline(&sim.seen).is_some());
}

#[test]
fn the_manual_retry_waits_for_the_gap_and_for_retry_after_before_it_is_spent() {
    let all = UsageSwitches::default();
    let mut s = Scheduler::new(&Provider::ALL, all);
    for k in 0..3 {
        s.finish(Provider::Codex, Err(&unauthorized()), T0 + k);
    }
    // Inside a `Retry-After`: refused for that reason, and the retry is not used up.
    s.finish(
        Provider::Codex,
        Err(&fail(Failure::StaleToken, true, Some(100 * S))),
        T0 + 10,
    );
    let plan = s.manual(&[Provider::Codex], &all, T0 + 20 * S);
    assert_eq!(plan.throttled[0].reason, ThrottleReason::RetryAfter);
    assert_eq!(
        s.manual(&[Provider::Codex], &all, T0 + 100 * S + 10).fetch,
        [Provider::Codex]
    );
}

#[test]
fn transient_failures_never_strike() {
    let all = UsageSwitches::default();
    let mut sim = codex_only();
    sim.script[ix(Provider::Codex)] = Err(network());
    sim.s.set_watched(true, T0);
    sim.run_until(T0 + 10 * 60 * MIN);
    assert!(sim.calls(Provider::Codex).len() > 10, "every backoff step went out");
    assert!(sim.s.next_deadline(&sim.seen).is_some(), "never held");
    let plan = sim.s.manual(&[Provider::Codex], &all, sim.now);
    assert_eq!(plan.fetch, [Provider::Codex]);
    sim.s.end_flight(Provider::Codex);
    // Mixed with two strikes, a transient failure neither adds one nor clears them.
    let mut sim = Sim::new(Scheduler::new(&[Provider::Codex], all));
    sim.s.set_watched(true, T0);
    for result in [unauthorized(), network(), unauthorized()] {
        sim.script[ix(Provider::Codex)] = Err(result);
        let at = sim.s.next_deadline(&sim.seen).unwrap();
        sim.run_until(at);
    }
    assert!(
        sim.s.next_deadline(&sim.seen).is_some(),
        "two strikes and a network failure: not held"
    );
    sim.script[ix(Provider::Codex)] = Err(unauthorized());
    let at = sim.s.next_deadline(&sim.seen).unwrap();
    sim.run_until(at);
    assert_eq!(sim.s.next_deadline(&sim.seen), None, "the third strike holds");
}

#[test]
fn oauth_skipped_while_statusline_fresh() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.set_watched(true, T0);
    let mut seen = NONE;
    seen[ix(Provider::Claude)] = Some(Seen {
        checked_at_ms: T0 - 60 * S,
        statusline: true,
    });
    seen[ix(Provider::Codex)] = Some(Seen {
        checked_at_ms: T0 - 60 * S,
        statusline: false,
    });
    // Claude's statusline is 1 min old when the watch begins: not polled until it is 5 min old.
    seen[ix(Provider::Copilot)] = seen[ix(Provider::Codex)];
    assert!(s.due(T0 + S, &seen).is_empty(), "every reading is fresh enough");
    assert_eq!(
        s.auto_at(Provider::Claude, seen[0]),
        Some(T0 + 4 * MIN),
        "age 5 min at T0 + 4 min"
    );
    assert!(s.due(T0 + 4 * MIN - 1, &seen).is_empty());
    assert_eq!(s.due(T0 + 4 * MIN, &seen), [Provider::Claude]);
    s.end_flight(Provider::Claude);
    // The same age from the OAuth poll itself waits for the regular cadence.
    seen[0] = Some(Seen {
        checked_at_ms: T0 - 60 * S,
        statusline: false,
    });
    assert_eq!(s.auto_at(Provider::Claude, seen[0]), Some(T0 - 60 * S + 15 * MIN));
    // A manual reload does not look at the statusline.
    let all = UsageSwitches::default();
    assert_eq!(
        s.manual(&[Provider::Claude], &all, T0 + 2 * MIN).fetch,
        [Provider::Claude]
    );
}

#[test]
fn a_statusline_reading_older_than_five_minutes_is_polled_when_watching_begins() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.set_watched(true, T0);
    let mut seen = NONE;
    seen[0] = Some(Seen {
        checked_at_ms: T0 - 5 * MIN,
        statusline: true,
    });
    assert_eq!(s.auto_at(Provider::Claude, seen[0]), Some(T0 + S));
}

#[test]
fn settings_push_rearms_or_cancels() {
    let mut s = watched();
    let deadline = |s: &Scheduler, p| s.auto_at(p, None);
    assert!(Provider::ALL.iter().all(|&p| deadline(&s, p) == Some(T0 + S)));
    let mut off = UsageSwitches::default();
    off.claude.enabled = false;
    s.set_switches(off);
    assert_eq!(deadline(&s, Provider::Claude), None, "Claude's deadline is cancelled");
    assert_eq!(deadline(&s, Provider::Codex), Some(T0 + S), "the others keep theirs");
    assert_eq!(deadline(&s, Provider::Copilot), Some(T0 + S));
    assert_eq!(s.due(T0 + S, &NONE), [Provider::Codex, Provider::Copilot]);
    s.end_flight(Provider::Codex);
    s.end_flight(Provider::Copilot);
    s.set_switches(UsageSwitches::default());
    assert_eq!(
        deadline(&s, Provider::Claude),
        Some(T0 + S),
        "on again while watched: the first-fetch rule"
    );
    assert_eq!(s.switches(), UsageSwitches::default());
    s.set_switches(off);
    assert_eq!(s.switches(), off);
}

#[test]
fn claude_poll_off_stops_only_the_oauth_schedule() {
    let mut s = watched();
    let mut no_poll = UsageSwitches::default();
    no_poll.claude.poll = false;
    s.set_switches(no_poll);
    assert_eq!(s.auto_at(Provider::Claude, None), None);
    assert_eq!(s.auto_at(Provider::Codex, None), Some(T0 + S));
}

#[test]
fn restored_backoff_binds_the_first_automatic_fetch() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.restore(
        Provider::Codex,
        Backoff {
            fail_streak: 3,
            retry_at_ms: Some(T0 + 300 * S),
        },
    );
    s.set_watched(true, T0);
    assert_eq!(s.auto_at(Provider::Codex, None), Some(T0 + 300 * S));
    assert_eq!(s.auto_at(Provider::Claude, None), Some(T0 + S));
    // The streak goes on from where it was: 30 s × 2^3 = 240 s.
    let saved = s.finish(Provider::Codex, Err(&network()), T0 + 300 * S);
    assert_eq!(saved.fail_streak, 4);
    assert_eq!(
        s.auto_at(
            Provider::Codex,
            Some(Seen {
                checked_at_ms: T0 + 300 * S,
                statusline: false
            })
        ),
        Some(T0 + 540 * S)
    );
}

#[test]
fn a_restored_streak_means_the_provider_was_failing_and_none_means_it_was_not() {
    let seen = Some(Seen {
        checked_at_ms: T0 - MIN,
        statusline: false,
    });
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.set_watched(true, T0);
    s.restore(
        Provider::Codex,
        Backoff {
            fail_streak: 2,
            retry_at_ms: None,
        },
    );
    assert_eq!(
        s.auto_at(Provider::Codex, seen),
        Some(T0 + S),
        "retried soon, not on the 15 min cadence"
    );
    s.restore(
        Provider::Codex,
        Backoff {
            fail_streak: 0,
            retry_at_ms: Some(T0 + 100 * S),
        },
    );
    assert_eq!(
        s.auto_at(Provider::Codex, seen),
        Some(T0 - MIN + 15 * MIN).map(|at| at.max(T0 + 100 * S))
    );
}

#[test]
fn a_retry_after_that_ends_exactly_now_is_not_saved() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    s.finish(
        Provider::Codex,
        Err(&fail(Failure::RateLimited, false, Some(100 * S))),
        T0,
    );
    let saved = s.finish(Provider::Codex, Err(&network()), T0 + 100 * S);
    assert_eq!(
        saved,
        Backoff {
            fail_streak: 2,
            retry_at_ms: None
        }
    );
    let saved = s.finish(Provider::Codex, Err(&network()), T0 + 100 * S - 1);
    assert_eq!(
        saved.retry_at_ms,
        Some(T0 + 100 * S),
        "still binding one millisecond before"
    );
}

#[test]
fn finish_reports_the_backoff_to_save() {
    let mut s = Scheduler::new(&Provider::ALL, UsageSwitches::default());
    let saved = s.finish(Provider::Codex, Err(&network()), T0);
    assert_eq!(
        saved,
        Backoff {
            fail_streak: 1,
            retry_at_ms: None
        }
    );
    let saved = s.finish(
        Provider::Codex,
        Err(&fail(Failure::RateLimited, false, Some(90 * S))),
        T0 + 40 * S,
    );
    assert_eq!(
        saved,
        Backoff {
            fail_streak: 2,
            retry_at_ms: Some(T0 + 130 * S)
        }
    );
    assert_eq!(
        s.finish(Provider::Codex, Ok(()), T0 + 200 * S),
        Backoff::default(),
        "a success clears the streak"
    );
}

#[test]
fn a_fetch_in_flight_has_no_deadline() {
    let mut s = watched();
    s.due(T0 + S, &NONE);
    assert!(s.in_flight(Provider::Claude));
    assert_eq!(s.next_deadline(&NONE), None);
    s.end_flight(Provider::Claude);
    assert_eq!(s.next_deadline(&NONE), Some(T0 + S));
    assert!(s.in_flight(Provider::Codex));
}

#[test]
fn a_reading_that_never_updates_is_not_refetched_in_a_loop() {
    // The merge may keep an older reading: the fetch still counts as the last check.
    let mut s = Scheduler::new(&[Provider::Codex], UsageSwitches::default());
    s.set_watched(true, T0);
    let stale = Some(Seen {
        checked_at_ms: T0 - 20 * MIN,
        statusline: false,
    });
    let at = s.auto_at(Provider::Codex, stale).unwrap();
    assert_eq!(at, T0 + S);
    s.due(at, &[None, stale, None]);
    s.finish(Provider::Codex, Ok(()), at);
    s.end_flight(Provider::Codex);
    assert_eq!(s.auto_at(Provider::Codex, stale), Some(at + 15 * MIN));
}

#[test]
fn classification_of_outcomes() {
    use std::time::Duration;
    assert_eq!(classify(Ok(())), Outcome::Success);
    for failure in [Failure::MissingScope, Failure::NoSubscription, Failure::Unavailable] {
        assert_eq!(
            classify(Err(&fail(failure, true, Some(5 * S)))),
            Outcome::NoRetry,
            "{failure:?}"
        );
    }
    assert_eq!(classify(Err(&unauthorized())), Outcome::Auth { retry_after: None });
    for failure in [
        Failure::Network,
        Failure::Server,
        Failure::Parse,
        Failure::RateLimited,
        Failure::MissingCredentials,
        Failure::CliUnavailable,
    ] {
        assert_eq!(
            classify(Err(&fail(failure, false, None))),
            Outcome::Transient { retry_after: None },
            "{failure:?}"
        );
    }
    assert_eq!(
        classify(Err(&fail(Failure::RateLimited, false, Some(120 * S)))),
        Outcome::Transient {
            retry_after: Some(Duration::from_secs(120))
        }
    );
    assert_eq!(
        classify(Err(&fail(Failure::RateLimited, false, Some(0)))),
        Outcome::Transient { retry_after: None }
    );
    assert_eq!(
        classify(Err(&fail(Failure::RateLimited, false, Some(-5)))),
        Outcome::Transient { retry_after: None }
    );
    assert_eq!(
        classify(Err(&fail(Failure::Network, true, Some(3 * 24 * 60 * MIN)))),
        Outcome::Auth {
            retry_after: Some(RETRY_AFTER_CAP)
        }
    );
}

#[test]
fn the_wait_is_the_distance_to_the_deadline() {
    use std::time::Duration;
    assert_eq!(wait_for(None, T0), None);
    assert_eq!(wait_for(Some(T0 + 1_500), T0), Some(Duration::from_millis(1_500)));
    assert_eq!(
        wait_for(Some(T0), T0 + 5),
        Some(Duration::ZERO),
        "overdue: do not block"
    );
    assert_eq!(wait_for(Some(T0), T0), Some(Duration::ZERO));
}

#[test]
fn seen_reads_the_check_time_and_the_statusline_source() {
    let reading = |source| Reading {
        provider: Provider::Claude,
        env: zookeepr_proto::model::EnvId::Native,
        account: None,
        account_label: None,
        plan: None,
        windows: Vec::new(),
        status: zookeepr_proto::usage::Status::Ok,
        failure: None,
        message: None,
        source,
        observed_at_ms: T0 - 1,
        checked_at_ms: T0,
        retry_at_ms: None,
        others: Vec::new(),
    };
    assert_eq!(
        Seen::of(&reading(Source::ClaudeStatusline)),
        Seen {
            checked_at_ms: T0,
            statusline: true
        }
    );
    assert_eq!(
        Seen::of(&reading(Source::ClaudeOauth)),
        Seen {
            checked_at_ms: T0,
            statusline: false
        }
    );
}
