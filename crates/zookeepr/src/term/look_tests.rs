use super::*;

/// The screen a program drew with `bytes`.
fn around(bytes: &str) -> Around {
    let mut vt = Terminal::new(40, 8, zookeepr_vt::Hooks::new()).unwrap();
    vt.write(bytes.as_bytes());
    Around::of(&vt, None).unwrap()
}

/// A line that began at a prompt is over where the same prompt stands with nothing behind it, wherever that is.
#[test]
fn the_same_prompt_again_is_an_empty_input() {
    let place = Place::of(around("me@host:~$ ")).unwrap();
    for (bytes, look) in [
        ("out\r\n\r\nme@host:~$ ", Look::Empty),
        ("me@host:~$ ls", Look::Text),
        // The cursor at the start of what stands there.
        ("me@host:~$ ls\x1b[2D", Look::Unknown),
        ("me@host:~$ for\r\n> ", Look::Unknown),
        ("me@host:/tmp$ ", Look::Unknown),
        ("me@host:~$ ls\r\n", Look::Unknown),
    ] {
        assert_eq!(place.look(&around(bytes)), look, "{bytes:?}");
    }
    // A right prompt, or a hint, belongs to the place.
    let hinted = Place::of(around("> \x1b7   [main]\x1b8")).unwrap();
    assert_eq!(hinted.look(&around("> \x1b7   [main]\x1b8")), Look::Empty);
    assert_eq!(hinted.look(&around("> \x1b7   [else]\x1b8")), Look::Unknown);
    assert_eq!(Place::of(around("  ")), None, "nothing to know it by");
}

/// A prompt on the right that says the time or the last code is another one at the next prompt.
#[test]
fn a_prompt_on_the_right_may_change() {
    let right = |bytes: &str, column: u16| around(&format!("{bytes}\x1b7\x1b[{column}G12:0{}\x1b8", column % 10));
    let place = Place::of(right("> ", 36)).unwrap();
    assert_eq!(place.look(&right("> ", 35)), Look::Empty);
    assert_eq!(place.look(&right("> ", 30)), Look::Unknown, "not at the edge");
    assert_eq!(
        place.look(&right("> half\x1b[4D", 35)),
        Look::Unknown,
        "his text, the cursor before it"
    );
    let below = right("> ", 35);
    let wrapped = Around {
        below: vec!["more".to_owned()],
        ..below
    };
    assert_eq!(place.look(&wrapped), Look::Unknown, "a long line that goes on below");
}

#[test]
fn the_rows_around_the_cursor_are_read_nearest_first() {
    let read = around("1\r\n2\r\n3\r\n4\r\n5\r\n6 a\x1b[2mdim\x1b[0m \r\n7\x1b[6;3H");
    assert_eq!(read.above, ["5", "4", "3", "2"]);
    assert_eq!(read.below, ["7", ""]);
    assert_eq!(read.before, "6 ");
    let rest: Vec<(&str, bool)> = read.rest.iter().map(|cell| (cell.text.as_str(), cell.faint)).collect();
    assert_eq!(rest, [("a", false), ("d", true), ("i", true), ("m", true)]);
    assert!(read.hint_or_nothing(), "the cursor's own cell may be drawn otherwise");
    assert!(!around("a\x1b[D").hint_or_nothing(), "one letter is no hint");
    assert!(!around("ab\x1b[2D").hint_or_nothing());
    // A wide character is not followed by a blank of its own.
    assert_eq!(around("日本").before, "日本");
}

#[test]
fn a_frame_has_a_line_above_and_below() {
    let below = |row: &str| around(&format!("──\r\n> \r\n{row}\x1b[2;3H"));
    assert!(below("──").ruled());
    assert!(!below("more").ruled(), "the first of two rows of text");
    assert_eq!(around("1\r\n2\r\n3\x1b[1;1H").below, ["2", "3", "", ""], "at the top");
}
