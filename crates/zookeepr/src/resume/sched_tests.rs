use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::model::TermState;

use super::*;
use crate::core::boot::BootFacts;
use crate::core::startup::{CoreRecord, RESUME_FAILED, classify};
use crate::resume::retry::{DELAYS_MS, EARLY_MS, MAX_FAILURES, delay_ms, early_failure, failed, state};

fn id(n: u32) -> TerminalId {
    TerminalId::from_u32(n)
}

fn ids(ns: &[u32]) -> Vec<TerminalId> {
    ns.iter().map(|n| id(*n)).collect()
}

/// Runs the schedule with every launch's start recorded, releasing agents in `outputs` when they print at the
/// given time, until nothing is left; returns (time, id) per launch.
fn drive(sched: &mut Sched, outputs: &[(u32, u64)]) -> Vec<(u64, u32)> {
    let mut launches = Vec::new();
    let mut now = 0;
    loop {
        for started in sched.due(now) {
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
            (0, 11),
            (1_000, 12),
            (1_500, 13),
            (3_000, 14)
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
    assert!(!sched.ready());
    assert_eq!(sched.wake(), Some(100 + RELEASE_MS));
    assert!(sched.due(100 + RELEASE_MS - 1).is_empty());
    assert_eq!(sched.due(100 + RELEASE_MS), ids(&[2]));
    // Nothing waits: no wake for the last slot.
    assert_eq!(sched.wake(), None);
}

#[test]
fn ready_says_whether_a_launch_waits() {
    let mut sched = Sched::new(1);
    assert!(!sched.ready());
    sched.queue(ids(&[1]), []);
    assert!(sched.ready());
    sched.due(0);
    sched.queue([], ids(&[2, 3]));
    assert!(sched.ready());
    sched.due(0);
    assert!(!sched.ready());
    sched.output(&id(2));
    assert!(sched.ready());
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
    let fourth = failed(
        Some(&Retry {
            failures: 3,
            next_at_ms: 0,
            eligible: true,
        }),
        0,
    );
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
fn spawn_failure_backoff_then_resume_failed() {
    // AC-RESUME-15
    let t = id(7);
    let mut sched = Sched::new(2);
    sched.queue([], [t.clone()]);
    let mut now = 0;
    let mut retry: Option<Retry> = None;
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
        retry = Some(sched.spawn_failed(&t, retry.as_ref(), now));
    }
    let delays: Vec<u64> = attempts.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(delays, DELAYS_MS[..4]);
    let last = retry.unwrap();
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
    sched.launched(&t, 1_000);
    let retry = sched.exited(&t, (Some(2), None), None, 9_999).unwrap();
    assert_eq!((retry.failures, retry.next_at_ms), (1, 9_999 + 1_500));
    assert_eq!(sched.resuming(), std::slice::from_ref(&t));
    assert_eq!(sched.wake(), Some(11_499));

    let mut late = Sched::new(2);
    late.launched(&t, 1_000);
    assert_eq!(late.exited(&t, (Some(2), None), None, 11_000), None);
    assert_eq!(late.wake(), None);
    // Only a resume launch is classified; a second exit report is no failure either.
    assert_eq!(late.exited(&t, (Some(2), None), None, 11_001), None);
    // A relaunch restarts the window.
    late.launched(&t, 5_000);
    late.launched(&t, 20_000);
    assert!(late.exited(&t, (None, Some(9)), None, 29_000).is_some());
}

#[test]
fn clean_early_exit_not_retried() {
    // AC-RESUME-17
    let t = id(1);
    let mut sched = Sched::new(2);
    sched.launched(&t, 0);
    assert_eq!(sched.exited(&t, (Some(0), None), None, 1_000), None);
    assert_eq!(sched.wake(), None);
    assert!(sched.resuming().is_empty());
    assert!(sched.due(u64::MAX / 2).is_empty());
}

#[test]
fn close_stop_remove_cancel_backoff() {
    // AC-RESUME-18: each of close, user stop and worktree removal ends in `cancel`.
    for n in 1..=3 {
        let t = id(n);
        let mut sched = Sched::new(2);
        sched.queue([], [t.clone(), id(50)]);
        sched.due(0);
        sched.spawn_failed(&t, None, 0);
        assert_eq!(sched.wake(), Some(1_500));
        sched.cancel(&t);
        sched.cancel(&id(50));
        assert_eq!(sched.wake(), None);
        assert!(sched.due(3_600_000).is_empty());
        assert!(sched.resuming().is_empty());
    }
    // Cancelling a queued terminal (closed before its turn) drops it from both queues.
    let mut sched = Sched::new(1);
    sched.queue(ids(&[1, 4]), ids(&[2, 3]));
    sched.cancel(&id(1));
    sched.cancel(&id(2));
    assert_eq!(sched.due(0), ids(&[4, 3]));
    // Its early-exit window is gone too.
    sched.launched(&id(3), 0);
    sched.cancel(&id(3));
    assert_eq!(sched.exited(&id(3), (Some(1), None), None, 1), None);
}

#[test]
fn spawn_failure_frees_the_slot_and_retry_replaces_the_old_timer() {
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    assert_eq!(sched.due(0), ids(&[1]));
    let retry = sched.spawn_failed(&id(1), None, 0);
    assert_eq!(sched.due(0), ids(&[2]));
    // A second failure before the first timer fired keeps a single timer.
    let again = sched.spawn_failed(&id(1), Some(&retry), 100);
    assert_eq!(again.failures, 2);
    assert_eq!(sched.resuming(), ids(&[1]));
    assert_eq!(sched.wake(), Some(100 + 3_000));
    assert!(sched.due(100 + 2_999).is_empty());
    assert_eq!(sched.due(100 + 3_000), ids(&[1]));
}

#[test]
fn wake_takes_the_earlier_of_release_and_retry() {
    let mut sched = Sched::new(1);
    sched.queue([], ids(&[1, 2]));
    sched.due(0);
    sched.launched(&id(1), 0);
    sched.exited(&id(1), (Some(1), None), None, 100);
    // id 1 exited: its slot is free, so 2 starts now and 1 retries at 1.6 s.
    assert_eq!(sched.due(100), ids(&[2]));
    assert_eq!(sched.wake(), Some(1_600));
    sched.queue([], ids(&[3]));
    assert_eq!(sched.wake(), Some(1_600));
    let mut late = Sched::new(1);
    late.queue([], ids(&[1, 2]));
    late.due(0);
    late.spawn_failed(
        &id(5),
        Some(&Retry {
            failures: 4,
            next_at_ms: 0,
            eligible: true,
        }),
        0,
    );
    late.spawn_failed(
        &id(6),
        Some(&Retry {
            failures: 3,
            next_at_ms: 0,
            eligible: true,
        }),
        0,
    );
    // Release at 3 s, retry of 6 at 12 s, 5 failed for good.
    assert_eq!(late.wake(), Some(3_000));
    late.output(&id(1));
    assert_eq!(late.due(1), ids(&[2]));
    assert_eq!(late.wake(), Some(12_000));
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
