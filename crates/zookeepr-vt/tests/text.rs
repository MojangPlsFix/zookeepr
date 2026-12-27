//! `read_text`, selection gestures, select-all and viewport scrolling (M1.T4; feeds AC-CLI-24 `terminal read` and
//! AC-PERSIST-23).

mod common;

use zookeepr_vt::text::{Gesture, Pos, Scroll};
use zookeepr_vt::{Hooks, Terminal};

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, Hooks::new()).unwrap()
}

/// `"{prefix} 1\r\n" .. "{prefix} {n}\r\n"`.
fn numbered(prefix: &str, n: usize) -> String {
    (1..=n).map(|i| format!("{prefix} {i}\r\n")).collect()
}

fn lines(prefix: &str, range: std::ops::RangeInclusive<usize>) -> String {
    range.map(|i| format!("{prefix} {i}")).collect::<Vec<_>>().join("\n")
}

#[test]
fn read_text_returns_the_last_n_lines_across_scrollback() {
    let mut t = term(40, 10);
    t.write(numbered("line", 200).as_bytes());
    assert!(t.scrollback_rows().unwrap() > 150);
    assert_eq!(t.read_text(3).unwrap(), lines("line", 198..=200));
    assert_eq!(t.read_text(1).unwrap(), "line 200");
    assert_eq!(t.read_text(60).unwrap(), lines("line", 141..=200));
    assert_eq!(t.read_text(200).unwrap(), lines("line", 1..=200));
    // More than exists: everything, no padding.
    assert_eq!(t.read_text(2000).unwrap(), lines("line", 1..=200));
    assert_eq!(t.read_text(0).unwrap(), "");
}

#[test]
fn read_text_on_a_short_screen_drops_trailing_blank_rows_and_blanks() {
    let mut t = term(40, 10);
    assert_eq!(t.read_text(60).unwrap(), "");
    t.write(b"first   \r\n\r\nthird\x1b[5C");
    // Interior blank lines stay and count; trailing blanks of a line and blank lines at the end go.
    assert_eq!(t.read_text(60).unwrap(), "first\n\nthird");
    assert_eq!(t.read_text(2).unwrap(), "\nthird");
}

#[test]
fn read_text_joins_wrapped_rows_into_one_line() {
    let mut t = term(20, 6);
    let long: String = (0..65).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    t.write(format!("before\r\n{long}\r\nafter\r\n").as_bytes());
    assert_eq!(t.read_text(60).unwrap(), format!("before\n{long}\nafter"));
    // The wrapped line counts once.
    assert_eq!(t.read_text(2).unwrap(), format!("{long}\nafter"));
    assert_eq!(t.read_text(1).unwrap(), "after");
}

#[test]
fn read_text_counts_wrapped_lines_once_even_when_in_scrollback() {
    // Every logical line wraps onto 5 rows of 10 columns; 3 lines are 15 rows, more than the first window.
    let mut t = term(10, 4);
    let line = |i: usize| format!("{i:03}{}", "x".repeat(47));
    let mut out = String::new();
    for i in 1..=300 {
        out.push_str(&line(i));
        out.push_str("\r\n");
    }
    t.write(out.as_bytes());
    assert!(t.scrollback_rows().unwrap() > 1000);
    assert_eq!(
        t.read_text(3).unwrap(),
        format!("{}\n{}\n{}", line(298), line(299), line(300))
    );
    // A partial first window is never returned as a line: asking for a 2nd line cannot yield half of one.
    assert_eq!(t.read_text(1).unwrap(), line(300));
    let all = t.read_text(2000).unwrap();
    assert_eq!(all.lines().count(), 300);
    assert!(all.lines().all(|l| l.len() == 50), "a line was cut");
    assert!(all.ends_with(&line(300)));
}

#[test]
fn read_text_wide_and_combining_text_round_trips() {
    let mut t = term(20, 4);
    t.write("日本語 e\u{301}\r\nok".as_bytes());
    assert_eq!(t.read_text(5).unwrap(), "日本語 e\u{301}\nok");
}

#[test]
fn read_text_leaves_size_viewport_and_selection_alone() {
    let mut t = term(40, 10);
    t.write(numbered("line", 100).as_bytes());
    t.scroll_viewport(Scroll::Top).unwrap();
    assert!(
        t.select(Gesture::Cell, Pos::viewport(0, 0), Pos::viewport(3, 0), false)
            .unwrap()
    );
    let (size, bar, sel) = (t.size().unwrap(), t.scrollbar().unwrap(), t.selection().unwrap());
    assert_eq!(t.read_text(30).unwrap(), lines("line", 71..=100));
    assert_eq!(
        (t.size().unwrap(), t.scrollbar().unwrap(), t.selection().unwrap()),
        (size, bar, sel)
    );
    assert_eq!(bar.offset, 0);
}

#[test]
fn read_text_reads_the_alternate_screen_when_active() {
    let mut t = term(20, 4);
    t.write(b"primary\r\n\x1b[?1049h\x1b[Halt text");
    assert_eq!(t.read_text(10).unwrap(), "alt text");
    t.write(b"\x1b[?1049l");
    assert_eq!(t.read_text(10).unwrap(), "primary");
}

#[test]
fn word_gesture_selects_the_word_under_the_pointer() {
    let mut t = term(40, 5);
    t.write(b"foo bar,baz qux");
    let at = Pos::active(5, 0);
    assert!(t.select(Gesture::Word, at, at, false).unwrap());
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("bar"));
    let sel = t.selection().unwrap().unwrap();
    assert_eq!((sel.start, sel.end, sel.rectangle), ((4, 0), (6, 0), false));
}

#[test]
fn word_gesture_drag_extends_by_whole_words_in_both_directions() {
    let mut t = term(40, 5);
    t.write(b"alpha beta gamma delta");
    // Forward: press inside "alpha", drag into the middle of "gamma".
    assert!(
        t.select(Gesture::Word, Pos::active(2, 0), Pos::active(13, 0), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("alpha beta gamma"));
    let fwd = t.selection().unwrap().unwrap();
    assert_eq!((fwd.start, fwd.end), ((0, 0), (15, 0)));
    // Backward: press inside "gamma", drag into "beta". The ends keep the drag direction.
    assert!(
        t.select(Gesture::Word, Pos::active(13, 0), Pos::active(7, 0), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("beta gamma"));
    let back = t.selection().unwrap().unwrap();
    assert_eq!((back.start, back.end), ((15, 0), (6, 0)));
}

#[test]
fn word_gesture_on_blank_cells_changes_nothing() {
    let mut t = term(40, 5);
    t.write(b"foo");
    assert!(
        t.select(Gesture::Word, Pos::active(0, 0), Pos::active(0, 0), false)
            .unwrap()
    );
    let before = t.selection().unwrap();
    assert!(
        !t.select(Gesture::Word, Pos::active(10, 3), Pos::active(10, 3), false)
            .unwrap()
    );
    assert_eq!(t.selection().unwrap(), before);
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("foo"));
}

#[test]
fn line_gesture_selects_the_whole_wrapped_line() {
    let mut t = term(20, 8);
    let long: String = (0..50).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    t.write(format!("one\r\n{long}\r\ntwo").as_bytes());
    // Triple click on the middle wrapped row (row 2 of the 3 rows of the long line).
    let at = Pos::active(3, 2);
    assert!(t.select(Gesture::Line, at, at, false).unwrap());
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some(long.as_str()));
    let sel = t.selection().unwrap().unwrap();
    assert_eq!(sel.start, (0, 1));
    assert_eq!(sel.end.1, 3);
}

#[test]
fn line_gesture_drag_selects_every_line_between() {
    let mut t = term(30, 8);
    t.write(b"one\r\ntwo\r\nthree\r\nfour");
    assert!(
        t.select(Gesture::Line, Pos::active(1, 0), Pos::active(2, 2), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("one\ntwo\nthree"));
    // Dragging upward from "four" to "two".
    assert!(
        t.select(Gesture::Line, Pos::active(0, 3), Pos::active(0, 1), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("two\nthree\nfour"));
    let sel = t.selection().unwrap().unwrap();
    assert!(sel.start.1 > sel.end.1, "reverse drag keeps its direction: {sel:?}");
}

#[test]
fn cell_gesture_selects_the_cells_between_two_points() {
    let mut t = term(30, 5);
    t.write(b"hello world\r\nsecond row");
    assert!(
        t.select(Gesture::Cell, Pos::active(2, 0), Pos::active(7, 0), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("llo wo"));
    // Across rows: flows to the end of the first row and from the start of the next.
    assert!(
        t.select(Gesture::Cell, Pos::active(6, 0), Pos::active(5, 1), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("world\nsecond"));
    // Reversed drag selects the same text.
    assert!(
        t.select(Gesture::Cell, Pos::active(5, 1), Pos::active(6, 0), false)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("world\nsecond"));
}

#[test]
fn cell_gesture_rectangle_selects_a_block() {
    let mut t = term(30, 5);
    t.write(b"abcdef\r\nghijkl\r\nmnopqr");
    assert!(
        t.select(Gesture::Cell, Pos::active(1, 0), Pos::active(3, 1), true)
            .unwrap()
    );
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("bcd\nhij"));
    assert!(t.selection().unwrap().unwrap().rectangle);
    // Only the cell gesture can be a block.
    assert!(
        t.select(Gesture::Line, Pos::active(1, 0), Pos::active(1, 0), true)
            .unwrap()
    );
    assert!(!t.selection().unwrap().unwrap().rectangle);
}

#[test]
fn click_counts_map_to_gestures() {
    assert_eq!(Gesture::for_click_count(0), Gesture::Cell);
    assert_eq!(Gesture::for_click_count(1), Gesture::Cell);
    assert_eq!(Gesture::for_click_count(2), Gesture::Word);
    assert_eq!(Gesture::for_click_count(3), Gesture::Line);
    assert_eq!(Gesture::for_click_count(9), Gesture::Line);
}

#[test]
fn viewport_positions_follow_the_scroll() {
    let mut t = term(30, 5);
    t.write(numbered("row", 40).as_bytes());
    t.scroll_viewport(Scroll::Top).unwrap();
    // Viewport row 0 is the very first line now; it was not on screen before the scroll.
    let at = Pos::viewport(0, 0);
    assert!(t.select(Gesture::Line, at, at, false).unwrap());
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("row 1"));
    assert_eq!(t.selection().unwrap().unwrap().start, (0, 0));
    // The same viewport cell after scrolling to the bottom is a different line.
    t.scroll_viewport(Scroll::Bottom).unwrap();
    assert!(t.select(Gesture::Line, at, at, false).unwrap());
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("row 37"));
}

#[test]
fn select_all_covers_scrollback_and_screen() {
    let mut t = term(30, 6);
    t.write(numbered("row", 100).as_bytes());
    assert!(t.scrollback_rows().unwrap() > 90);
    assert!(t.select_all().unwrap());
    assert_eq!(t.selection_format_alloc().unwrap().unwrap(), lines("row", 1..=100));
    let sel = t.selection().unwrap().unwrap();
    assert_eq!(sel.start, (0, 0));
    assert!(sel.end.1 >= 99, "{sel:?}");
}

#[test]
fn select_all_of_an_empty_terminal_selects_nothing() {
    let mut t = term(30, 6);
    assert!(!t.select_all().unwrap());
    assert_eq!(t.selection().unwrap(), None);
    assert_eq!(t.selection_format_alloc().unwrap(), None);
}

#[test]
fn clear_selection_removes_it() {
    let mut t = term(30, 6);
    t.write(b"hello");
    assert!(t.select_all().unwrap());
    assert!(t.selection_format_alloc().unwrap().is_some());
    t.clear_selection().unwrap();
    assert_eq!(t.selection().unwrap(), None);
    assert_eq!(t.selection_format_alloc().unwrap(), None);
}

#[test]
fn selection_keeps_its_text_while_output_scrolls() {
    let mut t = term(30, 5);
    t.write(b"keep me\r\n");
    assert!(
        t.select(Gesture::Line, Pos::active(0, 0), Pos::active(0, 0), false)
            .unwrap()
    );
    t.write(numbered("noise", 50).as_bytes());
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("keep me"));
    assert_eq!(t.selection().unwrap().unwrap().start, (0, 0));
}

#[test]
fn viewport_scroll_is_clamped_to_the_scrollable_area() {
    let mut t = term(30, 10);
    t.write(numbered("row", 100).as_bytes());
    let bar = t.scrollbar().unwrap();
    assert_eq!(bar.len, 10);
    assert_eq!(bar.total, t.scrollback_rows().unwrap() as u64 + 10);
    assert!(bar.at_bottom());
    assert_eq!(bar.offset, bar.max_offset());
    let max = bar.max_offset();
    assert!(max >= 90);

    t.scroll_viewport(Scroll::Delta(-3)).unwrap();
    let bar = t.scrollbar().unwrap();
    assert_eq!((bar.offset, bar.total, bar.len), (max - 3, max + 10, 10));
    assert!(!bar.at_bottom());

    t.scroll_viewport(Scroll::Delta(-1_000_000)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, 0);
    t.scroll_viewport(Scroll::Delta(-1)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, 0);

    t.scroll_viewport(Scroll::Delta(4)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, 4);
    t.scroll_viewport(Scroll::Delta(1_000_000)).unwrap();
    let bar = t.scrollbar().unwrap();
    assert_eq!(bar.offset, max);
    assert!(bar.at_bottom());

    t.scroll_viewport(Scroll::Row(7)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, 7);
    t.scroll_viewport(Scroll::Row(usize::MAX)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, max);
    t.scroll_viewport(Scroll::Row(max as usize)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, max);
    t.scroll_viewport(Scroll::Row(max as usize - 1)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, max - 1);

    t.scroll_viewport(Scroll::Top).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, 0);
    t.scroll_viewport(Scroll::Bottom).unwrap();
    assert!(t.scrollbar().unwrap().at_bottom());
}

#[test]
fn scrollbar_offset_round_trips_through_scroll_row() {
    let mut t = term(30, 10);
    t.write(numbered("row", 60).as_bytes());
    t.scroll_viewport(Scroll::Delta(-17)).unwrap();
    let off = t.scrollbar().unwrap().offset;
    t.scroll_viewport(Scroll::Bottom).unwrap();
    t.scroll_viewport(Scroll::Row(off as usize)).unwrap();
    assert_eq!(t.scrollbar().unwrap().offset, off);
}

#[test]
fn scrollbar_without_scrollback_has_no_room_to_scroll() {
    let mut t = term(30, 10);
    t.write(b"one\r\ntwo");
    let bar = t.scrollbar().unwrap();
    assert_eq!((bar.total, bar.offset, bar.len), (10, 0, 10));
    assert!(bar.at_bottom());
    t.scroll_viewport(Scroll::Delta(-5)).unwrap();
    t.scroll_viewport(Scroll::Top).unwrap();
    assert_eq!(t.scrollbar().unwrap(), bar);
}

#[test]
fn alternate_screen_viewport_cannot_scroll() {
    let mut t = term(30, 10);
    t.write(numbered("row", 50).as_bytes());
    t.write(b"\x1b[?1049h");
    t.scroll_viewport(Scroll::Delta(-20)).unwrap();
    t.scroll_viewport(Scroll::Top).unwrap();
    let bar = t.scrollbar().unwrap();
    assert_eq!((bar.total, bar.offset, bar.len), (10, 0, 10));
    t.write(b"\x1b[?1049l");
    assert!(t.scrollback_rows().unwrap() > 30);
}

#[test]
fn new_output_keeps_a_scrolled_viewport_in_place() {
    let mut t = term(30, 10);
    t.write(numbered("row", 60).as_bytes());
    t.scroll_viewport(Scroll::Top).unwrap();
    t.write(numbered("more", 20).as_bytes());
    assert_eq!(t.scrollbar().unwrap().offset, 0);
    t.scroll_viewport(Scroll::Bottom).unwrap();
    assert!(t.scrollbar().unwrap().at_bottom());
}

#[test]
fn prompt_scroll_moves_between_shell_prompts() {
    let mut t = term(30, 5);
    let mut out = String::new();
    for i in 1..=12 {
        out.push_str(&format!("\x1b]133;A\x1b\\$ cmd {i}\x1b]133;B\x1b\\\r\n"));
        out.push_str(&format!("\x1b]133;C\x1b\\out {i}a\r\nout {i}b\r\n\x1b]133;D;0\x1b\\"));
    }
    t.write(out.as_bytes());
    let bottom = t.scrollbar().unwrap().offset;
    t.scroll_viewport(Scroll::Prompt(-1)).unwrap();
    let one = t.scrollbar().unwrap().offset;
    assert!(one < bottom, "{one} < {bottom}");
    t.scroll_viewport(Scroll::Prompt(-1)).unwrap();
    let two = t.scrollbar().unwrap().offset;
    assert!(two < one, "{two} < {one}");
    t.scroll_viewport(Scroll::Prompt(1_000)).unwrap();
    assert!(t.scrollbar().unwrap().offset >= one);
    // No prompt marks, no movement.
    let mut plain = term(30, 5);
    plain.write(numbered("row", 30).as_bytes());
    plain.scroll_viewport(Scroll::Delta(-4)).unwrap();
    let at = plain.scrollbar().unwrap();
    plain.scroll_viewport(Scroll::Prompt(-1)).unwrap();
    assert_eq!(plain.scrollbar().unwrap(), at);
}

/// A row that goes on with one that is empty by now starts where it stands, and every empty row counts.
#[test]
fn text_under_an_erased_row_of_its_line_does_not_move() {
    let mut t = Terminal::new(20, 8, Hooks::new()).unwrap();
    t.write(b"\x1b[2;1H12345678901234567890\x1b[5Ttext\x1b[Habc");
    assert_eq!(t.read_text(99).unwrap(), "abc\n\ntext\n\n\n\n12345678901234567890");
}
