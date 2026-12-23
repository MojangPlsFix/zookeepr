use proptest::prelude::*;

use super::*;

const EXIT: ExitMsg = ExitMsg {
    code: Some(3),
    signal: None,
};

/// The frames in `bytes`: the output they carry, and the end when it was told (always last).
fn read(mut bytes: &[u8]) -> (Vec<u8>, Option<ExitMsg>) {
    let mut output = Vec::new();
    while let Some(frame) = proto::read(&mut bytes).expect("whole frames") {
        assert_eq!(frame.id, 7);
        if frame.kind == proto::EXITED {
            assert!(bytes.is_empty(), "something came after the end");
            return (output, Some(frame.parse().expect("json")));
        }
        assert_eq!(frame.kind, proto::OUTPUT);
        output.extend(frame.payload);
    }
    (output, None)
}

fn turn(lane: &mut Lane) -> (Vec<u8>, Option<ExitMsg>, bool) {
    let mut out = Vec::new();
    let again = lane.turn(7, false, &mut out);
    let (output, end) = read(&out);
    (output, end, again)
}

#[test]
fn who_had_nothing_to_send_goes_first_and_only_once_in_a_round() {
    let mut turns = Turns::default();
    turns.add("flood");
    turns.add("flood 2");
    assert_eq!(turns.next(), Some(("flood", true)));
    turns.again("flood");
    assert_eq!(turns.next(), Some(("flood 2", true)));
    turns.again("flood 2");
    turns.add("shell");
    assert_eq!(turns.next(), Some(("shell", true)), "before the whole round");
    turns.again("shell");
    for who in ["flood", "flood 2", "shell"] {
        assert_eq!(turns.next(), Some((who, false)));
    }
    assert_eq!(turns.next(), None);
    turns.add("a");
    turns.again("b");
    turns.clear();
    assert_eq!(turns.next(), None);
}

/// A flood that is sent as fast as it comes would else be new all the time and stop the round.
#[test]
fn a_lane_keeps_its_place_after_a_new_turn_until_the_round_finds_nothing() {
    let mut lane = Lane::new(true, None);
    let mut out = Vec::new();
    assert!(lane.push(b"a"));
    assert!(lane.turn(7, true, &mut out), "it joins the round with nothing left");
    assert!(!lane.push(b"b"), "so what comes next waits there");
    assert!(!lane.turn(7, false, &mut out));
    assert_eq!(read(&out).0, b"ab");
    assert!(lane.push(b"c"), "new again");
    assert!(lane.turn(7, true, &mut out) && !lane.turn(7, false, &mut out));
    assert!(lane.push(b"d"));
}

#[test]
fn a_lane_is_queued_once_until_its_output_is_sent() {
    let mut lane = Lane::new(true, None);
    assert!(lane.push(b"ab"));
    assert!(!lane.push(b"c"), "queued already");
    assert_eq!(turn(&mut lane), (b"abc".to_vec(), None, false));
    assert!(lane.push(b"d"), "queued again after its turn");
    assert_eq!(turn(&mut lane), (b"d".to_vec(), None, false));
}

#[test]
fn a_flood_gives_way_after_each_turn() {
    let mut lane = Lane::new(true, None);
    lane.push(&vec![b'x'; TURN_BYTES + 5]);
    let (output, _, again) = turn(&mut lane);
    assert_eq!((output.len(), again), (TURN_BYTES, true));
    assert!(!lane.push(b"y"), "it keeps its place");
    assert_eq!(turn(&mut lane), (b"xxxxxy".to_vec(), None, false));
    // A turn that sends all to the byte asks for no empty one.
    lane.push(&vec![b'x'; TURN_BYTES]);
    assert!(!turn(&mut lane).2);
}

#[test]
fn a_reader_waits_past_the_limit_until_half_is_sent() {
    let mut lane = Lane::new(true, None);
    lane.push(&vec![0; UNSENT_MAX]);
    assert!(!lane.full());
    lane.push(&[0]);
    assert!(lane.full());
    let mut sent = 0;
    while !lane.roomy() {
        sent += turn(&mut lane).0.len();
    }
    assert!(sent > UNSENT_MAX / 2 && sent <= UNSENT_MAX / 2 + TURN_BYTES);
    assert!(!lane.full());
}

#[test]
fn an_end_follows_the_last_output_and_closes_the_lane() {
    let mut lane = Lane::new(true, None);
    lane.push(&vec![b'x'; TURN_BYTES + 1]);
    assert!(!lane.end(EXIT), "queued already");
    let (output, end, again) = turn(&mut lane);
    assert_eq!((output.len(), end, again), (TURN_BYTES, None, true));
    assert_eq!(turn(&mut lane), (b"x".to_vec(), Some(EXIT), false));
    // What a program left behind prints is kept, never sent.
    assert!(!lane.push(b"late"));
    assert_eq!(turn(&mut lane), (Vec::new(), None, false));
    // An end without output before it is heard too.
    let mut quiet = Lane::new(true, None);
    assert!(quiet.end(EXIT));
    assert_eq!(turn(&mut quiet), (Vec::new(), Some(EXIT), false));
}

#[test]
fn without_a_controller_output_is_kept_and_never_waits() {
    let mut lane = Lane::new(false, None);
    assert!(!lane.push(&vec![b'x'; UNSENT_MAX + 1]));
    assert!(!lane.full() && lane.roomy());
    assert!(!lane.end(EXIT));
    assert_eq!(turn(&mut lane), (Vec::new(), None, false));
    let (start, tail) = lane.open(false, None);
    assert_eq!((start, tail.len()), (0, UNSENT_MAX + 1));
    assert_eq!(turn(&mut lane), (Vec::new(), None, false), "no end from before");
    assert!(lane.push(b"y"));
    assert_eq!(turn(&mut lane), (b"y".to_vec(), None, false));
}

#[test]
fn a_new_controller_starts_after_the_tail_it_gets() {
    let mut lane = Lane::new(true, None);
    lane.push(&vec![b'a'; TURN_BYTES + 3]);
    turn(&mut lane);
    // The rest never reached the controller before: it is in the tail.
    assert_eq!(lane.open(false, None).1.len(), TURN_BYTES + 3);
    assert!(lane.push(b"b"), "its place in the old queue is gone");
    assert_eq!(turn(&mut lane), (b"b".to_vec(), None, false));
    // One that ended is told in the welcome: nothing more is sent.
    lane.open(true, None);
    assert!(!lane.push(b"c"));
}

#[test]
fn a_lane_without_credit_gets_no_turn_until_some_comes() {
    let window = 2 * TURN_BYTES;
    let mut lane = Lane::new(true, Some(window));
    lane.push(&vec![b'x'; 3 * TURN_BYTES]);
    assert!(turn(&mut lane).2);
    assert!(!turn(&mut lane).2, "the window is full");
    assert!(!lane.push(b"y"));
    assert!(!lane.end(EXIT));
    assert_eq!(turn(&mut lane), (Vec::new(), None, false));
    assert!(lane.credit(1), "it is queued again");
    assert!(!lane.credit(TURN_BYTES), "once");
    let (output, end, again) = turn(&mut lane);
    assert_eq!((output.len(), end, again), (TURN_BYTES, None, true));
    assert_eq!(turn(&mut lane), (b"y".to_vec(), Some(EXIT), false));
    assert!(!lane.credit(window), "nothing left to send");
}

#[test]
fn small_frames_fill_the_window_too() {
    let mut lane = Lane::new(true, Some(3 << 10));
    let mut frames = 0;
    while lane.push(b"x") {
        turn(&mut lane);
        frames += 1;
    }
    assert_eq!(frames, 3);
    // What came meanwhile goes in one, and an end needs no credit.
    assert!(!lane.push(b"y"));
    assert!(lane.credit(proto::cost(1)));
    assert_eq!(turn(&mut lane).0, b"xy");
    assert!(lane.end(EXIT));
    assert_eq!(turn(&mut lane).1, Some(EXIT));
}

#[test]
fn a_seal_and_a_new_controller_need_no_credit() {
    let mut lane = Lane::new(true, Some(1));
    lane.push(&vec![b'x'; 2 * TURN_BYTES]);
    assert!(!turn(&mut lane).2);
    lane.push(b"y");
    let mut rest = Vec::new();
    lane.seal(7, &mut rest);
    assert_eq!(read(&rest).0.len(), TURN_BYTES + 1);
    lane.open(false, Some(1));
    assert!(lane.push(b"z"));
    assert_eq!(turn(&mut lane), (b"z".to_vec(), None, false));
}

#[test]
fn a_seal_gives_the_rest_and_says_where_it_ends() {
    let mut lane = Lane::new(true, None);
    lane.push(&vec![b'x'; 3 * TURN_BYTES]);
    turn(&mut lane);
    lane.end(EXIT);
    let mut rest = Vec::new();
    assert_eq!(lane.seal(7, &mut rest), 3 * TURN_BYTES as u64);
    let (output, end) = read(&rest);
    assert_eq!((output.len(), end), (2 * TURN_BYTES, Some(EXIT)));
    assert!(!lane.push(b"later"));
    assert_eq!(turn(&mut lane), (Vec::new(), None, false));
    let mut nothing = Vec::new();
    assert_eq!(lane.seal(7, &mut nothing), 3 * TURN_BYTES as u64 + 5);
    assert!(nothing.is_empty());
}

#[test]
fn a_closed_lane_forgets_an_end_nobody_took() {
    let mut lane = Lane::new(true, None);
    lane.push(b"x");
    lane.end(EXIT);
    lane.close();
    assert_eq!(turn(&mut lane), (Vec::new(), None, false));
}

/// What happens to a lane; sizes stay within what a PTY reader hands over at once.
#[derive(Clone, Debug)]
enum Op {
    Push(usize),
    Turn,
    Credit(usize),
    Seal,
    Close,
    Open,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (1..=READ_BUFFER).prop_map(Op::Push),
        6 => Just(Op::Turn),
        3 => (1..=READ_BUFFER).prop_map(Op::Credit),
        1 => Just(Op::Seal),
        1 => Just(Op::Close),
        1 => Just(Op::Open),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever the order of output, turns and controllers: what a controller has is the program's output without a gap
    /// or a repeat, and nothing it was not sent is dropped.
    #[test]
    fn a_controller_gets_each_byte_once_and_in_order(ops in prop::collection::vec(op(), 1..200)) {
        let window = Some(5 * TURN_BYTES);
        let mut lane = Lane::new(true, window);
        let mut printed: Vec<u8> = Vec::new();
        // The controller's copy and where it starts, while one is connected.
        let mut core = Some((0usize, Vec::new()));
        for op in ops {
            match op {
                // A reader that waits prints nothing.
                Op::Push(_) if lane.full() => {}
                Op::Push(n) => {
                    let chunk: Vec<u8> = (printed.len()..printed.len() + n).map(|i| (i % 251) as u8).collect();
                    lane.push(&chunk);
                    printed.extend(chunk);
                }
                Op::Turn => {
                    let (output, end, _) = turn(&mut lane);
                    prop_assert!(end.is_none());
                    match &mut core {
                        Some((_, got)) => got.extend(output),
                        None => prop_assert!(output.is_empty()),
                    }
                }
                Op::Credit(n) => {
                    lane.credit(n);
                }
                Op::Seal => {
                    let mut rest = Vec::new();
                    prop_assert_eq!(lane.seal(7, &mut rest), printed.len() as u64);
                    if let Some((start, mut got)) = core.take() {
                        got.extend(read(&rest).0);
                        prop_assert!(got == printed[start..], "sealed short of what was printed");
                    }
                }
                Op::Close => {
                    lane.close();
                    core = None;
                }
                Op::Open => {
                    let (start, tail) = lane.open(false, window);
                    let start = usize::try_from(start).expect("small");
                    prop_assert!(tail == printed[start..]);
                    core = Some((start, tail));
                }
            }
            if let Some((start, got)) = &core {
                prop_assert!(printed[*start..].starts_with(got));
            }
        }
    }
}
