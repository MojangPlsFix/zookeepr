use super::*;

/// The line after the inputs, each one `DATA` frame, and whether it is unfinished.
fn unfinished(inputs: &[&str]) -> bool {
    unfinished_in(Composer::SHELL, inputs)
}

fn unfinished_in(composer: Composer, inputs: &[&str]) -> bool {
    let mut line = Line::default();
    for input in inputs {
        line.typed(input.as_bytes(), composer);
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
    assert_eq!(Line::default().typed(b"echo\r", Composer::SHELL), Some(true));
    assert_eq!(
        Line::default().typed(b"\r", Composer::SHELL),
        Some(false),
        "nothing was in it"
    );
    assert_eq!(Line::default().typed(b"echo\x03", Composer::SHELL), None);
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
    assert!(unfinished_in(Composer::agent(false, false), &["a", "\x1b"]));
    assert!(!unfinished_in(Composer::agent(false, false), &["a", "\x1b", "\x1b"]));
    assert!(!unfinished_in(Composer::agent(false, false), &["a", "\x1b\x1b"]));
    assert!(unfinished_in(
        Composer::agent(false, false),
        &["a", "\x1b", "b", "\x1b"]
    ));
    // A release between the two presses (kitty) changes nothing.
    assert!(!unfinished_in(
        Composer::agent(false, false),
        &["a", "\x1b[27u", "\x1b[27;1:3u", "\x1b[27u"]
    ));
    // In a shell the text stays on the line.
    assert!(unfinished(&["a", "\x1b", "\x1b"]));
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

/// Whether a key on an empty line leaves it unfinished, for a shell and each agent's composer: it does only where it
/// can put text there.
#[test]
fn what_a_key_does_to_an_empty_line_depends_on_what_reads_it() {
    let composers = [
        None,
        Some("claude"),
        Some("codex"),
        Some("omp"),
        Some("pi"),
        Some("opencode"),
    ]
    .map(Composer::of);
    let (none, all) = ([false; 6], [true; 6]);
    let shell = [true, false, false, false, false, false];
    let tab = [true, true, false, true, true, false];
    let right = [false, true, false, false, false, false];
    let table: [(&[&str], [bool; 6]); 6] = [
        // Up, Ctrl+P, Ctrl+R, Ctrl+S, Ctrl+V, Ctrl+Y, Ctrl+_, Alt+V, Alt+Up.
        (
            &[
                "\x1b[A",
                "\x1bOA",
                "\x10",
                "\x12",
                "\x13",
                "\x16",
                "\x19",
                "\x1f",
                "\x1bv",
                "\x1b[1;3A",
                "\x1b[118;3u",
            ],
            all,
        ),
        // Tab.
        (&["\t", "\x1b[9u", "\x1b[9;15;9;1;0;1_"], tab),
        // Right.
        (&["\x1b[C", "\x1bOC", "\x1b[1;5C", "\x1b[39;77;0;1;256;1_"], right),
        // Ctrl+O, Ctrl+X, Page Up and Alt with a letter or a sign.
        (
            &[
                "\x0f",
                "\x18",
                "\x1b[5~",
                "\x1bp",
                "\x1bf",
                "\x1b.",
                "\x1b3",
                "\x1b<",
                "\x1b[111;5u",
                "\x1b[102;3u",
                "\x1b[33;73;0;1;256;1_",
                "\x1b[70;33;102;1;2;1_",
                "\x1b[79;24;15;1;8;1_",
            ],
            shell,
        ),
        // End, Ctrl+E, Ctrl+F, Down, Page Down.
        (
            &[
                "\x1b[F",
                "\x1bOF",
                "\x1b[4~",
                "\x05",
                "\x06",
                "\x1b[B",
                "\x1b[6~",
                "\x1b[101;5u",
                "\x1b[35;79;0;1;256;1_",
            ],
            none,
        ),
        // Shift+Tab, Alt+Backspace, Alt+D.
        (&["\x1b[Z", "\x1b\x7f", "\x1bd"], none),
    ];
    for (keys, fills) in table {
        for key in keys {
            for (composer, fills) in composers.into_iter().zip(fills) {
                assert_eq!(
                    unfinished_in(composer, &[key]),
                    fills,
                    "{key:?} on an empty line of {composer:?}"
                );
                // Looked at and left: typed and erased behind the key, it is empty as it was.
                assert_eq!(
                    unfinished_in(composer, &[key, "a", "\x7f"]),
                    fills,
                    "{key:?}, then erased, {composer:?}"
                );
                assert!(
                    !unfinished_in(composer, &["a", key, "\r"]),
                    "{key:?} and Enter, {composer:?}"
                );
            }
        }
    }
    // With text in the line, a key that can add to it leaves backspaces saying nothing about it, everywhere.
    for key in [
        "\t", "\x1b[C", "\x1b[F", "\x05", "\x0f", "\x1b[5~", "\x1bf", "\x1b.", "\x12",
    ] {
        for composer in composers {
            let typed = ["a", "b", key, "\x7f", "\x7f", "\x7f"];
            assert!(unfinished_in(composer, &typed), "{key:?}, {composer:?}");
        }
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

/// At a shell's marked prompt Enter may only continue the line: it stays his until a command starts.
#[test]
fn enter_at_a_marked_prompt_ends_no_line() {
    let marked = Composer {
        keeps: true,
        ..Composer::SHELL
    };
    let mut line = Line::default();
    assert_eq!(line.typed(b"echo \"", marked), None);
    assert_eq!(line.typed(b"\r", marked), Some(true));
    assert!(line.unfinished());
    line.typed(b"\x03", marked);
    assert!(!line.unfinished());
}

/// Ctrl+U takes one line of an input that holds several.
#[test]
fn ctrl_u_leaves_an_input_of_several_lines_unfinished() {
    let agent = Composer::agent(false, false);
    for newline in [
        "\x1b\r",
        "\n",
        "\x1b[13;2u",
        "\x1b[27;2;13~",
        "\x1b[200~one\ntwo\x1b[201~",
    ] {
        assert!(unfinished_in(agent, &["a", newline, "b", "\x15"]), "{newline:?}");
        assert!(
            !unfinished_in(agent, &["a", newline, "b", "\x03"]),
            "{newline:?} Ctrl+C"
        );
        assert!(
            !unfinished_in(agent, &["a", newline, "b", "\r", "c", "\x15"]),
            "{newline:?} sent"
        );
    }
    assert!(!unfinished_in(agent, &["a", "\x15"]));
}
