use super::*;

/// The screen a program drew with `bytes`.
fn screen(bytes: &str) -> Terminal {
    let mut vt = Terminal::new(40, 8, zookeepr_vt::Hooks::new()).unwrap();
    vt.write(bytes.as_bytes());
    vt
}

fn place(bytes: &str) -> Option<Place> {
    Place::of(Around::of(&screen(bytes)).unwrap())
}

/// A line that began at a prompt is over where the same prompt stands with nothing behind it, wherever that is.
#[test]
fn the_same_prompt_again_is_an_empty_input() {
    let home = place("me@host:~$ ").unwrap();
    for (bytes, look) in [
        ("out\r\n\r\nme@host:~$ ", Look::Empty),
        ("me@host:~$ ls", Look::Text),
        // The cursor at the start of what stands there.
        ("me@host:~$ ls\x1b[2D", Look::Unknown),
        ("me@host:~$ for\r\n> ", Look::Unknown),
        ("me@host:/tmp$ ", Look::Unknown),
        ("me@host:~$ ls\r\n", Look::Unknown),
    ] {
        assert_eq!(home.look(&Around::of(&screen(bytes)).unwrap()), look, "{bytes:?}");
    }
    // A right prompt, or a hint, belongs to the place.
    let hinted = place("$ \x1b7   [main]\x1b8").unwrap();
    let look = |bytes: &str| hinted.look(&Around::of(&screen(bytes)).unwrap());
    assert_eq!(look("$ \x1b7   [main]\x1b8"), Look::Empty);
    assert_eq!(look("$ \x1b7   [else]\x1b8"), Look::Unknown);
    assert_eq!(place("  "), None, "nothing to know it by");
    assert_eq!(place("> "), None, "the prompt that asks for the rest of a line");
}

/// A prompt on the right that says the time or the last code is another one at the next prompt.
#[test]
fn a_prompt_on_the_right_may_change() {
    let right = |bytes: &str, column: u16| format!("{bytes}\x1b7\x1b[{column}G12:0{}\x1b8", column % 10);
    let place = place(&right("$ ", 36)).unwrap();
    let look = |bytes: &str| place.look(&Around::of(&screen(bytes)).unwrap());
    assert_eq!(look(&right("$ ", 35)), Look::Empty);
    assert_eq!(look(&right("$ ", 30)), Look::Unknown, "not at the edge");
    assert_eq!(
        look(&right("$ half\x1b[4D", 35)),
        Look::Unknown,
        "his text, the cursor before it"
    );
    let below = format!("{}\x1b7\r\nmore\x1b8", right("$ ", 35));
    assert_eq!(look(&below), Look::Unknown, "a long line that goes on below");
}

/// Behind his Enter another directory, or another shell, has another prompt. One that asks for more of the line is none.
#[test]
fn the_next_prompt_may_say_something_else() {
    let next = |before: &str, bytes: &str| {
        let place = place(before);
        next_prompt(&Around::of(&screen(bytes)).unwrap(), place.as_ref())
    };
    for (before, after) in [
        ("me@srv:~$ ", "me@srv:~/sub$ "),
        ("me@srv's password: ", "me@srv:~$ "),
        ("[sudo] password for me: ", "root@host:/home/me# "),
        ("", "host% "),
        ("me@srv ~> ", "me@srv ~/sub> "),
        ("PS C:\\dev> ", "PS C:\\dev\\sub> "),
        ("C:\\dev>", "C:\\dev\\sub>"),
        ("$ ", "$ "),
        ("$ ", "$ \x1b7\x1b[36G12:05\x1b8"),
    ] {
        assert!(next(before, after), "{before:?} {after:?}");
    }
    for (before, after) in [
        ("me@srv:~$ ", "> "),
        ("proj> ", "quote> "),
        ("foo> ", "for> "),
        ("me@a's password: ", "me@b's password: "),
        ("db=# ", "db-# "),
        ("db=# ", "db(# "),
        (">>> ", "... "),
        ("me@srv:~$ ", "Continue? [y/N] "),
        ("me@srv:~$ ", "Password: "),
        ("$ ", " 45% "),
        ("", "host%"),
        ("me@srv:~$ ", "me@srv:~/sub$ ls\x1b[2D"),
        ("me@srv:~$ ", "me@srv:~/sub$"),
        ("", ""),
    ] {
        assert!(!next(before, after), "{before:?} {after:?}");
    }
}

#[test]
fn the_rows_around_the_cursor_are_read_when_asked_for() {
    let vt = screen("1\r\n2\r\n3\r\n4\r\n5\r\n6 a\x1b[2mdim\x1b[0m \r\n7\x1b[6;3H");
    let read = Around::of(&vt).unwrap();
    assert_eq!(
        [1, 5, 6].map(|n| read.above(n)),
        [Some("5".into()), Some("1".into()), None]
    );
    assert_eq!(
        [1, 2, 3].map(|n| read.below(n)),
        [Some("7".into()), Some(String::new()), None]
    );
    assert_eq!(read.before, "6 ");
    let rest: Vec<(&str, bool)> = read.rest.iter().map(|cell| (cell.text.as_str(), cell.faint)).collect();
    assert_eq!(rest, [("a", false), ("d", true), ("i", true), ("m", true)]);
    assert!(read.hint(), "the cursor's own cell may be drawn otherwise");
    let hint = |bytes: &str| Around::of(&screen(bytes)).unwrap().hint();
    assert!(!hint("a\x1b[D"), "one letter is no hint");
    assert!(!hint("ab\x1b[2D"));
    // A wide character is not followed by a blank of its own.
    assert_eq!(Around::of(&screen("日本")).unwrap().before, "日本");
}

#[test]
fn a_frame_has_a_line_above_and_below() {
    let ruled = |rows: &str| {
        let vt = screen(rows);
        let around = Around::of(&vt).unwrap();
        (around.ruled(), around.framed())
    };
    assert_eq!(ruled("──\r\n> \r\n──\x1b[2;3H"), (true, true));
    assert_eq!(
        ruled("──\r\n> one\r\n  two\r\n──\x1b[2;3H"),
        (false, true),
        "two rows of text"
    );
    assert_eq!(ruled("──\r\n> one\r\n  two\x1b[2;3H"), (false, false));
    assert_eq!(ruled("> \r\n──\x1b[1;3H"), (false, false), "at the top");
}

/// A row of a text that goes on is indented as wide as the prompt, or blank; anything else ends the text.
#[test]
fn a_longer_text_is_one_input() {
    let vt = |bytes: &str| screen(bytes);
    let in_input = |bytes: &str| Around::of(&vt(bytes)).unwrap().in_input("› ");
    for text in ["› ", "› one", "› one\r\n\r\n  ", "› \r\n  two", "› one\r\n  two\x1b[2D"] {
        assert!(in_input(text), "{text:?}");
    }
    for other in ["", "  a", "› old\r\n• said\r\n  ", "› one\r\n", "x› "] {
        assert!(!in_input(other), "{other:?}");
    }
    let below = |bytes: &str| Around::of(&vt(bytes)).unwrap().goes_on_below("› ");
    assert!(below("› \r\n\r\n  text\x1b[1;3H"));
    assert!(!below("› \r\n\r\n status\r\n  more\x1b[1;3H"));
    assert!(!below("› "));
}

/// What the real programs ask before they show their composer (`tests/fixtures/questions.json`, each with its version).
#[test]
fn the_first_questions_of_the_real_programs_are_seen() {
    let recorded = include_str!("../../tests/fixtures/questions.json");
    let recorded: std::collections::BTreeMap<String, serde_json::Value> = serde_json::from_str(recorded).unwrap();
    assert!(recorded.len() >= 16);
    let shown = |screen: &str, cols: &serde_json::Value, rows: &serde_json::Value| {
        let size = |n: &serde_json::Value| u16::try_from(n.as_u64().unwrap()).unwrap();
        let mut vt = Terminal::new(size(cols), size(rows), zookeepr_vt::Hooks::new()).unwrap();
        vt.write(screen.as_bytes());
        vt
    };
    for (what, question) in &recorded {
        let vt = shown(
            question["screen"].as_str().unwrap(),
            &question["cols"],
            &question["rows"],
        );
        assert!(asks(&vt), "{what}");
    }
    // Text that has either is none, nor are its rows the other way round.
    for screen in [
        "\u{276f} hello\r\nworking",
        "press enter or esc",
        "\u{276f} hello\r\nworking, esc to interrupt",
        "\u{276f} hello\r\npress enter",
        "enter to select, esc to cancel\r\n\u{276f} hello",
        "> hello\r\nenter to send, esc to stop",
        // Whole words only.
        "\u{276f} hello\r\nthe center of the description",
        "\u{276f} 1. first\r\nand 2. second",
        "press entering to",
        // The user's own text behind the mark says no keys.
        "\u{276f} press enter to continue",
    ] {
        assert!(!asks(&shown(screen, &64.into(), &24.into())), "{screen}");
    }
}
