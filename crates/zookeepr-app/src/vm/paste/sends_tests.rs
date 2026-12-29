//! Unit tests of the pastes to servers: turns, answers, and what giving one up leaves to do.

use super::*;

const ENV: &str = "ssh:a";

fn sends() -> Sends<u8> {
    Sends::default()
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// A paste of `a.png` into `tab` that has its turn, with its id.
fn started(sends: &mut Sends<u8>, tab: &str) -> u64 {
    match sends.push(ENV, tab, names(&["a.png"]), 7, 0) {
        Next::Open(id) => id,
        other => panic!("{other:?}"),
    }
}

fn shown(sends: &Sends<u8>, tab: &str) -> Option<Line> {
    sends.line(tab, "Box", TELL_AFTER_MS)
}

#[test]
fn a_paste_goes_part_by_part_and_the_next_one_after_it() {
    let mut s = sends();
    let id = started(&mut s, "t1");
    assert_eq!(s.push(ENV, "t2", names(&["b", "c"]), 8, 0), Next::Nothing);
    let other = s.push("ssh:b", "t3", names(&["d"]), 9, 0);
    assert!(matches!(other, Next::Open(_)), "another server does not wait");

    assert_eq!(s.reading(ENV, id), Some(("t1", &mut 7)));
    s.asked(ENV, 0, 40, false);
    assert_eq!(s.reading(ENV, id), None);
    assert_eq!(s.answered(ENV, "t1", Ok(vec![])), (Next::Read(id), None));
    assert_eq!(s.answered(ENV, "t1", Ok(vec![])), (Next::Nothing, None), "nobody asked");
    s.asked(ENV, 0, 100, true);
    assert_eq!(
        s.answered(ENV, "t9", Ok(vec![])),
        (Next::Nothing, None),
        "another tab's"
    );
    let paths = names(&["/x"]);
    let (next, over) = s.answered(ENV, "t1", Ok(paths.clone()));
    let sent = Over::Sent {
        tab: "t1".into(),
        what: "a.png".into(),
        paths,
        work: 7,
    };
    assert_eq!(over, Some(sent));
    let Next::Open(second) = next else { panic!("{next:?}") };
    assert_ne!(second, id);
}

#[test]
fn the_line_comes_after_half_a_second_and_says_which_file() {
    let mut s = sends();
    s.push(ENV, "t1", names(&["a.png", "b.png", "c"]), 7, 1000);
    s.push(ENV, "t2", names(&["d"]), 7, 1000);
    s.asked(ENV, 1, 43, false);
    assert_eq!(s.line("t1", "Box", 1499), None);
    let line = |text: &str, percent| {
        Some(Line::Sending {
            text: text.to_owned(),
            percent,
        })
    };
    assert_eq!(
        s.line("t1", "Box", 1500),
        line("Sending b.png to Box, 2 of 3…", Some(43))
    );
    assert_eq!(s.line("t2", "Box", 1500), line("d waits to be sent to Box", None));
    assert_eq!(s.line("t3", "Box", 1500), None);
}

/// AC-SSH-87: whatever it was doing, the line is gone at once and nothing is typed. The next paste starts when no answer to
/// this one can come any more.
#[test]
fn cancel_ends_a_paste_wherever_it_is() {
    // Nothing was sent.
    let mut s = sends();
    let id = started(&mut s, "t1");
    assert_eq!(s.cancel("t1"), Some((ENV.into(), Next::Nothing)));
    assert_eq!(s.reading(ENV, id), None);
    assert_eq!(shown(&s, "t1"), None);
    assert!(matches!(s.push(ENV, "t1", names(&["b"]), 1, 0), Next::Open(_)));

    let drop_it = || Some((ENV.to_owned(), Next::Drop { tab: "t1".into() }));
    // A part is out: its answer comes, then that of the drop.
    let mut s = sends();
    started(&mut s, "t1");
    s.push(ENV, "t1", names(&["b"]), 1, 0);
    s.asked(ENV, 0, 10, false);
    assert_eq!(s.cancel("t1"), drop_it());
    assert_eq!(s.dropping(ENV, true), Next::Nothing);
    assert!(
        matches!(shown(&s, "t1"), Some(Line::Sending { percent: None, .. })),
        "the next one's"
    );
    assert_eq!(s.answered(ENV, "t1", Ok(vec![])), (Next::Nothing, None));
    let (next, over) = s.answered(ENV, "t1", Err("not complete".into()));
    assert!(matches!(next, Next::Open(_)) && over.is_none(), "{next:?} {over:?}");

    // The next part is being read.
    let mut s = sends();
    let id = started(&mut s, "t1");
    s.asked(ENV, 0, 10, false);
    s.answered(ENV, "t1", Ok(vec![]));
    assert_eq!(s.cancel("t1"), drop_it());
    assert_eq!(s.reading(ENV, id), None, "what was read goes nowhere");
    assert_eq!(s.dropping(ENV, true), Next::Nothing);
    s.push(ENV, "t2", names(&["b"]), 1, 0);
    assert!(matches!(s.answered(ENV, "t1", Err("x".into())), (Next::Open(_), None)));

    // The last part is out: the core finishes it, and its paths are typed nowhere.
    let mut s = sends();
    started(&mut s, "t1");
    s.asked(ENV, 0, 100, true);
    assert_eq!(s.cancel("t1"), Some((ENV.into(), Next::Nothing)));
    assert_eq!(s.cancel("t1"), None, "once");
    assert_eq!(s.answered(ENV, "t1", Ok(names(&["/x"]))), (Next::Nothing, None));

    // One that waits.
    let mut s = sends();
    let id = started(&mut s, "t1");
    s.push(ENV, "t2", names(&["b"]), 1, 0);
    assert_eq!(s.cancel("t2"), Some((ENV.into(), Next::Nothing)));
    assert!(shown(&s, "t2").is_none() && s.reading(ENV, id).is_some());
}

#[test]
fn a_connection_that_is_gone_answers_no_drop() {
    let mut s = sends();
    started(&mut s, "t1");
    s.asked(ENV, 0, 10, false);
    s.answered(ENV, "t1", Ok(vec![]));
    s.push(ENV, "t2", names(&["b"]), 1, 0);
    s.cancel("t1");
    assert!(matches!(s.dropping(ENV, false), Next::Open(_)));
    assert_eq!(s.dropping("ssh:z", true), Next::Nothing);
    assert_eq!(s.dropping(ENV, true), Next::Nothing, "it is being read, not given up");
}

/// AC-SSH-64: a cut, a refusal and a file that cannot be read end it with a reason, and the next one has its turn.
#[test]
fn a_failure_has_its_reason_and_lets_the_next_one_go() {
    let failed = |begun| {
        Some(Over::Failed {
            tab: "t1".into(),
            what: "a.png".into(),
            why: "why".into(),
            begun,
        })
    };
    let mut s = sends();
    started(&mut s, "t1");
    s.push(ENV, "t2", names(&["b"]), 1, 0);
    s.asked(ENV, 0, 10, false);
    let (next, over) = s.answered(ENV, "t1", Err("why".into()));
    assert_eq!(over, failed(true));
    assert!(matches!(next, Next::Open(_)));

    // It could not be opened: the core knows nothing of it.
    let mut s = sends();
    let id = started(&mut s, "t1");
    assert_eq!(s.stopped(ENV, id + 1, "why".into()), (Next::Nothing, None));
    assert_eq!(s.stopped(ENV, id, "why".into()), (Next::Nothing, failed(false)));
    assert_eq!(s.stopped(ENV, id, "why".into()), (Next::Nothing, None));

    // It became shorter in the middle: the core drops the start of it.
    let id = started(&mut s, "t1");
    s.asked(ENV, 0, 10, false);
    s.answered(ENV, "t1", Ok(vec![]));
    let drop_it = Next::Drop { tab: "t1".into() };
    assert_eq!(s.stopped(ENV, id, "why".into()), (drop_it, failed(true)));
}

/// A cut between two parts: the new connection's core has no start of it.
#[test]
fn a_connection_that_ends_while_a_part_is_read_ends_the_paste() {
    let mut s = sends();
    let id = started(&mut s, "t1");
    assert_eq!(s.lost("ssh:z", "cut"), (Next::Nothing, None));
    assert_eq!(s.lost(ENV, "cut"), (Next::Nothing, None), "nothing was sent yet");
    assert!(s.reading(ENV, id).is_some());
    s.asked(ENV, 0, 10, false);
    assert_eq!(s.lost(ENV, "cut"), (Next::Nothing, None), "its answer says so");
    s.answered(ENV, "t1", Ok(vec![]));
    s.push(ENV, "t2", names(&["b"]), 1, 0);
    let (next, over) = s.lost(ENV, "cut");
    assert!(matches!(next, Next::Open(_)), "{next:?}");
    assert!(matches!(over, Some(Over::Failed { why, begun: true, .. }) if why == "cut"));
    assert_eq!(s.reading(ENV, id), None);
}

#[test]
fn a_message_stays_until_it_is_dismissed_or_replaced() {
    let mut s = sends();
    s.fail("t1", "Could not".into());
    assert_eq!(shown(&s, "t1"), Some(Line::Failed("Could not".into())));
    assert_eq!(shown(&s, "t2"), None);
    assert_eq!(s.cancel("t1"), None);
    assert_eq!(shown(&s, "t1"), None);
    s.fail("t1", "Could not".into());
    started(&mut s, "t1");
    assert!(matches!(shown(&s, "t1"), Some(Line::Sending { .. })));
}

#[test]
fn a_paste_whose_tab_is_gone_is_found_once() {
    let mut s = sends();
    started(&mut s, "t1");
    assert_eq!(s.orphan(|tab| tab == "t1"), None);
    assert_eq!(s.orphan(|_| false).as_deref(), Some("t1"));
    s.asked(ENV, 0, 1, false);
    s.cancel("t1");
    assert_eq!(s.orphan(|_| false), None);
}
