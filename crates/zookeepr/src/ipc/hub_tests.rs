use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Barrier};

use serde_json::json;
use zookeepr_proto::model::{AgentStatus, TermState, Word};
use zookeepr_proto::msg::RecordKind;

use super::*;
use crate::ipc::platform;
use crate::term::attach::Outlet as _;

fn hub() -> (Hub, Receiver<Cmd<Deadline>>) {
    let (timer, rx) = mpsc::channel();
    let hook = IdleHook {
        clock: Arc::new(DaemonClock::virtual_at(0)),
        timer,
    };
    (Hub::with_idle(hook, 1, 0), rx)
}

fn frozen_clock() -> Arc<DaemonClock> {
    Arc::new(DaemonClock::virtual_at(0))
}

/// A connected client: the other end of its socket, and its id.
fn client(hub: &Hub) -> (platform::Stream, ClientId) {
    let (peer, sock) = platform::Stream::pair().unwrap();
    (peer, hub.add(Arc::new(ClientQueue::new(1 << 10, sock, frozen_clock()))))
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
    hub.set_waiting(Waiting {
        resuming: vec![TerminalId::from_u32(7)],
        ..Waiting::default()
    });
    let (_peer, id) = client(&hub);
    let admit = |admission| {
        hub.decide(id, |live, closed, _| ((live.pending, closed), None, admission))
            .expect("connected")
    };
    let (seen, first) = admit(Admission::Work);
    assert_eq!(seen, (1, false));
    let (seen, second) = admit(Admission::Work);
    assert_eq!(seen, (2, false), "the first launch is pending");
    // A new resume plan replaces the resumes only, never the admitted work.
    hub.set_waiting(Waiting::default());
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

/// What a logout ends is told as it is: the daemon's own session until linger is on, and a unit only while an app that came
/// over SSH left its `keepalive`.
#[test]
fn a_logout_ends_a_session_always_and_a_unit_while_a_login_keeps_it() {
    let hub = Arc::new(hub().0);
    let told = |hub: &Hub| {
        let live = hub.live().logout_ends;
        assert_eq!(
            hub.flags().logout_ends.load(Ordering::Acquire),
            live,
            "the records say the same"
        );
        live
    };
    let (_peer, keepalive) = client(&hub);
    assert!(!hub.set_ends(|ends| ends.unit = true), "nobody came over SSH");
    assert!(!told(&hub));
    hub.decide(keepalive, |_, _, _| ((), Some(Role::Keepalive), Admission::None));
    assert!(told(&hub));
    assert!(hub.remove(keepalive), "its login ended");
    assert!(!told(&hub));

    assert!(hub.set_ends(|ends| ends.session = true));
    let (_peer, other) = client(&hub);
    assert!(!hub.remove(other), "another connection says nothing of it");
    assert!(told(&hub));
    assert!(hub.set_ends(|ends| *ends = Ends::default()));
    assert!(!told(&hub));
}

/// "One app, one connection": from the moment an app's new connection said hello, a request its older one still had on the
/// way is not even decided, and the older one, late, never takes over from the newer.
#[test]
fn nothing_an_apps_older_connection_still_sends_is_decided() {
    let hub = Arc::new(hub().0);
    let clients: Vec<_> = (0..4).map(|_| client(&hub)).collect();
    let [old, other, new, late] = [0, 1, 2, 3].map(|n| clients[n].1);
    let claim = |id, app| {
        hub.claim(id, app)
            .map(|older| older.into_iter().map(|(id, _)| id).collect::<Vec<_>>())
    };
    assert_eq!(claim(old, "laptop"), Some(vec![]));
    assert_eq!(claim(other, "desktop"), Some(vec![]), "another app of the same user");
    assert_eq!(claim(late, "laptop"), Some(vec![old]));
    assert_eq!(claim(new, "laptop"), None, "its hello came after a newer connection's");
    let decided = |id| hub.decide(id, |_, _, _| ((), None, Admission::Work)).is_some();
    assert!(!decided(old));
    assert!(decided(other) && decided(late));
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

/// A core that stays for another reason looks again 60 s later, and only then may leave.
#[test]
fn a_core_that_stays_is_due_again_later() {
    let (timer, rx) = mpsc::channel();
    let clock = Arc::new(DaemonClock::virtual_at(0));
    let hook = IdleHook {
        clock: Arc::clone(&clock),
        timer,
    };
    let hub = Hub::with_idle(hook, 0, 0);
    let armed = || rx.try_iter().last();
    assert!(matches!(armed(), Some(Cmd::Arm(Deadline::Idle, 60_000))));
    clock.advance(30_000);
    hub.stay_idle();
    assert!(armed().is_none(), "not due yet");
    clock.advance(30_000);
    hub.stay_idle();
    assert!(matches!(armed(), Some(Cmd::Arm(Deadline::Idle, 120_000))));
    assert!(!hub.close_if_idle());
    clock.advance(60_000);
    assert!(hub.close_if_idle());
}

/// List replies against the events published while they are built.
#[cfg(unix)]
mod lists {
    use std::os::unix::net::UnixStream;

    use zookeepr_proto::frame::{Origin, read_frame};
    use zookeepr_proto::msg::{DaemonMsg, decode_daemon_msg};

    use super::frozen_clock;
    use super::*;
    use crate::core::dispatch::done;
    use crate::core::list_order::LIST_BUILDS;
    use crate::core::queue::{CLIENT_QUEUE_CAP, Pop};
    use crate::ipc::conn::Out;

    /// One thing a client got: an event with its `seq`, or the reply to the request with that id.
    #[derive(Debug, PartialEq)]
    enum Got {
        Removed(u64, String),
        Activity(u64),
        Reply(u64),
    }

    /// A connected client, subscribed or not, with the other end of its socket.
    fn client(hub: &Hub, subscribed: bool) -> (ClientId, Arc<ClientQueue>, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let queue = Arc::new(ClientQueue::new(CLIENT_QUEUE_CAP, ours, frozen_clock()));
        let id = hub.add(Arc::clone(&queue));
        if subscribed {
            hub.subscribe(id, |_, _, _| encode(&Outbound::Response(done(0))));
            assert_eq!(got(&queue), [Got::Reply(0)]);
        }
        (id, queue, theirs)
    }

    fn got(queue: &ClientQueue) -> Vec<Got> {
        std::iter::from_fn(|| match queue.next(false) {
            Pop::Item(Out::Msg(frame)) => Some(frame),
            _ => None,
        })
        .map(|frame| {
            let frame = read_frame(&mut &frame[..], Origin::Daemon).unwrap().unwrap();
            match decode_daemon_msg(frame.payload()).unwrap() {
                DaemonMsg::Response(reply) => Got::Reply(reply.id),
                DaemonMsg::Event(event) => match event.body {
                    EventBody::Remove { id, .. } => Got::Removed(event.seq, id),
                    EventBody::Activity { .. } => Got::Activity(event.seq),
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            }
        })
        .collect()
    }

    fn remove(hub: &Hub, id: &str) {
        hub.publish(&EventBody::Remove {
            kind: RecordKind::Terminal,
            id: id.to_owned(),
        });
    }

    fn activity(hub: &Hub) {
        hub.publish(&EventBody::Activity {
            terminal: TerminalId::from_u32(9),
        });
    }

    #[test]
    fn a_list_touched_while_built_is_built_again() {
        let (hub, _rx) = hub();
        let (id, queue, _sock) = client(&hub, true);
        let mut builds = 0;
        assert!(hub.reply_list(id, List::Terminals, || {
            builds += 1;
            if builds == 1 {
                remove(&hub, "t_1");
            }
            // Touches no row: never a reason to build again.
            activity(&hub);
            done(builds)
        }));
        assert_eq!(builds, 2);
        assert_eq!(
            got(&queue),
            [
                Got::Removed(1, "t_1".into()),
                Got::Activity(2),
                Got::Activity(3),
                Got::Reply(2)
            ]
        );
    }

    #[test]
    fn under_constant_events_the_last_build_is_followed_by_what_it_missed() {
        let (hub, _rx) = hub();
        let (id, queue, _sock) = client(&hub, true);
        let mut builds = 0;
        assert!(hub.reply_list(id, List::Terminals, || {
            builds += 1;
            remove(&hub, &format!("t_{builds}"));
            done(builds)
        }));
        assert_eq!(builds, u64::from(LIST_BUILDS));
        let mut expected: Vec<Got> = (1..=builds).map(|n| Got::Removed(n, format!("t_{n}"))).collect();
        // The reply, then the last build's event once more under the next `seq`: applied after the rows.
        expected.push(Got::Reply(builds));
        expected.push(Got::Removed(builds + 1, format!("t_{builds}")));
        assert_eq!(got(&queue), expected);
        // The list is no longer watched, and the next one is built once.
        remove(&hub, "t_0");
        assert!(hub.reply_list(id, List::Terminals, || done(99)));
        assert_eq!(got(&queue), [Got::Removed(builds + 2, "t_0".into()), Got::Reply(99)]);
        assert_eq!(hub.lock().lists.len(), 1, "finished lists are dropped");
    }

    #[test]
    fn a_client_without_events_is_answered_after_one_build_and_a_gone_one_never() {
        let (hub, _rx) = hub();
        let (id, queue, _sock) = client(&hub, false);
        let mut builds = 0;
        assert!(hub.reply_list(id, List::Terminals, || {
            builds += 1;
            remove(&hub, "t_1");
            done(builds)
        }));
        assert_eq!(got(&queue), [Got::Reply(1)]);
        hub.remove(id);
        assert!(!hub.reply_list(id, List::Terminals, || done(2)));
        assert_eq!(got(&queue), []);
    }

    #[test]
    fn a_gone_record_is_removed_after_its_reply_and_before_what_it_missed() {
        let (hub, _rx) = hub();
        let (id, queue, _sock) = client(&hub, true);
        let mut builds = 0;
        assert!(hub.reply_ordered(
            id,
            List::Terminals,
            || {
                builds += 1;
                remove(&hub, "t_other");
                Answer {
                    response: done(builds),
                    announce: Some(EventBody::Activity {
                        terminal: TerminalId::from_u32(9),
                    }),
                    gone: Some(EventBody::Remove {
                        kind: RecordKind::Terminal,
                        id: "t_gone".into(),
                    }),
                }
            },
            |_| {}
        ));
        let n = u64::from(LIST_BUILDS);
        let tail = &got(&queue)[usize::try_from(n).unwrap()..];
        assert_eq!(
            tail,
            [
                Got::Reply(n),
                Got::Activity(n + 1),
                Got::Removed(n + 2, "t_gone".into()),
                Got::Removed(n + 3, "t_other".into()),
            ]
        );
    }

    #[test]
    fn what_goes_with_a_reply_reaches_the_others_without_the_requester() {
        let (hub, _rx) = hub();
        let (watcher, watching, _a) = client(&hub, true);
        let (id, queue, _b) = client(&hub, false);
        let answer = || Answer {
            response: done(1),
            announce: Some(EventBody::Activity {
                terminal: TerminalId::from_u32(9),
            }),
            gone: Some(EventBody::Remove {
                kind: RecordKind::Terminal,
                id: "t_gone".into(),
            }),
        };
        // Without events of its own the requester gets the reply alone; the others get what is broadcast.
        assert!(hub.reply_ordered(id, List::Terminals, answer, |_| {}));
        assert_eq!(got(&queue), [Got::Reply(1)]);
        assert_eq!(got(&watching), [Got::Activity(1)]);
        hub.remove(id);
        assert!(!hub.reply_ordered(id, List::Terminals, answer, |_| {}));
        assert_eq!(got(&watching), [Got::Activity(2)]);
        hub.remove(watcher);
    }
}

/// AC-SSH-76: a tab the user looks at on either of two computers is seen, whichever app is the current one.
#[test]
fn a_tab_is_watched_while_any_app_shows_it() {
    let (hub, _rx) = hub();
    let [(_a, desk), (_b, laptop), (_c, cli)] = [client(&hub), client(&hub), client(&hub)];
    for id in [desk, laptop] {
        hub.lock().clients.get_mut(&id).unwrap().role = Some(Role::App);
    }
    let view = |terminal, focused| AppView {
        visible: true,
        focused,
        selected_project: None,
        selected_worktree: None,
        visible_terminal: Some(TerminalId::from_u32(terminal)),
    };
    hub.set_view(desk, view(1, true));
    hub.set_view(laptop, view(2, false));
    hub.set_view(cli, view(3, true));
    let seen = |id| {
        let id = TerminalId::from_u32(id);
        (hub.watched(&id), hub.on_screen(&id))
    };
    assert_eq!(
        [seen(1), seen(2), seen(3)],
        [(true, true), (false, true), (false, false)]
    );
    hub.set_view(laptop, view(2, true));
    assert_eq!([seen(1), seen(2)], [(true, true); 2]);
}

/// AC-SSH-81: an app that lost its tab to another, or has long left a terminal's output unanswered, looks at nothing: a
/// sleeping computer cannot say so itself. The first thing heard from it shows its window again.
#[test]
fn an_app_that_sleeps_looks_at_nothing() {
    let (hub, _rx) = hub();
    let clock = frozen_clock();
    let app = || {
        let (peer, sock) = platform::Stream::pair().unwrap();
        let queue = Arc::new(ClientQueue::new(1 << 10, sock, Arc::clone(&clock)));
        let id = hub.add(Arc::clone(&queue));
        hub.lock().clients.get_mut(&id).unwrap().role = Some(Role::App);
        (peer, queue, id)
    };
    let (_desk_end, _desk_queue, desk) = app();
    let (_laptop_end, laptop_queue, laptop) = app();
    let [one, two] = [1, 2].map(TerminalId::from_u32);
    let view = |terminal: &TerminalId, focused| AppView {
        visible: true,
        focused,
        selected_project: None,
        selected_worktree: None,
        visible_terminal: Some(terminal.clone()),
    };
    hub.set_view(desk, view(&two, false));
    hub.set_view(laptop, view(&one, true));
    let current = || hub.lock().app().map(|app| app.id);
    assert_eq!((hub.watched(&one), current()), (true, Some(laptop)));

    laptop_queue.owes_credit();
    clock.advance(9_000);
    laptop_queue.owes_credit();
    clock.advance(999);
    assert!(hub.watched(&one), "a slow one");
    clock.advance(1);
    assert!(!hub.watched(&one) && !hub.on_screen(&one), "since the first output");
    hub.set_view(desk, view(&two, true));
    assert_eq!(current(), Some(desk));
    assert!(laptop_queue.heard() && !laptop_queue.heard());
    assert!(hub.watched(&one));

    // A quiet terminal asks for no answer, and neither does a stream that ended.
    laptop_queue.owes_credit();
    laptop_queue.owes_nothing();
    clock.advance(900_000);
    assert!(hub.watched(&one));

    hub.taken_from(laptop, &two);
    assert!(hub.watched(&one), "another tab was taken");
    hub.taken_from(laptop, &one);
    assert!(!hub.on_screen(&one) && hub.view_of(laptop).is_some_and(|view| view.focused));
}
