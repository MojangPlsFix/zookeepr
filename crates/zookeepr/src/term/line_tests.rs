use super::*;

/// The line after the inputs, each one `DATA` frame.
fn after(inputs: &[&str]) -> Line {
    let mut line = Line::default();
    for (now, input) in (1..).zip(inputs) {
        let typed = line.read(input.as_bytes());
        line.take(typed, now, None);
    }
    line
}

/// Any key begins a line, and none ends it: which keys empty an input nobody can say for every program and state.
#[test]
fn any_key_begins_a_line_and_none_ends_it() {
    for key in [
        "a",
        "é",
        " ",
        "\r",
        "\n",
        "\t",
        "\x7f",
        "\x03",
        "\x15",
        "\x0f",
        "\x1b",
        "\x1b[A",
        "\x1bOB",
        "\x1b[Z",
        "\x1bp",
        "\x1b[13u",
        "\x1b[99;5u",
        "\x1b[27;5;117~",
        "\x1b[200~a\r\x1b[201~",
        "\x1b[65;30;97;1;0;1_",
    ] {
        assert!(after(&[key]).begun(), "{key:?}");
        assert!(after(&["half", key]).begun(), "{key:?}");
    }
}

/// Reports of the mouse, the focus and the terminal, releases and modifiers by themselves are no keys.
#[test]
fn what_the_terminal_says_is_no_typing() {
    for report in [
        "\x1b[<0;10;5M",
        "\x1b[<0;10;5m",
        "\x1b[M !!",
        "\x1b[32;10;5M",
        "\x1b[I",
        "\x1b[O",
        "\x1b[12;40R",
        "\x1b[?62;22c",
        "\x1b[?5u",
        "\x1b[?2026;2$y",
        "\x1b[0n",
        "\x1b[8;30;100t",
        "\x1b]11;rgb:0000/0000/0000\x07",
        "\x1b]11;rgb:0000/0000/0000\x1b\\",
        "\x1bP1+r\x1b\\",
        "\x1b_Gi=1;OK\x1b\\",
        // An Esc in it that ends nothing.
        "\x1bPa\x1bb\x1b\\",
        "\x1b[97;1:3u",
        "\x1b[57441;2u",
        "\x1b[65;30;97;0;0;1_",
        "\x1b[16;42;0;1;16;1_",
    ] {
        let line = after(&[report]);
        assert!(!line.begun() && !line.read(report.as_bytes()).any(), "{report:?}");
        // What follows it in the same input is read.
        assert!(after(&[&format!("{report}a")]).unseen(), "{report:?}");
    }
}

/// Text the program has not shown it may not have read, and a line is not over before it has.
#[test]
fn typed_text_is_unseen_until_the_screen_shows_something() {
    let texts = [
        "a",
        "\\",
        "\x1b[97u",
        "\x1b[97;2u",
        "\x1b[57400u",
        "\x1b[27;2;65~",
        "\x1b[200~\r\x1b[201~",
        "\x1b[65;30;97;1;0;1_",
        // AltGr is Ctrl and Alt.
        "\x1b[81;16;64;1;9;1_",
    ];
    for text in texts {
        let mut line = after(&[text]);
        assert!(line.unseen(), "{text:?}");
        for nothing in [Look::Empty, Look::Hint] {
            line.shows(nothing);
            assert!(line.unseen(), "{text:?}: an empty input has not shown it");
        }
        line.shows(Look::Text);
        line.shows(Look::Empty);
        assert!(!line.unseen(), "{text:?}");
        let typed = line.read(text.as_bytes());
        line.take(typed, 9, None);
        assert!(line.unseen(), "{text:?}: again");
    }
    for other in [
        "\r",
        "\x1b[A",
        "\x03",
        "\x1b[99;5u",
        "\x1b[118;3u",
        "\x1b[57417u",
        "\x1b[127u",
        "\x1b[9u",
        "\x1b[67;46;3;1;8;1_",
        "\x1b[86;47;118;1;2;1_",
        "\x1b[8;14;127;1;0;1_",
    ] {
        assert!(!after(&[other]).unseen(), "{other:?}");
    }
}

#[test]
fn enter_is_known_in_every_encoding_and_a_modified_one_is_none() {
    for enter in [
        "\r",
        "\x1bOM",
        "\x1b[13u",
        "\x1b[57414u",
        "\x1b[27;1;13~",
        "\x1b[13;28;13;1;0;1_",
    ] {
        assert_eq!(Line::default().read(enter.as_bytes()).sent, Some(false), "{enter:?}");
        assert_eq!(after(&["a"]).read(enter.as_bytes()).sent, Some(true), "{enter:?}");
        let line = after(&["a", enter]);
        assert!(line.entered(2, 0) && !line.typed(), "{enter:?}");
        assert!(line.entered(12, 10) && !line.entered(13, 10), "{enter:?}");
        assert!(!after(&["a", enter, "b"]).entered(3, 10), "{enter:?}: a key after it");
    }
    for other in [
        "\x1b[13;2u",
        "\x1b\r",
        "\n",
        "\x1b[27;2;13~",
        "\x1b[13;28;13;1;16;1_",
        "\x1b[13;28;13;1;8;1_",
        "\x1b[200~\x1bx\r",
        "\x1b[200~a text of some length\r",
        "\x1b[200~\r\x1b[201~",
    ] {
        assert_eq!(Line::default().read(other.as_bytes()).sent, None, "{other:?}");
    }
    // Two in one input: the first sent something, the second nothing.
    assert_eq!(Line::default().read(b"ls\r\r").sent, Some(true));
}

/// Only the bare byte leaves a shell waiting for the rest of a key.
#[test]
fn a_bare_esc_is_remembered_until_the_next_key() {
    for esc in ["\x1b", "\x1b\x1b", "a\x1b"] {
        assert!(after(&[esc]).escape(), "{esc:?}");
        assert!(!after(&[esc, "a"]).escape(), "{esc:?}");
    }
    for other in ["\x1b[27u", "\x1b[A", "\x1bb"] {
        assert!(!after(&[other]).escape(), "{other:?}");
    }
}

#[test]
fn a_paste_may_come_in_pieces() {
    let line = after(&["\x1b[200~one\r", "two\x1b[20", "1~"]);
    assert_eq!(line.read(b"\r").sent, Some(true), "the paste is over");
    assert_eq!(after(&["\x1b[200~one"]).read(b"\r").sent, None, "it is not");
    // An Esc in it begins no end marker of its own.
    assert_eq!(after(&["\x1b[200~\x1b\x1b[201~"]).read(b"\r").sent, Some(true));
    let mut line = after(&["\x1b[200~one"]);
    line.clear();
    assert_eq!(line.read(b"\r").sent, None, "a line that is over ends no paste");
}

/// What a line is over with leaves nothing of it.
#[test]
fn a_line_that_is_over_is_empty() {
    let mut line = after(&["half", "\r"]);
    line.clear();
    assert_eq!(line, Line::default());
    line.text();
    assert!(line.begun() && line.unseen() && line.typed());
}

/// The shell says that a command starts some time after the Enter: what was typed or pasted behind it is no part of it.
#[test]
fn a_command_takes_only_what_enter_sent() {
    let mut line = after(&["ls\r"]);
    line.sent();
    assert!(!line.begun());
    for (keys, unread) in [
        (&["ls\r", "next"][..], true),
        (&["one\rtwo"], true),
        (&["ls\r", "next", "\x1b[D"], true),
        // No text: nothing of it will ever show.
        (&["ls\r", "\x1b[A"], false),
        (&["ls\r\x1b[A"], false),
    ] {
        let mut line = after(keys);
        line.shows(Look::Text);
        line.sent();
        // The command writes, and draws whatever it likes.
        line.answered(9, false);
        line.shows(Look::Unknown);
        assert_eq!((line.begun(), line.read_at().is_none()), (true, unread), "{keys:?}");
        line.shows(Look::Text);
        assert_eq!(line.read_at(), Some(0), "{keys:?}");
    }
}

/// At its next prompt a shell that answers another key has read what was typed ahead too.
#[test]
fn a_key_at_the_next_prompt_asks_for_an_answer_of_its_own() {
    let mut line = after(&["ls\r", "half"]);
    line.sent();
    line.answered(9, false);
    line.at_prompt(false);
    line.answered(9, true);
    assert_eq!(
        line.read_at(),
        None,
        "neither the command nor the prompt behind it says so"
    );
    line.at_prompt(true);
    assert_eq!(line.read_at(), None);
    line.answered(20, true);
    assert_eq!(line.read_at(), Some(20 + DRAWN_MS));
    line.at_prompt(true);
    assert_eq!(line.read_at(), Some(20 + DRAWN_MS), "a key that changes nothing");
}

/// A program that wrote behind his last key has read it, though it never showed it.
#[test]
fn an_answer_says_that_the_keys_were_read() {
    let mut line = after(&["half", "\x03"]);
    assert_eq!(line.read_at(), None);
    line.answered(20, false);
    line.answered(30, false);
    assert_eq!(line.read_at(), Some(20 + DRAWN_MS), "it may draw them a moment later");
    assert!(line.unseen(), "it may be a password");
    line.take(line.read(b"\x7f"), 40, None);
    assert!(line.read_at().is_some() && !line.answered_enter());
    for next in [&b"x"[..], b"\r"] {
        line.take(line.read(next), 40, None);
        assert_eq!(line.read_at(), None, "{next:?} is to be answered anew");
        line.answered(50, false);
        assert_eq!((line.read_at().is_some(), line.answered_enter()), (true, next == b"\r"));
    }
    // A line that another core left was not typed to this one.
    for (look, unread) in [
        (Look::Empty, true),
        (Look::Hint, true),
        (Look::Text, false),
        (Look::Unknown, false),
    ] {
        let mut line = Line::default();
        line.restored(look);
        line.answered(9, false);
        assert!(line.begun());
        assert_eq!(line.read_at().is_none(), unread, "{look:?}");
    }
}

#[test]
fn malformed_sequences_never_panic() {
    for bytes in [
        &b"\x1b"[..],
        b"\x1b[",
        b"\x1b[;;;;_",
        b"\x1b[99999999999999999999u",
        b"\x1b[M",
        b"\x1b[M ",
        b"\x1b]no end",
        b"\x1bO",
        b"\xff\xfe\x80",
        b"\x1b[200",
        b"\x1b[27;;~",
    ] {
        let typed = Line::default().read(bytes);
        Line::default().take(typed, 0, None);
    }
}
