use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Barrier};

use serde_json::json;
use zookeepr_proto::model::{AgentStatus, TermState, Word};
use zookeepr_proto::msg::RecordKind;

use super::*;

fn hub() -> (Hub, Receiver<Cmd<Deadline>>) {
    let (timer, rx) = mpsc::channel();
    let hook = IdleHook {
        clock: Arc::new(DaemonClock::virtual_at(0)),
        timer,
    };
    (Hub::with_idle(hook, 1, 0), rx)
}

/// Registers a waiter on `ids` giving up at `deadline` (as `wait_begin` does for a connected client).
fn waiting(hub: &Hub, ids: &[u32], deadline: u64) -> Arc<Waiter> {
    let ids = ids.iter().map(|&id| TerminalId::from_u32(id)).collect();
    let waiter = Arc::new(Waiter::new(1, ids, deadline));
    hub.waits().push(Arc::clone(&waiter));
    waiter
}

/// The timeout the timer holds after the commands so far: `Some(None)` once cancelled, `None` if never touched.
fn armed(rx: &Receiver<Cmd<Deadline>>) -> Option<Option<u64>> {
    rx.try_iter()
        .filter_map(|cmd| match cmd {
            Cmd::Arm(Deadline::Wait, at) => Some(Some(at)),
            Cmd::Cancel(Deadline::Wait) => Some(None),
            _ => None,
        })
        .last()
}

#[test]
fn the_timer_holds_the_earliest_timeout_of_the_waits_left() {
    let (hub, rx) = hub();
    let late = waiting(&hub, &[1], 300);
    let early = waiting(&hub, &[1], 100);
    hub.wait_end(&late);
    assert_eq!(armed(&rx), Some(Some(100)));
    // Past a due timeout the next one is armed; none left past it cancels.
    let next = waiting(&hub, &[1], 200);
    hub.wait_due(100);
    assert_eq!(armed(&rx), Some(Some(200)));
    hub.wait_due(200);
    assert_eq!(armed(&rx), Some(None));
    hub.wait_end(&early);
    hub.wait_end(&next);
    assert_eq!(armed(&rx), Some(None));
}

#[test]
fn concurrent_waits_never_leave_a_stale_timeout_armed() {
    // Two waits ending at once: whichever arms last, it arms what is left (nothing), never the other's old choice.
    let (hub, rx) = hub();
    for round in 0..2_000 {
        let a = waiting(&hub, &[1], 100 + round);
        let b = waiting(&hub, &[1], 5_000 + round);
        let gate = Barrier::new(2);
        std::thread::scope(|s| {
            for waiter in [&a, &b] {
                let (hub, gate) = (&hub, &gate);
                s.spawn(move || {
                    gate.wait();
                    hub.wait_end(waiter);
                });
            }
        });
        assert_eq!(armed(&rx), Some(None), "round {round}");
    }
}

#[test]
fn terminal_changes_reach_only_the_waiters_watching_them() {
    let (hub, _rx) = hub();
    let both = waiting(&hub, &[1, 2], 100);
    let other = waiting(&hub, &[3], 100);
    let status = AgentStatus {
        word: Some(Word::Blocked),
        seq: 4,
        ..AgentStatus::default()
    };
    let view = serde_json::to_value(crate::status::view(&status)).unwrap();
    hub.publish(&EventBody::Status {
        terminal: TerminalId::from_u32(2),
        status: view,
    });
    let record = json!({"id": TerminalId::from_u32(1).to_string(), "running": false, "state": {"type": "backoff"}});
    hub.publish(&EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: record,
    });
    hub.publish(&EventBody::Remove {
        kind: RecordKind::Terminal,
        id: TerminalId::from_u32(2).to_string(),
    });
    // Another kind's record with a terminal's id is no terminal change.
    hub.publish(&EventBody::Remove {
        kind: RecordKind::Project,
        id: TerminalId::from_u32(1).to_string(),
    });
    let (changes, cancelled) = both.take();
    assert_eq!(
        changes,
        [
            (1, Change::Status(status)),
            (
                0,
                Change::Record {
                    running: false,
                    state: Some(TermState::Backoff)
                }
            ),
            (1, Change::Removed),
        ]
    );
    assert!(!cancelled);
    assert!(both.take().0.is_empty(), "taken once");
    assert!(other.take().0.is_empty());
}

/// Two terminals' PTYs publish at once: the change sequenced first reaches the waiters first. The second
/// publication runs as soon as nothing holds it back, here right after the first took its `seq`.
#[test]
fn terminal_changes_reach_the_waiters_in_seq_order() {
    let (hub, _rx) = hub();
    let both = waiting(&hub, &[1, 2], 100);
    let removed = |id: u32| EventBody::Remove {
        kind: RecordKind::Terminal,
        id: TerminalId::from_u32(id).to_string(),
    };
    let mut second = None;
    let first = hub.publish_then(&removed(1), || {
        if hub.waits.try_lock().is_ok() && hub.reg.try_lock().is_ok() {
            second = Some(hub.publish(&removed(2)));
        }
    });
    let second = second.unwrap_or_else(|| hub.publish(&removed(2)));
    assert!(first < second);
    assert_eq!(both.take().0, [(0, Change::Removed), (1, Change::Removed)]);
}

#[test]
fn a_leaving_client_cancels_its_waits_only() {
    let (hub, _rx) = hub();
    let mine = waiting(&hub, &[1], 100);
    let theirs = Arc::new(Waiter::new(2, vec![TerminalId::from_u32(1)], 100));
    hub.waits().push(Arc::clone(&theirs));
    let before = hub.pulse.now();
    hub.remove(1);
    assert!(mine.take().1);
    assert!(!theirs.take().1);
    assert!(hub.pulse.now() > before, "the waiters wake");
    // A client that is gone registers nothing.
    assert!(
        hub.wait_begin(Waiter::new(1, vec![TerminalId::from_u32(1)], 100))
            .is_none()
    );
}

#[test]
fn admitted_work_is_pending_until_done_and_a_stop_closes_admission() {
    // D11: what a decision admits is applied in the lock it was made in.
    let hub = Arc::new(hub().0);
    hub.set_resuming(vec![TerminalId::from_u32(7)]);
    let admit = |admission| hub.decide(1, |live, closed, _| ((live.pending, closed), None, admission));
    let (seen, first) = admit(Admission::Work);
    assert_eq!(seen, (1, false));
    let (seen, second) = admit(Admission::Work);
    assert_eq!(seen, (2, false), "the first launch is pending");
    // A new resume plan replaces the resumes only, never the admitted work.
    hub.set_resuming(Vec::new());
    assert_eq!(hub.live().pending, 2);
    drop(first);
    assert_eq!(hub.live().pending, 1);
    assert!(second.is_some());
    assert!(!hub.draining());
    let (seen, none) = admit(Admission::Close);
    assert_eq!((seen, none.is_none()), ((1, false), true));
    assert!(hub.draining());
    assert_eq!(
        admit(Admission::None).0,
        (1, true),
        "nothing is admitted after an accepted stop"
    );
    drop(second);
    assert_eq!(hub.live().pending, 0);
}

#[test]
fn a_start_and_its_quick_exit_leave_no_live_terminal_whatever_order_they_record_in() {
    // A program that exits at once: its start records the count while its exit drops it on another thread.
    // Whichever records last, the daemon ends with no live terminal and its idle deadline armed (E2E-16).
    let (timer, _rx) = mpsc::channel();
    let clock = Arc::new(DaemonClock::virtual_at(0));
    let hub = Hub::with_idle(
        IdleHook {
            clock: Arc::clone(&clock),
            timer,
        },
        0,
        0,
    );
    let running = AtomicU32::new(0);
    for round in 0..2_000 {
        running.fetch_add(1, Ordering::AcqRel);
        let gate = Barrier::new(2);
        std::thread::scope(|s| {
            let (hub, running, gate) = (&hub, &running, &gate);
            s.spawn(move || {
                gate.wait();
                hub.set_live(running);
            });
            s.spawn(move || {
                gate.wait();
                running.fetch_sub(1, Ordering::AcqRel);
                hub.set_live(running);
            });
        });
        assert_eq!(hub.live().live_terminals, 0, "round {round}");
    }
    clock.advance(60_000);
    assert!(hub.close_if_idle(), "idle exit is due 60 s after the last exit");
}

#[test]
fn idle_exit_closes_admission_only_once_due() {
    let (timer, _rx) = mpsc::channel();
    let clock = Arc::new(DaemonClock::virtual_at(0));
    let hub = Hub::with_idle(
        IdleHook {
            clock: Arc::clone(&clock),
            timer,
        },
        0,
        0,
    );
    assert!(!hub.close_if_idle());
    assert!(!hub.draining());
    clock.advance(60_000);
    assert!(hub.close_if_idle());
    assert!(hub.draining());
}
