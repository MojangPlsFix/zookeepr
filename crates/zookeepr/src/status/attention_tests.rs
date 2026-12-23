use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, Word};
use zookeepr_proto::msg::AppView;
use zookeepr_proto::notify::AttentionReason::{self, Blocked, Done, Error};

use super::{Applied, Before, Marks, RATE_MS, apply, cause, decide};
use crate::status::{Event, Report, mark_unread, watched};

fn tid(s: &str) -> TerminalId {
    s.parse().unwrap()
}

fn report(word: Option<Word>) -> Event<'static> {
    Event::Report(Report {
        word,
        kind: None,
        id: "",
        app: "",
        msg: "",
    })
}

/// What the app shows (`app.view`); `None`: no app, or no view yet.
#[derive(Clone)]
enum Window {
    /// Tray-only: the window is closed (`visible:false`).
    Closed,
    Unfocused,
    /// Focused, showing this terminal.
    Showing(&'static str),
}

fn view(window: &Window) -> AppView {
    match window {
        Window::Closed => AppView::default(),
        Window::Unfocused => AppView {
            visible: true,
            focused: false,
            visible_terminal: Some(tid("t_1")),
            ..AppView::default()
        },
        Window::Showing(t) => AppView {
            visible: true,
            focused: true,
            visible_terminal: Some(tid(t)),
            ..AppView::default()
        },
    }
}

/// One terminal's status and limiter, stepped like the terminal's sink does.
struct Agent {
    id: TerminalId,
    status: AgentStatus,
    marks: Marks,
    reports_done: bool,
}

impl Agent {
    fn new(id: &str) -> Agent {
        Agent {
            id: tid(id),
            status: AgentStatus::default(),
            marks: Marks::default(),
            reports_done: true,
        }
    }

    fn step(&mut self, event: Event<'_>, window: Option<&Window>, now_ms: u64) -> Applied {
        let shown = window.map(view);
        let id = &self.id;
        apply(
            &mut self.status,
            event,
            self.reports_done,
            || shown.as_ref().is_some_and(|v| watched(v, id)),
            &mut self.marks,
            now_ms,
        )
    }

    /// The attention a root report of `word` raises at `s` seconds (with the window unfocused).
    fn at(&mut self, s: f64, word: Word) -> Option<AttentionReason> {
        self.step(report(Some(word)), Some(&Window::Unfocused), (s * 1000.0) as u64)
            .attention
    }
}

#[test]
fn blocked_raises_toast_when_not_watched() {
    // AC-NOTIF-01 (the daemon's decision; the toast itself is the app's, M3.U9).
    let windows = [
        None,
        Some(Window::Closed),
        Some(Window::Unfocused),
        Some(Window::Showing("t_2")),
    ];
    for window in &windows {
        for from in [None, Some(Word::Working), Some(Word::Idle)] {
            let mut agent = Agent::new("t_1");
            if let Some(word) = from {
                agent.step(report(Some(word)), window.as_ref(), 0);
            }
            let first = agent.step(report(Some(Word::Blocked)), window.as_ref(), 10_000);
            assert_eq!(
                first,
                Applied {
                    changed: true,
                    attention: Some(Blocked)
                },
                "from {from:?}"
            );
            assert_eq!(agent.marks.attention_ms, Some(10_000));
        }
    }
}

#[test]
fn error_and_done_raise_on_a_new_result() {
    // AC-NOTIF-02, AC-NOTIF-03.
    let mut agent = Agent::new("t_1");
    assert_eq!(agent.at(0.0, Word::Working), None);
    assert_eq!(agent.at(10.0, Word::Error), Some(Error));
    assert_eq!(agent.at(20.0, Word::Working), None);
    assert_eq!(agent.at(30.0, Word::Done), Some(Done));
    // Straight from blocked to a result.
    assert_eq!(agent.at(40.0, Word::Blocked), Some(Blocked));
    assert_eq!(agent.at(50.0, Word::Error), Some(Error));
    assert_eq!(agent.at(60.0, Word::Blocked), Some(Blocked));
    assert_eq!(agent.at(70.0, Word::Done), Some(Done));
}

#[test]
fn completion_toast_only_on_generation_advance() {
    // AC-NOTIF-03: an interruption (`working → idle` from a harness that reports done) raises nothing;
    // `working → blocked` raises only the blocked attention; idle after a turn is the result of a harness that
    // never reports done.
    let mut agent = Agent::new("t_1");
    agent.at(0.0, Word::Working);
    assert_eq!(agent.at(10.0, Word::Idle), None);
    assert_eq!(agent.status.completion_gen, 0);
    agent.at(20.0, Word::Working);
    assert_eq!(agent.at(30.0, Word::Blocked), Some(Blocked));
    assert_eq!(agent.status.completion_gen, 0);

    let mut no_done = Agent::new("t_1");
    no_done.reports_done = false;
    no_done.at(0.0, Word::Working);
    assert_eq!(no_done.at(10.0, Word::Idle), Some(Done));
}

#[test]
fn watched_terminal_never_notifies() {
    // AC-NOTIF-04: the terminal shown in the focused window raises nothing, and its result is seen at once.
    let watching = Some(Window::Showing("t_1"));
    let mut agent = Agent::new("t_1");
    for (s, word) in [
        (0, Word::Working),
        (10, Word::Blocked),
        (20, Word::Error),
        (30, Word::Done),
    ] {
        let step = agent.step(report(Some(word)), watching.as_ref(), s * 1000);
        assert_eq!(
            step,
            Applied {
                changed: true,
                attention: None
            },
            "{word:?}"
        );
        assert_eq!(agent.status.seen_gen, agent.status.completion_gen, "{word:?}");
    }
    assert_eq!(agent.marks.attention_ms, None);
    // The view of a non-selected environment (`visible:false`) does not watch, even focused on that id.
    let elsewhere = AppView {
        visible: false,
        ..view(&Window::Showing("t_1"))
    };
    let mut other = Agent::new("t_1");
    let step = apply(
        &mut other.status,
        report(Some(Word::Blocked)),
        true,
        || watched(&elsewhere, &tid("t_1")),
        &mut other.marks,
        5,
    );
    assert_eq!(step.attention, Some(Blocked));
}

#[test]
fn one_toast_per_terminal_per_5s() {
    // AC-NOTIF-05: triggers at 0, 1 and 4.9 s raise one; one at 5.0 s is allowed; another terminal is separate.
    let mut a = Agent::new("t_1");
    let mut b = Agent::new("t_2");
    let triggers = |agent: &mut Agent, at: &[f64]| {
        at.iter()
            .map(|&s| {
                agent.at(s, Word::Working);
                agent.at(s, Word::Blocked)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(triggers(&mut a, &[0.0, 1.0, 4.9]), [Some(Blocked), None, None]);
    assert_eq!(triggers(&mut b, &[1.0]), [Some(Blocked)]);
    assert_eq!(triggers(&mut a, &[5.0]), [Some(Blocked)]);
}

#[test]
fn repeated_report_no_retrigger() {
    // AC-NOTIF-06, and the non-transitions: a repeated report, a seen result, an exit and OSC 133 A.
    let mut agent = Agent::new("t_1");
    assert_eq!(agent.at(0.0, Word::Blocked), Some(Blocked));
    let again = agent.step(report(Some(Word::Blocked)), Some(&Window::Unfocused), 60_000);
    assert_eq!(
        again,
        Applied {
            changed: true,
            attention: None
        }
    );
    agent.at(70.0, Word::Error);
    for (event, s) in [(report(Some(Word::Error)), 80), (Event::Seen, 90)] {
        assert_eq!(agent.step(event, None, s * 1000).attention, None);
    }
    for end in [Event::Exited, Event::PromptStart] {
        agent.at(100.0, Word::Blocked);
        assert_eq!(agent.step(end, None, 200_000).attention, None);
    }
    assert_eq!(agent.step(report(None), None, 300_000).attention, None);
}

#[test]
fn unchanged_status_asks_nothing() {
    // A no-op event never asks whether the terminal is watched and never raises.
    let mut agent = Agent::new("t_1");
    let step = apply(
        &mut agent.status,
        Event::Exited,
        true,
        || panic!("asked"),
        &mut agent.marks,
        0,
    );
    assert_eq!(
        step,
        Applied {
            changed: false,
            attention: None
        }
    );
}

#[test]
fn notification_timeline_rate_limit_and_transitions() {
    // AC-NOTIF-19 (window unfocused). The interleaved error and blocked go to two other terminals: one terminal
    // twice within 5 s would contradict AC-NOTIF-05.
    let mut t = Agent::new("t_1");
    let mut u = Agent::new("t_2");
    let mut v = Agent::new("t_3");
    assert_eq!(t.at(0.0, Word::Blocked), Some(Blocked));
    assert_eq!(u.at(1.0, Word::Error), Some(Error));
    assert_eq!(t.at(2.0, Word::Working), None);
    assert_eq!(v.at(2.0, Word::Blocked), Some(Blocked));
    assert_eq!(t.at(3.0, Word::Blocked), None, "within 5 s of the attention at 0 s");
    assert_eq!(t.at(6.5, Word::Blocked), None, "an identical report");
    assert_eq!(t.at(7.0, Word::Working), None);
    assert_eq!(t.at(8.0, Word::Done), Some(Done));
    assert_eq!(t.at(9.0, Word::Blocked), None, "suppressed: within 5 s of 8 s");
    assert_eq!(t.at(12.0, Word::Working), None);
    assert_eq!(
        t.at(13.0, Word::Blocked),
        Some(Blocked),
        "5.0 s after 8 s; the suppressed one did not count"
    );
}

#[test]
fn s_notify_timeline_raises_toasts_1_to_5() {
    // AC-TRAY-13: the `s-notify` timeline of docs/ui/FIXTURES.md §7.11, decided by the daemon. The window shows
    // `t_update_ui_plan`'s tab, unfocused until +12 s.
    let mut plan = Agent::new("t_00000001");
    let mut omp = Agent::new("t_00000002");
    let mut codex = Agent::new("t_00000003");
    let unfocused = AppView {
        visible_terminal: Some(plan.id.clone()),
        ..view(&Window::Unfocused)
    };
    let focused = AppView {
        focused: true,
        ..unfocused.clone()
    };
    let mut raised = Vec::new();
    let steps: [(f64, usize, Word); 14] = [
        (0.0, 0, Word::Working),
        (0.0, 1, Word::Working),
        (0.0, 2, Word::Working),
        (1.0, 0, Word::Blocked),
        (2.0, 0, Word::Working),
        (3.0, 0, Word::Blocked),
        (3.5, 0, Word::Blocked),
        (4.0, 0, Word::Working),
        (6.5, 0, Word::Blocked),
        (8.0, 1, Word::Done),
        (9.0, 2, Word::Error),
        (13.0, 1, Word::Working),
        (13.5, 1, Word::Blocked),
        (15.0, 0, Word::Blocked),
    ];
    for (s, who, word) in steps {
        let shown = if s >= 12.0 { &focused } else { &unfocused };
        let agent = match who {
            0 => &mut plan,
            1 => &mut omp,
            _ => &mut codex,
        };
        if s == 15.0 {
            agent.at(14.0, Word::Working);
        }
        let id = agent.id.clone();
        let step = apply(
            &mut agent.status,
            report(Some(word)),
            true,
            || watched(shown, &id),
            &mut agent.marks,
            (s * 1000.0) as u64,
        );
        if let Some(reason) = step.attention {
            raised.push((s, id.as_str().to_owned(), reason));
        }
    }
    let at = |s: f64, t: &str, r| (s, t.to_owned(), r);
    assert_eq!(
        raised,
        [
            at(1.0, "t_00000001", Blocked),
            at(6.5, "t_00000001", Blocked),
            at(8.0, "t_00000002", Done),
            at(9.0, "t_00000003", Error),
            at(13.5, "t_00000002", Blocked),
        ]
    );
}

#[test]
fn decide_rate_limit_edges() {
    let working = AgentStatus {
        word: Some(Word::Working),
        ..AgentStatus::default()
    };
    let blocked = AgentStatus {
        word: Some(Word::Blocked),
        ..AgentStatus::default()
    };
    let before = Before::of(&working);
    assert_eq!(cause(before, &blocked), Some(Blocked));
    assert_eq!(cause(before, &working), None);
    let mut marks = Marks {
        attention_ms: Some(10_000),
        ..Marks::default()
    };
    assert_eq!(decide(before, &blocked, false, &mut marks, 10_000 + RATE_MS - 1), None);
    assert_eq!(marks.attention_ms, Some(10_000));
    // A clock that went back does not hold attention up.
    assert_eq!(decide(before, &blocked, false, &mut marks, 1_000), Some(Blocked));
    assert_eq!(marks.attention_ms, Some(1_000));
    assert_eq!(decide(before, &blocked, true, &mut marks, 100_000), None);
    assert_eq!(marks.attention_ms, Some(1_000));
    assert_eq!(
        decide(before, &blocked, false, &mut marks, 1_000 + RATE_MS),
        Some(Blocked)
    );
    assert_eq!(marks.attention_ms, Some(1_000 + RATE_MS));
}

#[test]
fn a_quiet_agent_says_nothing_when_done() {
    // AC-NOTIF-21: only the finished turn is silent; a block and a failure still ask, and the silent one does not
    // count toward the rate limit.
    let mut agent = Agent::new("t_1");
    agent.marks.quiet = true;
    agent.at(0.0, Word::Working);
    assert_eq!(agent.at(10.0, Word::Done), None);
    assert_eq!(agent.marks.attention_ms, None);
    assert_eq!(agent.at(11.0, Word::Blocked), Some(Blocked));
    assert_eq!(agent.at(20.0, Word::Error), Some(Error));
    let mut no_done = Agent::new("t_1");
    (no_done.marks.quiet, no_done.reports_done) = (true, false);
    no_done.at(0.0, Word::Working);
    assert_eq!(no_done.at(10.0, Word::Idle), None, "idle after a turn is its done");
    assert_eq!(no_done.status.completion_gen, 1, "the result still counts");
}

/// AC-AGENT-55: an agent that comes back in its tab reports `idle`: its unseen result was told, and is not told again.
#[test]
fn a_result_that_outlives_a_resume_is_told_once() {
    for (result, reason) in [(Word::Done, Done), (Word::Error, Error)] {
        let mut agent = Agent::new("t_1");
        agent.at(0.0, Word::Working);
        assert_eq!(agent.at(10.0, result), Some(reason));
        let result_gen = agent.status.completion_gen;
        for s in [100.0, 200.0] {
            assert_eq!(agent.at(s, Word::Idle), None);
        }
        assert_eq!(agent.status.completion_gen, result_gen);
        assert_ne!(agent.status.seen_gen, result_gen, "nobody looked");
        agent.at(300.0, Word::Working);
        assert_eq!(agent.at(310.0, result), Some(reason), "a new one is told");
    }
}

/// A done agent marked unread while its tab was the visible one.
fn marked() -> Agent {
    let mut agent = Agent::new("t_1");
    agent.step(report(Some(Word::Working)), Some(&Window::Showing("t_1")), 0);
    agent.step(report(Some(Word::Done)), Some(&Window::Showing("t_1")), 1);
    assert_eq!(mark_unread(&mut agent.status), Some(true));
    agent.marks.unread_hold = true;
    agent
}

#[test]
fn a_held_mark_outlives_the_watched_window_until_a_new_turn() {
    // AC-AGENT-50.
    let watching = Some(Window::Showing("t_1"));
    let mut agent = marked();
    let repeated = agent.step(report(Some(Word::Done)), watching.as_ref(), 10);
    assert_eq!((repeated.attention, agent.marks.unread_hold), (None, true));
    assert_ne!(agent.status.seen_gen, agent.status.completion_gen);
    agent.step(report(Some(Word::Working)), watching.as_ref(), 20);
    assert!(!agent.marks.unread_hold);
    assert_eq!(
        agent.status.seen_gen, agent.status.completion_gen,
        "the mark ended with the new turn"
    );

    // A result with no `working` before it is a new turn too: it is seen or unseen as any other.
    let mut agent = marked();
    agent.step(report(Some(Word::Error)), Some(&Window::Unfocused), 20);
    assert!(!agent.marks.unread_hold);
    assert_eq!(agent.status.completion_gen - agent.status.seen_gen, 2);
}
