use super::*;

const WINDOW: usize = CREDIT_WINDOW;
const SIZE: SizeMsg = SizeMsg {
    seq: 4,
    cols: 120,
    rows: 40,
};

fn live() -> Flow {
    let mut flow = Flow::new();
    let seq = flow.painted();
    assert!(flow.paint_written(seq).is_empty());
    assert_eq!(flow.phase(), Phase::Live);
    flow
}

fn data(emits: &[Emit]) -> usize {
    emits
        .iter()
        .map(|e| match e {
            Emit::Data(bytes) => bytes.len(),
            _ => 0,
        })
        .sum()
}

#[test]
fn a_new_stream_waits_for_its_history_paint_and_takes_no_live_bytes() {
    let mut flow = Flow::new();
    assert_eq!(flow.phase(), Phase::Waiting { recovery: false });
    assert_eq!(flow.due_paint(), Some(false));
    assert!(flow.waits_for_boundary());
    assert_eq!(flow.output(b"hello"), 0);
    assert_eq!(flow.held(), 0);
    assert!(flow.resized(SIZE).is_empty());
    assert!(flow.credit(10).is_empty());
    assert_eq!(flow.painted(), 1);
    assert_eq!(flow.phase(), Phase::Painting { seq: 1 });
    assert_eq!(flow.due_paint(), None);
    assert!(!flow.is_closed());
}

#[test]
fn live_bytes_during_a_paint_wait_until_it_is_written_and_go_out_in_order() {
    let mut flow = Flow::new();
    let seq = flow.painted();
    assert_eq!(flow.output(b"ab"), 0);
    assert!(flow.resized(SIZE).is_empty());
    assert_eq!(flow.output(b"cd"), 0);
    assert_eq!(flow.held(), 4);
    // A stale or foreign paint_seq changes nothing.
    assert!(flow.paint_written(seq + 1).is_empty());
    assert_eq!(flow.phase(), Phase::Painting { seq });
    assert_eq!(
        flow.paint_written(seq),
        vec![Emit::Data(b"ab".to_vec()), Emit::Size(SIZE), Emit::Data(b"cd".to_vec())]
    );
    assert_eq!((flow.held(), flow.uncredited()), (0, 4));
    assert_eq!(flow.output(b"ef"), 2);
    assert_eq!(flow.uncredited(), 6);
}

#[test]
fn consecutive_held_chunks_go_out_as_one() {
    let mut flow = Flow::new();
    let seq = flow.painted();
    assert_eq!(flow.output(b"ab"), 0);
    assert_eq!(flow.output(b""), 0);
    assert_eq!(flow.output(b"cd"), 0);
    assert_eq!(flow.paint_written(seq), vec![Emit::Data(b"abcd".to_vec())]);
}

#[test]
fn the_window_holds_exactly_one_mib_uncredited() {
    let mut flow = live();
    let chunk = vec![b'x'; 64 << 10];
    let mut sent = 0;
    for _ in 0..20 {
        sent += flow.output(&chunk);
    }
    assert_eq!(sent, WINDOW);
    assert_eq!(flow.uncredited(), WINDOW);
    assert_eq!(flow.held(), 20 * chunk.len() - WINDOW);
    // A partial window sends exactly what it has room for, then the rest waits.
    let emits = flow.credit(1000);
    assert_eq!(data(&emits), 1000);
    assert_eq!(flow.uncredited(), WINDOW);
    assert_eq!(flow.held(), 20 * chunk.len() - WINDOW - 1000);
    assert_eq!(flow.output(b"z"), 0);
    // Crediting everything drains the backlog and its order.
    let emits = flow.credit(WINDOW as u32);
    assert_eq!(data(&emits), 20 * chunk.len() - WINDOW - 1000 + 1);
    match emits.last() {
        Some(Emit::Data(bytes)) => assert_eq!(bytes.last(), Some(&b'z')),
        other => panic!("{other:?}"),
    }
    assert_eq!(flow.held(), 0);
}

#[test]
fn a_prefix_fills_the_window_and_the_rest_waits() {
    let mut flow = live();
    assert_eq!(flow.output(&vec![0; WINDOW - 3]), WINDOW - 3);
    assert_eq!(flow.output(b"abcdef"), 3);
    assert_eq!(flow.uncredited(), WINDOW);
    assert_eq!(flow.held(), 3);
    assert_eq!(flow.credit(2), vec![Emit::Data(b"de".to_vec())]);
    assert_eq!(flow.credit(u32::MAX), vec![Emit::Data(b"f".to_vec())]);
    assert_eq!(flow.uncredited(), 1);
    assert_eq!(flow.credit(u32::MAX), Vec::new());
    assert_eq!(flow.uncredited(), 0);
}

#[test]
fn a_marker_waits_behind_held_bytes_but_needs_no_credit() {
    let mut flow = live();
    assert!(flow.resized(SIZE).len() == 1);
    assert_eq!(flow.output(&vec![0; WINDOW + 5]), WINDOW);
    assert_eq!(flow.resized(SIZE), Vec::new());
    assert_eq!(flow.output(b"after"), 0);
    assert_eq!(flow.credit(5), vec![Emit::Data(vec![0; 5]), Emit::Size(SIZE)]);
    assert_eq!(flow.credit(5), vec![Emit::Data(b"after".to_vec())]);
}

#[test]
fn more_than_four_mib_waiting_is_dropped_for_a_recovery_paint() {
    let mut flow = live();
    assert_eq!(flow.output(&vec![0; WINDOW]), WINDOW);
    assert_eq!(flow.output(&vec![0; LIVE_BACKLOG_MAX]), 0);
    assert_eq!(flow.held(), LIVE_BACKLOG_MAX);
    assert_eq!(flow.phase(), Phase::Live);
    assert_eq!(flow.output(b"x"), 0);
    assert_eq!(flow.phase(), Phase::Waiting { recovery: true });
    assert_eq!(flow.due_paint(), Some(true));
    assert_eq!(flow.held(), 0);
    // Credits of bytes sent before the drop still count.
    assert_eq!(flow.uncredited(), WINDOW);
    assert_eq!(flow.painted(), 2);
    assert_eq!(flow.uncredited(), WINDOW);
}

/// The paint after a drop has no history; the client gets that once it has taken everything, and once only.
#[test]
fn the_history_follows_a_recovery_once_the_client_has_caught_up() {
    let mut flow = live();
    assert_eq!(flow.output(&vec![0; WINDOW]), WINDOW);
    assert_eq!(flow.output(&vec![0; LIVE_BACKLOG_MAX + 1]), 0);
    let recovery = flow.painted();
    assert!(flow.paint_written(recovery).is_empty());
    assert_eq!(flow.phase(), Phase::Live);
    assert!(flow.credit(WINDOW as u32 - 5).is_empty());
    assert_eq!(flow.output(b"ab"), 2);
    assert!(flow.credit(5).is_empty());
    assert_eq!(flow.phase(), Phase::Live, "two bytes are on their way");
    assert!(flow.credit(2).is_empty());
    assert_eq!(flow.due_paint(), Some(false));
    let whole = flow.painted();
    assert!(flow.paint_written(whole).is_empty());
    assert_eq!(flow.output(b"c"), 1);
    assert!(flow.credit(1).is_empty());
    assert_eq!(flow.phase(), Phase::Live);
    // Nothing was on its way when the recovery went out: no credit will come.
    let mut flow = Flow::new();
    let first = flow.painted();
    assert_eq!(flow.output(&vec![0; LIVE_BACKLOG_MAX + 1]), 0);
    flow.paint_written(first);
    let recovery = flow.painted();
    flow.paint_written(recovery);
    assert_eq!(flow.due_paint(), Some(false));
}

#[test]
fn an_overflow_during_a_paint_asks_for_a_recovery_once_it_is_written() {
    let mut flow = Flow::new();
    let first = flow.painted();
    assert_eq!(flow.output(&vec![0; LIVE_BACKLOG_MAX]), 0);
    assert_eq!(flow.phase(), Phase::Painting { seq: first });
    assert_eq!(flow.output(b"x"), 0);
    // Never a second paint before the outstanding one is written.
    assert_eq!(flow.phase(), Phase::Painting { seq: first });
    assert_eq!(flow.due_paint(), None);
    assert_eq!(flow.held(), 0);
    assert_eq!(flow.output(b"more"), 0);
    assert_eq!(flow.held(), 4);
    assert!(flow.paint_written(first).is_empty());
    assert_eq!(flow.phase(), Phase::Waiting { recovery: true });
    let second = flow.painted();
    assert_eq!(second, first + 1);
    assert_eq!(flow.held(), 0);
    // The recovery cleared the overflow: what is due now is the history.
    assert!(flow.paint_written(second).is_empty());
    assert_eq!(flow.phase(), Phase::Waiting { recovery: false });
}

#[test]
fn close_follows_the_last_live_byte() {
    let mut flow = live();
    assert_eq!(flow.output(&vec![0; WINDOW + 2]), WINDOW);
    assert!(flow.close(CloseReason::Exited { code: 3 }).is_empty());
    assert!(!flow.is_closed());
    // A second reason never replaces the first.
    assert!(flow.close(CloseReason::Killed).is_empty());
    assert_eq!(
        flow.credit(10),
        vec![Emit::Data(vec![0; 2]), Emit::Close(CloseReason::Exited { code: 3 })]
    );
    assert!(flow.is_closed());
    assert_eq!(flow.output(b"x"), 0);
    assert!(flow.close(CloseReason::Lost).is_empty());
    assert!(flow.credit(10).is_empty());
    assert_eq!(flow.abort(CloseReason::Superseded), None);
}

#[test]
fn close_of_an_idle_live_stream_goes_out_at_once() {
    let mut flow = live();
    assert_eq!(flow.close(CloseReason::Killed), vec![Emit::Close(CloseReason::Killed)]);
    assert_eq!(flow.phase(), Phase::Closed);
}

#[test]
fn an_ended_program_is_painted_without_waiting_then_closed() {
    let mut flow = Flow::new();
    assert!(flow.close(CloseReason::Exited { code: 0 }).is_empty());
    assert!(!flow.waits_for_boundary());
    assert_eq!(flow.due_paint(), Some(false));
    let seq = flow.painted();
    assert_eq!(
        flow.paint_written(seq),
        vec![Emit::Close(CloseReason::Exited { code: 0 })]
    );
    assert!(flow.is_closed());
}

/// A program that ended while its window was behind: the last thing it is sent is the screen with its history,
/// whatever was on its way.
#[test]
fn the_history_comes_before_the_close_of_a_stream_that_fell_behind() {
    let behind = || {
        let mut flow = live();
        assert_eq!(flow.output(&vec![0; WINDOW]), WINDOW);
        assert_eq!(flow.output(&vec![0; LIVE_BACKLOG_MAX + 1]), 0);
        flow
    };
    let end = CloseReason::Exited { code: 0 };
    let ends = |mut flow: Flow| {
        assert_eq!(flow.due_paint(), Some(false));
        let whole = flow.painted();
        assert_eq!(flow.paint_written(whole), vec![Emit::Close(end.clone())]);
        assert!(flow.is_closed());
    };
    // The recovery is still due.
    let mut flow = behind();
    assert_eq!(flow.due_paint(), Some(true));
    assert!(flow.close(end.clone()).is_empty());
    ends(flow);
    // It is on its way, and more came behind it.
    let mut flow = behind();
    let recovery = flow.painted();
    assert_eq!(flow.output(b"ab"), 0);
    assert!(flow.close(end.clone()).is_empty());
    assert_eq!(flow.due_paint(), None, "one paint at a time");
    assert!(flow.paint_written(recovery).is_empty());
    ends(flow);
    // It is written, and the client has yet to take what was sent before.
    let mut flow = behind();
    let recovery = flow.painted();
    assert!(flow.paint_written(recovery).is_empty());
    assert_eq!(flow.phase(), Phase::Live);
    assert!(flow.close(end.clone()).is_empty());
    ends(flow);
}

#[test]
fn abort_and_detach_drop_what_waits() {
    let mut flow = live();
    assert_eq!(flow.output(&vec![0; WINDOW + 9]), WINDOW);
    assert_eq!(
        flow.abort(CloseReason::Superseded),
        Some(Emit::Close(CloseReason::Superseded))
    );
    assert!(flow.is_closed());
    assert_eq!(flow.held(), 0);
    assert!(flow.credit(u32::MAX).is_empty());
    assert!(flow.resized(SIZE).is_empty());

    let mut flow = Flow::new();
    flow.painted();
    flow.output(b"abc");
    flow.detach();
    assert_eq!((flow.phase(), flow.held()), (Phase::Closed, 0));
    assert!(flow.paint_written(1).is_empty());
}

#[test]
fn ended_maps_lost_killed_and_exit_codes() {
    let exit = |code, signal| Exit { code, signal };
    assert_eq!(
        ended(exit(Some(3), None), false, false),
        CloseReason::Exited { code: 3 }
    );
    assert_eq!(
        ended(exit(None, Some(9)), false, false),
        CloseReason::Exited { code: 137 }
    );
    assert_eq!(ended(exit(None, None), false, false), CloseReason::Exited { code: -1 });
    assert_eq!(ended(exit(Some(0), None), false, true), CloseReason::Killed);
    assert_eq!(ended(exit(Some(0), None), true, true), CloseReason::Lost);
    assert_eq!(ended(exit(None, Some(9)), true, false), CloseReason::Lost);
}

/// A clear waits behind a paint while credit for what came before arrives: it is still one that a resize may meet.
#[test]
fn a_clear_behind_a_paint_is_not_over_with_earlier_credit() {
    let mut flow = live();
    flow.output(b"first");
    flow.cleared();
    assert!(flow.resized(SIZE).is_empty());
    let paint = flow.painted();
    assert_eq!(flow.output(b"second"), 0);
    flow.cleared();
    flow.credit(5);
    flow.paint_written(paint);
    assert!(flow.resized(SIZE).is_empty());
    assert_eq!(flow.phase(), Phase::Waiting { recovery: false });
}

/// Cleared and resized while a paint is on its way: what it shows would be cleared in a window of another size.
#[test]
fn a_clear_and_a_resize_behind_a_paint_are_followed_by_another() {
    let mut flow = Flow::new();
    let paint = flow.painted();
    flow.output(b"clear");
    flow.cleared();
    assert!(flow.resized(SIZE).is_empty());
    flow.output(b"more");
    assert!(flow.paint_written(paint).is_empty());
    assert!(flow.due_paint().is_some());
    // That covers all of it.
    let paint = flow.painted();
    assert!(flow.paint_written(paint).is_empty());
    assert_eq!(flow.held(), 0);
}
