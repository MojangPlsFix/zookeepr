use super::*;

/// The line after the inputs, each one `DATA` frame, and whether it is unfinished.
fn unfinished(inputs: &[&str]) -> bool {
    let mut line = Line::default();
    for input in inputs {
        line.typed(input.as_bytes());
    }
    line.unfinished()
}

#[test]
fn enter_ctrl_c_and_ctrl_u_end_the_line() {
    assert!(unfinished(&["h", "i"]));
    for end in [
        "\r",
        "\x03",
        "\x15",
        "\x1bOM",
        "\x1b[13u",
        "\x1b[99;5u",
        "\x1b[27;5;117~",
    ] {
        assert!(!unfinished(&["h", "i", end]), "{end:?}");
    }
    // A new line inside an agent's composer sends nothing: Shift+Enter, Alt+Enter, Ctrl+J.
    for newline in ["\x1b[13;2u", "\x1b\r", "\n", "\x1b[27;2;13~"] {
        assert!(unfinished(&["h", newline]), "{newline:?}");
    }
    assert!(Line::default().typed(b"echo\r"), "Enter is reported");
    assert!(!Line::default().typed(b"echo\x03"));
}

#[test]
fn backspace_empties_only_a_line_whose_characters_are_all_known() {
    assert!(!unfinished(&["a", "é", "\x7f", "\x7f"]), "é is one character");
    assert!(unfinished(&["a", "b", "\x7f"]));
    // The cursor left the end: what backspace removes is unknown.
    assert!(unfinished(&["a", "\x1b[D", "\x7f"]));
    // History recall puts text there that was never typed, also on an empty line.
    for recall in ["\x1b[A", "\x1bOA", "\x10", "\x12", "\x1b[1;1:1A"] {
        assert!(unfinished(&[recall]), "{recall:?}");
        assert!(unfinished(&[recall, "\x7f"]), "{recall:?}");
        assert!(!unfinished(&[recall, "\r"]), "{recall:?}");
    }
    // Moving towards the start of an empty line leaves it empty.
    assert!(!unfinished(&["\x1b[D", "\x1b[H", "\x01"]));
}

#[test]
fn escape_twice_clears_and_once_does_not() {
    assert!(unfinished(&["a", "\x1b"]));
    assert!(!unfinished(&["a", "\x1b", "\x1b"]));
    assert!(!unfinished(&["a", "\x1b\x1b"]));
    assert!(unfinished(&["a", "\x1b", "b", "\x1b"]));
    // A release between the two presses (kitty) changes nothing.
    assert!(!unfinished(&["a", "\x1b[27u", "\x1b[27;1:3u", "\x1b[27u"]));
}

#[test]
fn reports_and_answers_are_no_typing() {
    for report in [
        "\x1b[I",
        "\x1b[O",
        "\x1b[<0;10;5M",
        "\x1b[<64;1;1m",
        "\x1b[M #!",
        "\x1b[32;10;5M",
        "\x1b[12;40R",
        "\x1b[?62;22c",
        "\x1b[?2004;1$y",
        "\x1bP>|term 1\x1b\\",
        "\x1b]11;rgb:0000/0000/0000\x07",
        "\x1b_Gi=1;OK\x1b\\",
        "\x1b[57441;2u",
    ] {
        assert!(!unfinished(&[report]), "{report:?}");
        assert!(unfinished(&["a", report]), "{report:?}");
    }
}

#[test]
fn a_paste_is_text_whatever_is_in_it() {
    assert!(
        unfinished(&["\x1b[200~one\rtwo\x03\r\x1b[201~"]),
        "no Enter inside a paste"
    );
    assert!(!unfinished(&["\x1b[200~one\x1b[201~", "\r"]));
    // Cut anywhere, the end marker is still found.
    assert!(!unfinished(&["\x1b[200~x\x1b[2", "01~", "\r"]));
    // What it held is counted: backspaces take it out again.
    assert!(!unfinished(&["\x1b[200~ab\x1b[201~", "\x7f", "\x7f"]));
    // Without bracketed paste every line but the last was sent.
    assert!(!unfinished(&["one\rtwo\r"]));
    assert!(unfinished(&["one\rtwo"]));
}

#[test]
fn kitty_keys_and_composed_text() {
    assert!(unfinished(&["\x1b[97u"]), "a");
    assert!(unfinished(&["\x1b[97;2;65u"]), "A with its text");
    assert!(!unfinished(&["\x1b[97;1:3u"]), "only its release");
    assert!(!unfinished(&["\x1b[97u", "\x1b[127u"]));
    assert!(!unfinished(&["\x1b[97;5:3u", "\x1b[13;1:3u"]));
    assert!(unfinished(&["日本語"]), "what an IME commits");
}

#[test]
fn win32_records() {
    // `a` down and up, then Enter down and up.
    let a = ["\x1b[65;30;97;1;0;1_", "\x1b[65;30;97;0;0;1_"];
    assert!(unfinished(&a));
    assert!(!unfinished(&[
        a[0],
        a[1],
        "\x1b[13;28;13;1;0;1_",
        "\x1b[13;28;13;0;0;1_"
    ]));
    // Shift+Enter is a new line, Ctrl+C throws the line away, Shift alone is nothing.
    assert!(unfinished(&[a[0], "\x1b[13;28;13;1;16;1_"]));
    assert!(!unfinished(&[a[0], "\x1b[67;46;3;1;8;1_"]));
    assert!(!unfinished(&["\x1b[16;42;0;1;16;1_"]));
    // AltGr (right Alt + left Ctrl) types; Alt+F does not.
    assert!(unfinished(&["\x1b[81;16;64;1;9;1_"]));
    assert!(!unfinished(&["\x1b[68;32;100;1;2;1_"]), "Alt+D");
    // Backspace takes the one character back; Up recalls history.
    assert!(!unfinished(&[a[0], "\x1b[8;14;8;1;0;1_"]));
    assert!(unfinished(&["\x1b[38;72;0;1;256;1_"]));
}

/// Down, however it is encoded, leaves an empty line empty; what Up brought back stays in it.
#[test]
fn down_in_an_empty_line_types_nothing() {
    for down in ["\x1b[B", "\x1bOB", "\x0e", "\x1b[1;1B", "\x1b[40;80;0;1;256;1_"] {
        assert!(!unfinished(&[down, down]), "{down:?}");
        assert!(unfinished(&["\x1b[A", down]), "{down:?}");
        assert!(unfinished(&["a", down, "\x7f"]), "{down:?}");
    }
}

/// Completion, an accepted suggestion, history and the like put text into the line that nobody typed: backspaces no
/// longer say when it is empty, and on an empty line it may not be.
#[test]
fn keys_that_can_put_text_there_leave_the_line_unfinished() {
    let keys = [
        "\t",
        "\x1b[C",
        "\x1bOC",
        "\x1b[F",
        "\x1bOF",
        "\x1b[4~",
        "\x1b[1;5C",
        "\x1b[5~",
        "\x05",
        "\x06",
        "\x0f",
        "\x12",
        "\x13",
        "\x16",
        "\x18",
        "\x19",
        "\x1f",
        "\x1bf",
        "\x1b.",
        "\x1b3",
        "\x1b<",
        "\x1bq",
        "\x1b\t",
        "\x1b[9u",
        "\x1b[101;5u",
        "\x1b[102;3u",
        "\x1b[9;15;9;1;0;1_",
        "\x1b[39;77;0;1;256;1_",
        "\x1b[35;79;0;1;256;1_",
        "\x1b[70;33;102;1;2;1_",
    ];
    for key in keys {
        assert!(unfinished(&[key]), "{key:?} on an empty line");
        assert!(unfinished(&["a", "b", key, "\x7f", "\x7f", "\x7f"]), "{key:?}");
        assert!(!unfinished(&["a", key, "\r"]), "{key:?} and Enter");
    }
    // Shift+Tab, Alt+Backspace and Alt+D put nothing there.
    for key in ["\x1b[Z", "\x1b\x7f", "\x1bd"] {
        assert!(!unfinished(&[key]), "{key:?}");
    }
}

#[test]
fn enter_behind_a_backslash_goes_on_with_the_line() {
    for typed in [
        ["a \\", "\r"],
        ["\x1b[92u", "\x1b[13u"],
        ["\x1b[220;43;92;1;0;1_", "\x1b[13;28;13;1;0;1_"],
    ] {
        assert!(unfinished(&typed), "{typed:?}");
    }
    assert!(!unfinished(&["a\\b", "\r"]), "a backslash in the middle");
    assert!(!unfinished(&["\\", "\r", "x", "\r"]), "the next Enter sends");
}
