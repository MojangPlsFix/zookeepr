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
