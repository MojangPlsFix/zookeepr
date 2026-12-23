use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::model::TermState;

use super::*;
use crate::core::boot::BootFacts;
use crate::core::startup::{CoreRecord, RESUME_FAILED, classify};
use crate::resume::retry::{DELAYS_MS, EARLY_MS, MAX_FAILURES, delay_ms, early_failure, failed, remaining_ms, state};

/// Wall-clock ms at monotonic 0 in these tests: the schedule's windows never read the wall clock.
const WALL: u64 = 1_765_612_300_000;

fn id(n: u32) -> TerminalId {
    TerminalId::from_u32(n)
}

fn ids(ns: &[u32]) -> Vec<TerminalId> {
    ns.iter().map(|n| id(*n)).collect()
}

fn retry(failures: u32) -> Retry {
    Retry {
        failures,
        next_at_ms: 0,
        eligible: true,
    }
}

/// Runs the schedule with every launch started at once, releasing agents in `outputs` when they print at the given
/// time, until nothing is left; returns (time, id) per launch.
fn drive(sched: &mut Sched, outputs: &[(u32, u64)]) -> Vec<(u64, u32)> {
    let mut launches = Vec::new();
    let mut now = 0;
    loop {
        for started in sched.due(now) {
            sched.started(&started);
            launches.push((now, ids_of(&started)));
        }
        let next_output = outputs
            .iter()
            .filter(|&&(n, at)| at > now && launches.iter().any(|&(_, l)| l == n))
            .map(|(_, at)| *at)
            .min();
        let next = match (sched.wake(), next_output) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => match a.or(b) {
                Some(t) => t,
                None => return launches,
            },
        };
        now = next;
        for (n, at) in outputs {
            if *at == now {
                sched.output(&id(*n));
            }
        }
    }
}

fn ids_of(id: &TerminalId) -> u32 {
    (1..=100).find(|n| TerminalId::from_u32(*n) == *id).unwrap()
}

/// Agent `id`'s program starts at `now` and runs.
fn launch(sched: &mut Sched, id: &TerminalId, now: u64) {
    sched.start(id, Lane::Agent, now);
    sched.started(id);
}

#[test]
fn shells_first_then_two_agents_gated() {
    // AC-RESUME-11
    let mut sched = Sched::new(2);
    sched.queue(ids(&[1, 2, 3]), ids(&[10, 11, 12, 13, 14]));
    assert_eq!(sched.resuming(), ids(&[1, 2, 3, 10, 11, 12, 13, 14]));
    // 10 prints at 1 s, 12 at 1.5 s; 11 never prints (released at 3 s).
    let launches = drive(&mut sched, &[(10, 1_000), (12, 1_500)]);
    assert_eq!(
        launches,
        [
            (0, 1),
            (0, 2),
            (0, 3),
            (0, 10),
            // Agents are spaced, so 11 holds its slot until 3.25 s.
            (SPACING_MS, 11),
            (1_000, 12),
            (1_500, 13),
            (SPACING_MS + 3_000, 14)
        ]
    );
    assert!(sched.resuming().is_empty() && sched.wake().is_none());

    let mut serial = Sched::new(1);
    serial.queue([], ids(&[10, 11, 12]));
    assert_eq!(drive(&mut serial, &[(10, 500)]), [(0, 10), (500, 11), (3_500, 12)]);
    // 0 behaves as 1.
    let mut zero = Sched::new(0);
    zero.queue([], ids(&[10, 11]));
    assert_eq!(drive(&mut zero, &[]), [(0, 10), (3_000, 11)]);
}

#[test]
fn slot_release_is_at_exactly_three_seconds() {
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(100), ids(&[1]));
    assert!(!sched.ready(100));
    assert_eq!(sched.wake(), Some(100 + RELEASE_MS));
    assert!(sched.due(100 + RELEASE_MS - 1).is_empty());
    assert_eq!(sched.due(100 + RELEASE_MS), ids(&[2]));
    // Nothing waits: no wake for the last slot.
    assert_eq!(sched.wake(), None);
}

#[test]
fn a_slot_and_the_early_window_count_from_the_actual_start() {
    // The round began at 0, but agent 1's plan took 2 s: its slot is held until 5 s, not 3 s.
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(0), ids(&[1]));
    launch(&mut sched, &id(1), 2_000);
    assert!(sched.due(RELEASE_MS).is_empty());
    assert_eq!(sched.wake(), Some(2_000 + RELEASE_MS));
    assert_eq!(sched.due(2_000 + RELEASE_MS), ids(&[2]));
    // An unsuccessful exit 10 s after the round began is still within 10 s of the start.
    assert_eq!(sched.exited(&id(1), (Some(1), None), EARLY_MS + 1_999), Some(1));
    let mut late = Sched::new(1);
    launch(&mut late, &id(1), 2_000);
    assert_eq!(late.exited(&id(1), (Some(1), None), EARLY_MS + 2_000), None);
}

#[test]
fn ready_says_whether_a_launch_waits() {
    let mut sched = Sched::new(1);
    assert!(!sched.ready(0));
    sched.queue(ids(&[1]), []);
    assert!(sched.ready(0));
    sched.due(0);
    sched.queue([], ids(&[2, 3]));
    assert!(sched.ready(0));
    sched.due(0);
    assert!(!sched.ready(0));
    assert!(sched.output(&id(2)));
    assert!(!sched.output(&id(2)), "it holds no slot any more");
    // The slot is free; the next agent waits out the spacing.
    assert!(!sched.ready(SPACING_MS - 1));
    assert!(sched.ready(SPACING_MS));
}

#[test]
fn retry_delays_and_states() {
    assert_eq!(
        (1..=8).map(delay_ms).collect::<Vec<_>>(),
        [1_500, 3_000, 6_000, 12_000, 30_000, 60_000, 60_000, 60_000]
    );
    assert_eq!(delay_ms(0), 1_500);
    let first = failed(None, 1_000);
    assert_eq!((first.failures, first.next_at_ms, first.eligible), (1, 2_500, true));
    assert_eq!(state(&first), TermState::Backoff);
    let fourth = failed(Some(&retry(3)), 0);
    assert_eq!((fourth.failures, fourth.next_at_ms, fourth.eligible), (4, 12_000, true));
    let fifth = failed(Some(&fourth), 50);
    assert_eq!((fifth.failures, fifth.eligible), (MAX_FAILURES, false));
    assert_eq!(
        state(&fifth),
        TermState::Stopped {
            reason: RESUME_FAILED.into()
        }
    );
}

#[test]
fn a_recorded_retry_keeps_its_remaining_delay() {
    let due = Retry {
        failures: 2,
        next_at_ms: WALL + 3_000,
        eligible: true,
    };
    assert_eq!(remaining_ms(Some(&due), WALL), Some(3_000));
    assert_eq!(remaining_ms(Some(&due), WALL + 2_999), Some(1));
    assert_eq!(remaining_ms(Some(&due), WALL + 3_000), None);
    assert_eq!(remaining_ms(Some(&due), WALL + 9_000), None);
    let exhausted = Retry { eligible: false, ..due };
    assert_eq!(remaining_ms(Some(&exhausted), WALL), None);
    assert_eq!(remaining_ms(None, WALL), None);
}

#[test]
fn spawn_failure_backoff_then_resume_failed() {
    // AC-RESUME-15
    let t = id(7);
    let mut sched = Sched::new(2);
    sched.queue([], [t.clone()]);
    let mut now = 0;
    let mut last: Option<Retry> = None;
    let mut attempts = vec![];
    loop {
        let due = sched.due(now);
        if due.is_empty() {
            match sched.wake() {
                Some(at) => {
                    now = at;
                    continue;
                }
                None => break,
            }
        }
        assert_eq!(due, std::slice::from_ref(&t));
        attempts.push(now);
        sched.spawn_failed(&t);
        let next = failed(last.as_ref(), WALL + now);
        sched.retry(&t, &next, Lane::Agent, now, WALL + now);
        last = Some(next);
    }
    let delays: Vec<u64> = attempts.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(delays, DELAYS_MS[..4]);
    let last = last.unwrap();
    assert_eq!((last.failures, last.eligible), (5, false));
    // An hour later nothing is due.
    assert!(sched.due(now + 3_600_000).is_empty());
    assert!(sched.resuming().is_empty());
}

#[test]
fn early_failure_window_10s() {
    // AC-RESUME-16
    assert!(early_failure(Some(1), None, 1_000, 1_000 + EARLY_MS - 1));
    assert!(early_failure(None, Some(9), 1_000, 1_000 + EARLY_MS - 1));
    assert!(early_failure(Some(0), Some(9), 1_000, 1_000));
    assert!(!early_failure(Some(1), None, 1_000, 1_000 + EARLY_MS));
    assert!(!early_failure(None, Some(9), 1_000, 1_000 + EARLY_MS));

    let t = id(1);
    let mut sched = Sched::new(2);
    launch(&mut sched, &t, 1_000);
    let failure = sched.exited(&t, (Some(2), None), 9_999).expect("an early failure");
    // It is resuming again at once, but nothing is scheduled until the record took the retry.
    assert_eq!(sched.resuming(), std::slice::from_ref(&t));
    assert_eq!(sched.wake(), None);
    let next = failed(None, WALL + 9_999);
    assert_eq!((next.failures, next.next_at_ms), (1, WALL + 9_999 + 1_500));
    sched.settle(&t, failure, Some(&next), Lane::Agent, 9_999, WALL + 9_999);
    assert_eq!(sched.resuming(), std::slice::from_ref(&t));
    assert_eq!(sched.wake(), Some(11_499));

    let mut late = Sched::new(2);
    launch(&mut late, &t, 1_000);
    assert_eq!(late.exited(&t, (Some(2), None), 11_000), None);
    assert_eq!(late.wake(), None);
    // Only a resume launch is classified; a second exit report is no failure either.
    assert_eq!(late.exited(&t, (Some(2), None), 11_001), None);
    // A relaunch restarts the window.
    launch(&mut late, &t, 5_000);
    launch(&mut late, &t, 20_000);
    assert!(late.exited(&t, (None, Some(9)), 29_000).is_some());
}

#[test]
fn clean_early_exit_not_retried() {
    // AC-RESUME-17
    let t = id(1);
    let mut sched = Sched::new(2);
    launch(&mut sched, &t, 0);
    assert_eq!(sched.exited(&t, (Some(0), None), 1_000), None);
    assert_eq!(sched.wake(), None);
    assert!(sched.resuming().is_empty());
    assert!(sched.due(u64::MAX / 2).is_empty());
}

#[test]
fn a_launch_outliving_its_early_window_recovered() {
    let mut sched = Sched::new(2);
    launch(&mut sched, &id(1), 100);
    launch(&mut sched, &id(2), 5_000);
    assert_eq!(sched.wake(), Some(100 + EARLY_MS));
    assert!(sched.settled(100 + EARLY_MS - 1).is_empty());
    assert_eq!(sched.settled(100 + EARLY_MS), ids(&[1]));
    assert_eq!(sched.wake(), Some(5_000 + EARLY_MS));
    // A recovered launch's exit is an ordinary one.
    assert_eq!(sched.exited(&id(1), (Some(1), None), 100 + EARLY_MS), None);
    assert_eq!(sched.settled(u64::MAX), ids(&[2]));
    assert_eq!(sched.wake(), None);
}

#[test]
fn close_stop_remove_cancel_backoff() {
    // AC-RESUME-18: each of close, user stop and worktree removal ends in `cancel`.
    for n in 1..=3 {
        let t = id(n);
        let mut sched = Sched::new(2);
        sched.queue([], [t.clone(), id(50)]);
        sched.due(0);
        sched.spawn_failed(&t);
        sched.retry(&t, &failed(None, WALL), Lane::Agent, 0, WALL);
        assert_eq!(sched.wake(), Some(SPACING_MS), "50's turn");
        sched.cancel(&id(50));
        assert_eq!(sched.wake(), Some(1_500));
        sched.cancel(&t);
        assert_eq!(sched.wake(), None);
        assert!(sched.due(3_600_000).is_empty());
        assert!(sched.resuming().is_empty());
    }
    // Cancelling one retry leaves the others.
    let mut sched = Sched::new(1);
    sched.retry(&id(1), &failed(None, WALL), Lane::Agent, 0, WALL);
    sched.retry(&id(2), &failed(Some(&retry(1)), WALL), Lane::Agent, 0, WALL);
    sched.cancel(&id(1));
    assert_eq!((sched.resuming(), sched.wake()), (ids(&[2]), Some(3_000)));
    // Cancelling a queued terminal (closed before its turn) drops it from both queues.
    let mut sched = Sched::new(1);
    sched.queue(ids(&[1, 4]), ids(&[2, 3]));
    sched.cancel(&id(1));
    sched.cancel(&id(2));
    assert_eq!(sched.due(0), ids(&[4, 3]));
    // Cancelling one being launched frees its slot and its place in `resuming`.
    sched.queue([], ids(&[5]));
    sched.cancel(&id(3));
    assert_eq!(sched.resuming(), ids(&[5, 4]));
    assert_eq!(sched.due(SPACING_MS), ids(&[5]));
    // Its early-exit window is gone too.
    sched.start(&id(5), Lane::Agent, 0);
    sched.cancel(&id(5));
    assert_eq!(sched.exited(&id(5), (Some(1), None), 1), None);
}

#[test]
fn terminals_being_launched_are_still_resuming() {
    let mut sched = Sched::new(2);
    sched.queue(ids(&[1]), ids(&[2, 3]));
    assert_eq!(sched.due(0), ids(&[1, 2]));
    assert_eq!(sched.due(SPACING_MS - 1), ids(&[]), "spaced");
    assert_eq!(sched.due(SPACING_MS), ids(&[3]));
    assert_eq!(sched.resuming(), ids(&[1, 2, 3]));
    sched.start(&id(1), Lane::Shell, 0);
    sched.start(&id(2), Lane::Agent, 0);
    // Being started is pending work until the program runs: never a moment with neither.
    assert_eq!(sched.resuming(), ids(&[3, 1, 2]));
    sched.started(&id(1));
    sched.started(&id(2));
    assert_eq!(sched.resuming(), ids(&[3]));
    // A failed start is resuming until its retry is scheduled (or dropped).
    sched.start(&id(3), Lane::Agent, 0);
    sched.spawn_failed(&id(3));
    assert_eq!(sched.resuming(), ids(&[3]));
    // A second report of the same failure changes nothing.
    sched.spawn_failed(&id(3));
    assert_eq!(sched.resuming(), ids(&[3]));
    sched.retry(&id(3), &failed(Some(&retry(4)), WALL), Lane::Agent, 0, WALL);
    assert!(sched.resuming().is_empty());
    // So is an early failed exit, listed once while its start is still being reported.
    assert!(sched.exited(&id(2), (Some(1), None), 1).is_some());
    assert_eq!(sched.resuming(), ids(&[2]));
    sched.cancel(&id(2));
    assert!(sched.resuming().is_empty());
    sched.start(&id(4), Lane::Agent, 0);
    assert!(sched.exited(&id(4), (Some(1), None), 1).is_some());
    assert_eq!(sched.resuming(), ids(&[4]));
    sched.started(&id(4));
    assert_eq!(sched.resuming(), ids(&[4]));
    // A start asked for by the user (`terminal.resume`) counts the same way; a cancel leaves it to its end.
    sched.start(&id(5), Lane::Shell, 0);
    sched.cancel(&id(5));
    assert_eq!(sched.resuming(), ids(&[5, 4]));
    sched.spawn_failed(&id(5));
    sched.cancel(&id(5));
    assert_eq!(sched.resuming(), ids(&[4]));
}

#[test]
fn a_stale_failure_never_touches_a_later_launch() {
    // An exit's failure is settled after the user resumed the terminal anew: the new launch keeps its early window
    // and no retry is armed under its id.
    let t = id(1);
    let mut sched = Sched::new(1);
    launch(&mut sched, &t, 0);
    let first = sched.exited(&t, (Some(1), None), 10).expect("an early failure");
    sched.cancel(&t);
    launch(&mut sched, &t, 20);
    sched.settle(&t, first, Some(&failed(None, WALL + 30)), Lane::Agent, 30, WALL + 30);
    assert!(sched.resuming().is_empty());
    assert_eq!(sched.wake(), Some(20 + EARLY_MS));
    sched.settle(&t, first, None, Lane::Agent, 30, WALL + 30);
    let second = sched
        .exited(&t, (Some(1), None), 40)
        .expect("the new launch failed early");
    assert_ne!(second, first);
    // The earlier failure settling now leaves the new one pending; its own settles it.
    sched.settle(&t, first, None, Lane::Agent, 50, WALL + 50);
    assert_eq!(sched.resuming(), std::slice::from_ref(&t));
    sched.settle(&t, second, None, Lane::Agent, 50, WALL + 50);
    assert!(sched.resuming().is_empty());
    assert_eq!(sched.wake(), None);
    // Each agent launch has its own number.
    let other = id(2);
    launch(&mut sched, &other, 60);
    launch(&mut sched, &t, 60);
    let a = sched.exited(&other, (Some(1), None), 70);
    let b = sched.exited(&t, (Some(1), None), 70);
    assert!(a.is_some() && b.is_some() && a != b && a != Some(second) && b != Some(second));
}

#[test]
fn a_retry_scheduled_late_keeps_its_recorded_time() {
    let mut sched = Sched::new(1);
    let next = failed(None, WALL);
    // Recorded at wall WALL (due at WALL + 1.5 s), scheduled 1 s later.
    sched.retry(&id(1), &next, Lane::Agent, 1_000, WALL + 1_000);
    assert_eq!(sched.wake(), Some(1_500));
    // Scheduled after its time: due at once.
    sched.retry(&id(1), &next, Lane::Agent, 5_000, WALL + 5_000);
    assert_eq!(sched.wake(), Some(5_000));
    assert_eq!(sched.due(5_000), ids(&[1]));
}

#[test]
fn spawn_failure_frees_the_slot_and_retry_replaces_the_old_timer() {
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(0), ids(&[1]));
    sched.start(&id(1), Lane::Agent, 0);
    sched.spawn_failed(&id(1));
    let first = failed(None, WALL);
    sched.retry(&id(1), &first, Lane::Agent, 0, WALL);
    // A failed launch is no early exit.
    assert_eq!(sched.exited(&id(1), (Some(1), None), 1), None);
    assert_eq!(sched.due(SPACING_MS), ids(&[2]));
    launch(&mut sched, &id(2), SPACING_MS);
    sched.output(&id(2));
    // A second failure before the first timer fired keeps a single timer.
    let again = failed(Some(&first), WALL + 100);
    assert_eq!(again.failures, 2);
    sched.retry(&id(1), &again, Lane::Agent, 100, WALL + 100);
    assert_eq!(sched.resuming(), ids(&[1]));
    assert_eq!(sched.wake(), Some(100 + 3_000));
    assert!(sched.due(100 + 2_999).is_empty());
    assert_eq!(sched.due(100 + 3_000), ids(&[1]));
    // The last failure ends the timer.
    sched.retry(&id(1), &failed(Some(&retry(4)), WALL), Lane::Agent, 200, WALL + 200);
    sched.started(&id(1));
    assert!(sched.resuming().is_empty());
}

#[test]
fn retried_agents_wait_for_a_slot_and_shells_do_not() {
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(0), ids(&[1]));
    launch(&mut sched, &id(1), 0);
    let failure = sched.exited(&id(1), (Some(1), None), 300).expect("an early failure");
    sched.settle(
        &id(1),
        failure,
        Some(&failed(None, WALL + 300)),
        Lane::Agent,
        300,
        WALL + 300,
    );
    // 1 exited: its slot is free, so 2 starts now (past the spacing); 2 holds it when 1's retry is due at 1.8 s.
    assert_eq!(sched.due(300), ids(&[2]));
    launch(&mut sched, &id(2), 300);
    assert_eq!(sched.wake(), Some(1_800));
    assert!(sched.due(1_800).is_empty());
    assert_eq!(sched.resuming(), ids(&[1]));
    assert_eq!(sched.wake(), Some(300 + RELEASE_MS));
    assert_eq!(sched.due(300 + RELEASE_MS), ids(&[1]));
    // A shell's retry needs no slot.
    sched.retry(&id(3), &failed(None, WALL + 4_000), Lane::Shell, 4_000, WALL + 4_000);
    assert_eq!(sched.due(5_500), ids(&[3]));
}

#[test]
fn deferred_terminals_join_their_queue_when_due() {
    let mut sched = Sched::new(1);
    sched.defer(id(1), 900, Lane::Agent);
    sched.defer(id(1), 500, Lane::Agent);
    sched.defer(id(2), 700, Lane::Shell);
    assert_eq!(sched.resuming(), ids(&[1, 2]));
    assert!(!sched.ready(0));
    assert_eq!(sched.wake(), Some(500));
    assert!(sched.due(499).is_empty());
    assert_eq!(sched.due(500), ids(&[1]));
    assert_eq!(sched.due(700), ids(&[2]));
    assert!(sched.due(900).is_empty());
}

#[test]
fn wake_takes_the_earliest_of_release_retry_and_recovery() {
    let mut late = Sched::new(1);
    late.queue([], ids(&[1, 2]));
    late.due(0);
    late.retry(&id(5), &failed(Some(&retry(4)), WALL), Lane::Agent, 0, WALL);
    late.retry(&id(6), &failed(Some(&retry(3)), WALL), Lane::Agent, 0, WALL);
    // Release at 3 s, retry of 6 at 12 s, 5 failed for good; another terminal's failures leave 6's retry alone.
    late.retry(&id(7), &failed(Some(&retry(4)), WALL), Lane::Agent, 0, WALL);
    assert_eq!(late.wake(), Some(3_000));
    late.output(&id(1));
    assert_eq!(late.due(SPACING_MS), ids(&[2]));
    assert_eq!(late.wake(), Some(12_000));
    launch(&mut late, &id(2), 1_000);
    assert_eq!(late.wake(), Some(1_000 + EARLY_MS));
}

/// A previous run's record for [`classify`].
fn prev(window: &[u64], boot: &str) -> CoreRecord {
    serde_json::from_value(serde_json::json!({
        "version": 1, "pid": 1, "build": "b", "proto": 1, "started_ms": 0, "boot_id": boot,
        "clean_exit": false, "unclean_starts_ms": window,
    }))
    .unwrap()
}

fn boot(id: &str, time_ms: u64) -> BootFacts {
    BootFacts {
        id: Some(id.into()),
        time_ms: Some(time_ms),
    }
}

#[test]
fn crash_window_boundaries() {
    // AC-RESUME-21
    const MIN5: u64 = 5 * 60 * 1000;
    let t0 = 10_000_000;
    // Two unclean starts within 5 min: resume proceeds.
    let (class, _) = classify(Some(&prev(&[t0], "a")), &boot("a", 0), t0 + 60_000);
    assert_eq!(class, StartClass::Crash);
    // Three spread over 5 min + 1 s: resume proceeds.
    let (class, _) = classify(Some(&prev(&[t0, t0 + 60_000], "a")), &boot("a", 0), t0 + MIN5 + 1_000);
    assert_eq!(class, StartClass::Crash);
    // Three within 5 min, the boot id changed before the 3rd, all after the new boot: safe mode.
    let (class, _) = classify(Some(&prev(&[t0, t0 + 1_000], "a")), &boot("b", t0 - 1), t0 + 2_000);
    assert_eq!(class, StartClass::CrashLoop);
    // The same with the first two before the new boot: a reboot, not a loop.
    let (class, _) = classify(Some(&prev(&[t0, t0 + 1_000], "a")), &boot("b", t0 + 1_500), t0 + 2_000);
    assert_eq!(class, StartClass::Reboot);
}

/// A terminal whose harness is being updated frees its slot, still counts as resuming and comes back when it is due.
#[test]
fn a_postponed_agent_frees_its_slot_and_returns() {
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(0), ids(&[1]));
    sched.postpone(&id(1), 2_000, Lane::Agent);
    assert_eq!(sched.resuming(), ids(&[2, 1]));
    assert_eq!(sched.due(SPACING_MS), ids(&[2]), "the slot is free");
    sched.cancel(&id(2));
    assert!(sched.due(1_999).is_empty());
    assert_eq!(sched.due(2_000), ids(&[1]));
    sched.start(&id(1), Lane::Agent, 2_000);
    sched.started(&id(1));
    assert!(sched.resuming().is_empty(), "it is not kept twice");
}

/// Only the postponed one leaves the hand of its launch round.
#[test]
fn postponing_one_shell_keeps_the_others_resuming() {
    let mut sched = Sched::new(1);
    sched.queue(ids(&[1, 2]), []);
    assert_eq!(sched.due(0), ids(&[1, 2]));
    sched.postpone(&id(1), 1_000, Lane::Shell);
    assert_eq!(sched.resuming(), ids(&[2, 1]));
}

/// Agents that wait for an update hold neither a slot nor a timer, still count as resuming, and come back in order, one
/// whose retry is not due yet at its time.
#[test]
fn parked_agents_wait_without_a_timer_until_their_harness_is_free() {
    use crate::agent::harness::Harness::{Claude, Omp};
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(0), ids(&[1]));
    sched.park(&id(1), Claude, 0);
    sched.park(&id(3), Omp, 0);
    sched.park(&id(4), Claude, 9_000);
    sched.park(&id(5), Claude, 0);
    assert_eq!((sched.parked(Claude), sched.parked(Omp)), (3, 1));
    assert_eq!(sched.resuming(), ids(&[2, 1, 3, 4, 5]));
    assert_eq!(sched.due(SPACING_MS), ids(&[2]), "the slot is free");
    sched.start(&id(2), Lane::Agent, SPACING_MS);
    sched.started(&id(2));
    sched.output(&id(2));
    assert_eq!(
        sched.wake(),
        Some(SPACING_MS + retry::EARLY_MS),
        "only the running one's"
    );
    sched.cancel(&id(5));
    assert_eq!(sched.resuming(), ids(&[1, 3, 4]), "closed meanwhile");

    sched.unpark(Claude, 5_000);
    assert_eq!((sched.parked(Claude), sched.parked(Omp)), (0, 1));
    assert_eq!(sched.due(5_000), ids(&[1]));
    sched.start(&id(1), Lane::Agent, 5_000);
    sched.output(&id(1));
    assert!(sched.due(8_999).is_empty());
    assert_eq!(sched.due(9_000), ids(&[4]), "its retry was not due before");
    assert_eq!(sched.parked(Omp), 1);
}
