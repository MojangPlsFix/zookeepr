//! `vm/text_edit.rs` (M1.U18): graphemes (emoji ZWJ, flags, combining marks), word boundaries, selection,
//! replace/delete edits, clipboard text, UTF-16 conversion and the IME composition protocol.

use zookeepr_app::vm::text_edit::{Motion, TextEdit, scroll_for_caret};

/// `text` with the selection `start..end` (caret at `end`, or at `start` when `end < start`).
fn with_selection(text: &str, anchor: usize, caret: usize) -> TextEdit {
    let mut edit = TextEdit::new(text);
    edit.move_to(anchor);
    edit.select_to(caret);
    edit
}

/// `text` with a collapsed caret at `at`.
fn with_caret(text: &str, at: usize) -> TextEdit {
    let mut edit = TextEdit::new(text);
    edit.move_to(at);
    edit
}

/// A range with `start > end`, as a platform may send.
fn backwards(start: usize, end: usize) -> std::ops::Range<usize> {
    start..end
}

/// Family: man, woman, girl joined by ZWJ (18 bytes, 8 UTF-16 units, one grapheme).
const FAMILY: &str = "👨\u{200d}👩\u{200d}👧";

// ---- construction and sanitising -----------------------------------------------------------------------------

#[test]
fn new_puts_the_caret_at_the_end() {
    let edit = TextEdit::new("héllo");
    assert_eq!(edit.content(), "héllo");
    assert_eq!(edit.len(), 6);
    assert_eq!(edit.selection(), 6..6);
    assert_eq!(edit.cursor(), 6);
    assert!(!edit.reversed());
    assert_eq!(edit.marked(), None);
    assert!(!edit.is_empty());
    assert!(TextEdit::new("").is_empty());
    assert_eq!(TextEdit::default().content(), "");
}

#[test]
fn line_breaks_tabs_and_controls_are_flattened() {
    assert_eq!(TextEdit::new("a\nb").content(), "a b");
    assert_eq!(TextEdit::new("a\r\nb").content(), "a b");
    assert_eq!(TextEdit::new("a\rb").content(), "a b");
    assert_eq!(TextEdit::new("a\r\n\r\nb").content(), "a  b");
    assert_eq!(TextEdit::new("a\n\nb").content(), "a  b");
    assert_eq!(TextEdit::new("a\tb").content(), "a b");
    assert_eq!(TextEdit::new("a\u{2028}b\u{2029}c").content(), "a b c");
    assert_eq!(TextEdit::new("a\u{7}b\u{0}c\u{1b}d").content(), "abcd");
    assert_eq!(TextEdit::new("plain ünïcode 🙂").content(), "plain ünïcode 🙂");
}

#[test]
fn inserted_text_is_flattened_too() {
    let mut edit = TextEdit::new("x");
    assert!(edit.insert("1\r\n2\t3\u{7}"));
    assert_eq!(edit.content(), "x1 2 3");
    assert_eq!(edit.cursor(), 6);
}

#[test]
fn set_text_resets_selection_and_composition() {
    let mut edit = TextEdit::new("abc");
    edit.replace_and_mark(None, "zz", None);
    edit.select_all();
    edit.set_text("héllo\nwörld");
    assert_eq!(edit.content(), "héllo wörld");
    assert_eq!(edit.selection(), 13..13);
    assert!(!edit.reversed());
    assert_eq!(edit.marked(), None);
}

// ---- grapheme boundaries -------------------------------------------------------------------------------------

#[test]
fn boundaries_step_over_whole_clusters() {
    let text = format!("a{FAMILY}b");
    let edit = TextEdit::new(&text);
    assert_eq!(text.len(), 20);
    let stops = [0, 1, 19, 20];
    for pair in stops.windows(2) {
        for inside in pair[0]..pair[1] {
            assert_eq!(edit.next_boundary(inside), pair[1], "next from {inside}");
        }
        for inside in pair[0] + 1..=pair[1] {
            assert_eq!(edit.previous_boundary(inside), pair[0], "previous from {inside}");
        }
    }
    assert_eq!(edit.previous_boundary(0), 0);
    assert_eq!(edit.next_boundary(20), 20);
    assert_eq!(edit.next_boundary(99), 20);
}

#[test]
fn flags_and_combining_marks_are_single_steps() {
    let flags = TextEdit::new("🇺🇸🇬🇧");
    assert_eq!(flags.next_boundary(0), 8);
    assert_eq!(flags.next_boundary(8), 16);
    assert_eq!(flags.previous_boundary(16), 8);
    assert_eq!(flags.previous_boundary(8), 0);

    let accent = TextEdit::new("e\u{301}x");
    assert_eq!(accent.next_boundary(0), 3);
    assert_eq!(accent.previous_boundary(3), 0);
    assert_eq!(accent.previous_boundary(4), 3);
}

#[test]
fn boundaries_of_empty_content() {
    let edit = TextEdit::new("");
    assert_eq!(edit.previous_boundary(0), 0);
    assert_eq!(edit.next_boundary(0), 0);
    assert_eq!(edit.snap(0), 0);
    assert_eq!(edit.snap(5), 0);
}

#[test]
fn snap_rounds_down_to_a_cluster_and_clamps() {
    let text = format!("a{FAMILY}b");
    let edit = TextEdit::new(&text);
    assert_eq!(edit.snap(0), 0);
    assert_eq!(edit.snap(1), 1);
    assert_eq!(edit.snap(2), 1);
    assert_eq!(edit.snap(18), 1);
    assert_eq!(edit.snap(19), 19);
    assert_eq!(edit.snap(20), 20);
    assert_eq!(edit.snap(21), 20);
    assert_eq!(edit.snap(usize::MAX), 20);
}

#[test]
fn caret_moves_one_cluster_at_a_time() {
    let text = format!("a{FAMILY}e\u{301}");
    let mut edit = TextEdit::new(&text);
    let mut stops = vec![edit.cursor()];
    for _ in 0..4 {
        edit.move_cursor(Motion::Left, false);
        stops.push(edit.cursor());
    }
    assert_eq!(stops, [22, 19, 1, 0, 0]);
    let mut stops = Vec::new();
    for _ in 0..4 {
        edit.move_cursor(Motion::Right, false);
        stops.push(edit.cursor());
    }
    assert_eq!(stops, [1, 19, 22, 22]);
}

// ---- word boundaries -----------------------------------------------------------------------------------------

fn next_words(text: &str, from: &[usize]) -> Vec<usize> {
    let edit = TextEdit::new(text);
    from.iter().map(|&at| edit.next_word_boundary(at)).collect()
}

fn previous_words(text: &str, from: &[usize]) -> Vec<usize> {
    let edit = TextEdit::new(text);
    from.iter().map(|&at| edit.previous_word_boundary(at)).collect()
}

#[test]
fn word_jumps_over_words_and_spaces() {
    // foo 0..3, spaces 3..4, bar 4..7, spaces 7..9, baz 9..12
    let text = "foo bar  baz";
    assert_eq!(
        next_words(text, &[0, 1, 3, 4, 7, 8, 9, 12, 40]),
        [3, 3, 7, 7, 12, 12, 12, 12, 12]
    );
    assert_eq!(
        previous_words(text, &[12, 11, 9, 8, 7, 4, 3, 1, 0]),
        [9, 9, 4, 4, 4, 0, 0, 0, 0]
    );
}

#[test]
fn word_jumps_stop_at_symbol_runs() {
    // hello 0..5, "," 5..6, space 6..7, world 7..12
    assert_eq!(next_words("hello, world", &[0, 5, 6, 7]), [5, 6, 12, 12]);
    assert_eq!(previous_words("hello, world", &[12, 7, 6, 5]), [7, 5, 5, 0]);
    assert_eq!(next_words("foo-bar", &[0, 3, 4]), [3, 4, 7]);
    assert_eq!(previous_words("foo-bar", &[7, 4, 3]), [4, 3, 0]);
    // "--" is one run
    assert_eq!(next_words("a -- b", &[1, 2]), [4, 4]);
    assert_eq!(previous_words("a -- b", &[4, 3]), [2, 2]);
}

#[test]
fn word_jumps_at_the_edges_of_spaces() {
    assert_eq!(next_words("  lead", &[0, 1]), [6, 6]);
    assert_eq!(previous_words("  lead", &[1, 2]), [0, 0]);
    assert_eq!(next_words("foo  ", &[3, 4, 5]), [5, 5, 5]);
    assert_eq!(previous_words("foo  ", &[5, 4, 3]), [0, 0, 0]);
    assert_eq!(next_words("", &[0]), [0]);
    assert_eq!(previous_words("", &[0]), [0]);
}

#[test]
fn word_jumps_with_non_ascii_text() {
    assert_eq!(next_words("héllo wörld", &[0, 6]), [6, 13]);
    assert_eq!(previous_words("héllo wörld", &[13, 7]), [7, 0]);
    // ideographs segment one by one but form one run
    assert_eq!(next_words("你好 世界", &[0, 6, 7]), [6, 13, 13]);
    assert_eq!(previous_words("你好 世界", &[13, 7]), [7, 0]);
    // an apostrophe and a dot inside a word do not split it
    assert_eq!(next_words("don't stop", &[0]), [5]);
    assert_eq!(next_words("a_b.c d", &[0]), [5]);
    // emoji are symbol runs
    assert_eq!(next_words("🙂🙂 x", &[0]), [8]);
}

#[test]
fn word_range_selects_the_run_under_the_offset() {
    let edit = TextEdit::new("foo bar");
    for (at, want) in [
        (0, 0..3),
        (2, 0..3),
        (3, 3..4),
        (4, 4..7),
        (6, 4..7),
        (7, 4..7),
        (100, 4..7),
    ] {
        assert_eq!(edit.word_range_at(at), want, "at {at}");
    }
    assert_eq!(TextEdit::new("").word_range_at(0), 0..0);
    let edit = TextEdit::new("a, b");
    assert_eq!(edit.word_range_at(1), 1..2);
}

#[test]
fn double_click_selects_the_word_and_forgets_reversal() {
    let mut edit = with_selection("foo bar", 6, 1);
    assert!(edit.reversed());
    edit.select_word_at(5);
    assert_eq!(edit.selection(), 4..7);
    assert!(!edit.reversed());
    assert_eq!(edit.selected_text(), "bar");
}

// ---- selection and movement ----------------------------------------------------------------------------------

#[test]
fn select_to_tracks_the_anchor_across_it() {
    let mut edit = with_caret("hello", 2);
    edit.select_to(4);
    assert_eq!((edit.selection(), edit.reversed(), edit.cursor()), (2..4, false, 4));
    edit.select_to(0);
    assert_eq!((edit.selection(), edit.reversed(), edit.cursor()), (0..2, true, 0));
    edit.select_to(1);
    assert_eq!((edit.selection(), edit.reversed(), edit.cursor()), (1..2, true, 1));
    edit.select_to(5);
    assert_eq!((edit.selection(), edit.reversed(), edit.cursor()), (2..5, false, 5));
    edit.select_to(2);
    assert_eq!((edit.selection(), edit.reversed(), edit.cursor()), (2..2, false, 2));
    edit.select_to(99);
    assert_eq!(edit.selection(), 2..5);
}

#[test]
fn pointer_offsets_snap_to_clusters() {
    let text = format!("a{FAMILY}b");
    let mut edit = TextEdit::new(&text);
    edit.move_to(10);
    assert_eq!(edit.selection(), 1..1);
    edit.select_to(5);
    assert_eq!(edit.selection(), 1..1);
    edit.select_to(19);
    assert_eq!(edit.selection(), 1..19);
    edit.move_to(99);
    assert_eq!(edit.selection(), 20..20);
    assert!(!edit.reversed());
}

#[test]
fn move_to_clears_a_reversed_selection() {
    let mut edit = with_selection("hello", 4, 1);
    assert!(edit.reversed());
    edit.move_to(3);
    assert_eq!((edit.selection(), edit.reversed()), (3..3, false));
}

#[test]
fn select_all_covers_the_content() {
    let mut edit = with_selection("héllo", 4, 1);
    edit.select_all();
    assert_eq!((edit.selection(), edit.reversed()), (0..6, false));
    assert_eq!(edit.selected_text(), "héllo");
    let mut empty = TextEdit::new("");
    empty.select_all();
    assert_eq!(empty.selection(), 0..0);
}

#[test]
fn left_and_right_collapse_a_selection_to_its_ends() {
    for (anchor, caret) in [(1, 3), (3, 1)] {
        let mut edit = with_selection("abcdef", anchor, caret);
        edit.move_cursor(Motion::Left, false);
        assert_eq!(
            (edit.selection(), edit.reversed()),
            (1..1, false),
            "left {anchor}->{caret}"
        );
        let mut edit = with_selection("abcdef", anchor, caret);
        edit.move_cursor(Motion::Right, false);
        assert_eq!(
            (edit.selection(), edit.reversed()),
            (3..3, false),
            "right {anchor}->{caret}"
        );
    }
}

#[test]
fn extending_moves_the_caret_end() {
    let mut edit = with_selection("abcdef", 1, 3);
    edit.move_cursor(Motion::Left, true);
    assert_eq!(edit.selection(), 1..2);
    edit.move_cursor(Motion::Left, true);
    edit.move_cursor(Motion::Left, true);
    assert_eq!((edit.selection(), edit.reversed()), (0..1, true));
    edit.move_cursor(Motion::Right, true);
    assert_eq!((edit.selection(), edit.reversed()), (1..1, false));
    edit.move_cursor(Motion::Right, true);
    edit.move_cursor(Motion::Right, true);
    assert_eq!((edit.selection(), edit.reversed()), (1..3, false));

    let mut edit = with_selection("abcdef", 3, 1);
    edit.move_cursor(Motion::Right, true);
    assert_eq!((edit.selection(), edit.reversed()), (2..3, true));
}

#[test]
fn plain_moves_stop_at_the_ends() {
    let mut edit = with_caret("ab", 0);
    edit.move_cursor(Motion::Left, false);
    assert_eq!(edit.selection(), 0..0);
    let mut edit = with_caret("ab", 2);
    edit.move_cursor(Motion::Right, false);
    assert_eq!(edit.selection(), 2..2);
}

#[test]
fn word_moves_start_from_the_caret_even_over_a_selection() {
    let mut edit = with_selection("foo bar baz", 4, 7);
    edit.move_cursor(Motion::WordLeft, false);
    assert_eq!((edit.selection(), edit.reversed()), (4..4, false));
    let mut edit = with_selection("foo bar baz", 4, 7);
    edit.move_cursor(Motion::WordRight, false);
    assert_eq!(edit.selection(), 11..11);
    let mut edit = with_selection("foo bar baz", 4, 7);
    edit.move_cursor(Motion::WordRight, true);
    assert_eq!(edit.selection(), 4..11);
    let mut edit = with_selection("foo bar baz", 4, 7);
    edit.move_cursor(Motion::WordLeft, true);
    assert_eq!((edit.selection(), edit.reversed()), (4..4, false));
    edit.move_cursor(Motion::WordLeft, true);
    assert_eq!((edit.selection(), edit.reversed()), (0..4, true));
}

#[test]
fn home_and_end_move_or_extend() {
    let mut edit = with_selection("héllo", 1, 3);
    edit.move_cursor(Motion::Home, false);
    assert_eq!((edit.selection(), edit.reversed()), (0..0, false));
    edit.move_cursor(Motion::End, false);
    assert_eq!(edit.selection(), 6..6);
    let mut edit = with_caret("héllo", 3);
    edit.move_cursor(Motion::End, true);
    assert_eq!((edit.selection(), edit.reversed()), (3..6, false));
    edit.move_cursor(Motion::Home, true);
    assert_eq!((edit.selection(), edit.reversed()), (0..3, true));
}

// ---- edits ---------------------------------------------------------------------------------------------------

#[test]
fn typing_inserts_at_the_caret_and_replaces_a_selection() {
    let mut edit = with_caret("ac", 1);
    assert!(edit.insert("b"));
    assert_eq!((edit.content(), edit.selection()), ("abc", 2..2));
    let mut edit = with_selection("hello world", 6, 11);
    assert!(edit.insert("there"));
    assert_eq!((edit.content(), edit.selection()), ("hello there", 11..11));
    let mut edit = with_selection("hello", 4, 1);
    assert!(edit.insert("a"));
    assert_eq!(
        (edit.content(), edit.selection(), edit.reversed()),
        ("hao", 2..2, false)
    );
    let mut edit = with_selection("héllo", 0, 6);
    assert!(edit.insert("🙂"));
    assert_eq!((edit.content(), edit.selection()), ("🙂", 4..4));
}

#[test]
fn inserting_what_is_already_there_reports_no_change() {
    let mut edit = with_selection("abc", 0, 3);
    assert!(!edit.insert("abc"));
    assert_eq!(edit.selection(), 3..3);
    let mut edit = TextEdit::new("abc");
    assert!(!edit.insert(""));
}

#[test]
fn backspace_and_delete_remove_one_cluster() {
    let text = format!("a{FAMILY}e\u{301}");
    let mut edit = TextEdit::new(&text);
    assert!(edit.backspace());
    assert_eq!((edit.content(), edit.cursor()), (&text[..19], 19));
    assert!(edit.backspace());
    assert_eq!((edit.content(), edit.cursor()), ("a", 1));
    assert!(edit.backspace());
    assert_eq!((edit.content(), edit.cursor()), ("", 0));
    assert!(!edit.backspace());
    assert!(!edit.delete());

    let mut edit = with_caret(&text, 0);
    assert!(edit.delete());
    assert_eq!(edit.content(), &text[1..]);
    assert!(edit.delete());
    assert_eq!(edit.content(), "e\u{301}");
    assert_eq!(edit.cursor(), 0);
    assert!(edit.delete());
    assert!(!edit.delete());
    assert_eq!(edit.content(), "");
}

#[test]
fn backspace_in_the_middle_keeps_the_rest() {
    let mut edit = with_caret("abcd", 2);
    assert!(edit.backspace());
    assert_eq!((edit.content(), edit.selection()), ("acd", 1..1));
    let mut edit = with_caret("abcd", 2);
    assert!(edit.delete());
    assert_eq!((edit.content(), edit.selection()), ("abd", 2..2));
    let mut edit = with_caret("abc", 0);
    assert!(!edit.backspace());
    assert_eq!(edit.content(), "abc");
    let mut edit = with_caret("abc", 3);
    assert!(!edit.delete());
    assert_eq!(edit.content(), "abc");
}

#[test]
fn deleting_with_a_selection_removes_exactly_the_selection() {
    for (anchor, caret) in [(1, 3), (3, 1)] {
        let mut edit = with_selection("abcdef", anchor, caret);
        assert!(edit.backspace());
        assert_eq!(
            (edit.content(), edit.selection(), edit.reversed()),
            ("adef", 1..1, false)
        );
        let mut edit = with_selection("abcdef", anchor, caret);
        assert!(edit.delete());
        assert_eq!((edit.content(), edit.selection()), ("adef", 1..1));
        let mut edit = with_selection("abcdef", anchor, caret);
        assert!(edit.delete_word_left());
        assert_eq!(edit.content(), "adef");
        let mut edit = with_selection("abcdef", anchor, caret);
        assert!(edit.delete_word_right());
        assert_eq!(edit.content(), "adef");
    }
}

#[test]
fn word_deletes_remove_to_the_word_boundary() {
    let mut edit = with_caret("foo bar baz", 11);
    assert!(edit.delete_word_left());
    assert_eq!((edit.content(), edit.cursor()), ("foo bar ", 8));
    assert!(edit.delete_word_left());
    assert_eq!((edit.content(), edit.cursor()), ("foo ", 4));
    assert!(edit.delete_word_left());
    assert_eq!((edit.content(), edit.cursor()), ("", 0));
    assert!(!edit.delete_word_left());

    let mut edit = with_caret("foo bar baz", 0);
    assert!(edit.delete_word_right());
    assert_eq!((edit.content(), edit.cursor()), (" bar baz", 0));
    assert!(edit.delete_word_right());
    assert_eq!((edit.content(), edit.cursor()), (" baz", 0));
    assert!(edit.delete_word_right());
    assert!(!edit.delete_word_right());
    assert_eq!(edit.content(), "");

    let mut edit = with_caret("foo bar", 5);
    assert!(edit.delete_word_right());
    assert_eq!((edit.content(), edit.cursor()), ("foo b", 5));
    let mut edit = with_caret("foo bar", 5);
    assert!(edit.delete_word_left());
    assert_eq!((edit.content(), edit.cursor()), ("foo ar", 4));
}

#[test]
fn copy_and_cut_use_the_selection() {
    let edit = TextEdit::new("abc");
    assert_eq!(edit.copy_text(), None);
    let mut edit = with_selection("abcdef", 4, 1);
    assert_eq!(edit.copy_text().as_deref(), Some("bcd"));
    assert_eq!(edit.content(), "abcdef");
    assert_eq!(edit.cut().as_deref(), Some("bcd"));
    assert_eq!(
        (edit.content(), edit.selection(), edit.reversed()),
        ("aef", 1..1, false)
    );
    assert_eq!(edit.cut(), None);
    assert_eq!(edit.content(), "aef");
}

// ---- UTF-16 conversion ---------------------------------------------------------------------------------------

#[test]
fn utf16_offsets_follow_surrogate_pairs() {
    // e 0..1 (u16 0), 🙂 1..5 (u16 1..3), 漢 5..8 (u16 3..4)
    let edit = TextEdit::new("e🙂漢");
    assert_eq!(edit.len_utf16(), 4);
    for (u16_offset, bytes) in [(0, 0), (1, 1), (2, 5), (3, 5), (4, 8), (99, 8)] {
        assert_eq!(edit.offset_from_utf16(u16_offset), bytes, "from utf16 {u16_offset}");
    }
    for (bytes, u16_offset) in [(0, 0), (1, 1), (3, 3), (5, 3), (8, 4), (99, 4)] {
        assert_eq!(edit.offset_to_utf16(bytes), u16_offset, "to utf16 {bytes}");
    }
    assert_eq!(edit.range_to_utf16(&(1..5)), 1..3);
    assert_eq!(edit.range_from_utf16(&(1..3)), 1..5);
    assert_eq!(edit.range_from_utf16(&backwards(3, 1)), 1..5);
    assert_eq!(edit.range_from_utf16(&(3..99)), 5..8);
    assert_eq!(TextEdit::new("").len_utf16(), 0);
}

#[test]
fn platform_selection_roundtrips_in_utf16() {
    let mut edit = TextEdit::new("e🙂漢");
    edit.set_selection_utf16(&(1..3));
    assert_eq!(edit.selection(), 1..5);
    assert_eq!(edit.selection_utf16(), (1..3, false));
    edit.set_selection_utf16(&(3..99));
    assert_eq!(edit.selection(), 5..8);
    edit.set_selection_utf16(&backwards(3, 1));
    assert_eq!(edit.selection(), 1..5);

    let mut edit = with_selection("abc", 3, 1);
    assert_eq!(edit.selection_utf16(), (1..3, true));
    edit.set_selection_utf16(&(0..2));
    assert!(!edit.reversed());
}

#[test]
fn platform_text_for_range_reports_the_covered_range() {
    let edit = TextEdit::new("e🙂漢");
    assert_eq!(edit.text_for_range_utf16(&(1..3)), ("🙂".to_string(), 1..3));
    assert_eq!(edit.text_for_range_utf16(&(1..99)), ("🙂漢".to_string(), 1..4));
    assert_eq!(edit.text_for_range_utf16(&(0..1)), ("e".to_string(), 0..1));
    assert_eq!(edit.text_for_range_utf16(&(2..3)), (String::new(), 3..3));
}

// ---- IME composition -----------------------------------------------------------------------------------------

#[test]
fn composing_then_committing_replaces_the_marked_text() {
    let mut edit = TextEdit::new("");
    assert!(edit.replace_and_mark(None, "n", None));
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("n", Some(0..1), 1..1)
    );
    assert!(edit.replace_and_mark(None, "ni", None));
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("ni", Some(0..2), 2..2)
    );
    assert_eq!(edit.marked_utf16(), Some(0..2));
    assert!(edit.replace_text_in_range(None, "你"));
    assert_eq!((edit.content(), edit.marked(), edit.selection()), ("你", None, 3..3));
    assert_eq!(edit.marked_utf16(), None);
}

#[test]
fn composition_starts_at_the_caret_and_replaces_a_selection() {
    let mut edit = with_caret("ab", 1);
    edit.replace_and_mark(None, "ni", None);
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("anib", Some(1..3), 3..3)
    );
    edit.replace_and_mark(None, "你", None);
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("a你b", Some(1..4), 4..4)
    );

    let mut edit = with_selection("hello", 1, 4);
    edit.replace_and_mark(None, "x", None);
    assert_eq!((edit.content(), edit.marked()), ("hxo", Some(1..2)));
}

#[test]
fn composition_selection_is_relative_to_the_marked_text() {
    let mut edit = TextEdit::new("A🙂Z");
    edit.replace_and_mark(Some(1..3), "é🙂", Some(1..3));
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("Aé🙂Z", Some(1..7), 3..7)
    );
    assert_eq!(edit.marked_utf16(), Some(1..4));
    assert!(!edit.reversed());

    edit.replace_and_mark(None, "漢", Some(1..1));
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("A漢Z", Some(1..4), 4..4)
    );

    assert!(edit.replace_and_mark(None, "", Some(0..0)));
    assert_eq!((edit.content(), edit.marked(), edit.selection()), ("AZ", None, 1..1));
}

#[test]
fn composition_selection_clamps_to_the_inserted_text() {
    let mut edit = TextEdit::new("xy");
    edit.move_to(1);
    edit.replace_and_mark(None, "ab", Some(5..9));
    assert_eq!((edit.content(), edit.selection()), ("xaby", 3..3));
    edit.replace_and_mark(None, "cd", Some(0..1));
    assert_eq!((edit.content(), edit.selection()), ("xcdy", 1..2));
    edit.replace_and_mark(None, "ef", Some(1..9));
    assert_eq!((edit.content(), edit.selection()), ("xefy", 2..3));
}

#[test]
fn marking_empty_text_removes_the_composition() {
    let mut edit = TextEdit::new("ab");
    edit.replace_and_mark(None, "xyz", None);
    assert_eq!(edit.marked(), Some(2..5));
    edit.replace_and_mark(None, "", None);
    assert_eq!((edit.content(), edit.marked(), edit.selection()), ("ab", None, 2..2));
}

#[test]
fn explicit_ranges_override_the_composition_and_the_selection() {
    let mut edit = TextEdit::new("abcd");
    edit.replace_and_mark(Some(1..3), "XY", None);
    assert_eq!((edit.content(), edit.marked()), ("aXYd", Some(1..3)));
    // commit over a UTF-16 range that is not the marked one
    assert!(edit.replace_text_in_range(Some(0..1), "Z"));
    assert_eq!((edit.content(), edit.marked(), edit.selection()), ("ZXYd", None, 1..1));

    let mut edit = with_selection("abcd", 0, 1);
    edit.replace_text_in_range(Some(2..4), "!");
    assert_eq!((edit.content(), edit.selection()), ("ab!", 3..3));

    // a reversed or out-of-range platform range is put in order and clamped
    let mut edit = TextEdit::new("abcd");
    edit.replace_text_in_range(Some(backwards(3, 1)), "-");
    assert_eq!(edit.content(), "a-d");
    edit.replace_text_in_range(Some(2..99), "+");
    assert_eq!(edit.content(), "a-+");
}

#[test]
fn unmark_keeps_the_text_and_selection() {
    let mut edit = TextEdit::new("ab");
    edit.replace_and_mark(None, "cd", Some(0..1));
    edit.unmark();
    assert_eq!((edit.content(), edit.marked(), edit.selection()), ("abcd", None, 2..3));
}

#[test]
fn any_edit_ends_the_composition() {
    let mut edit = TextEdit::new("ab");
    edit.replace_and_mark(None, "cd", None);
    assert!(edit.backspace());
    assert_eq!((edit.content(), edit.marked()), ("abc", None));

    let mut edit = TextEdit::new("ab");
    edit.replace_and_mark(None, "cd", None);
    edit.select_all();
    assert_eq!(edit.cut().as_deref(), Some("abcd"));
    assert_eq!(edit.marked(), None);

    let mut edit = TextEdit::new("ab");
    edit.replace_and_mark(None, "cd", None);
    assert!(edit.insert("e"));
    assert_eq!((edit.content(), edit.marked()), ("abe", None));
}

#[test]
fn platform_text_drops_control_characters() {
    let mut edit = TextEdit::new("");
    edit.replace_and_mark(None, "a\nb\tc", None);
    assert_eq!(
        (edit.content(), edit.marked(), edit.selection()),
        ("abc", Some(0..3), 3..3)
    );
    let mut edit = TextEdit::new("x");
    assert!(edit.replace_text_in_range(None, "1\r\n2\u{7}3"));
    assert_eq!(edit.content(), "x123");
    edit.replace_text_in_range(None, "a\u{2028}b\u{2029}c");
    assert_eq!(edit.content(), "x123abc");
}

#[test]
fn enter_and_tab_as_text_change_nothing() {
    for key in ["\n", "\r", "\t", "\u{1b}"] {
        let mut edit = with_selection("abcdef", 1, 4);
        assert!(!edit.replace_text_in_range(None, key));
        assert_eq!((edit.content(), edit.selection()), ("abcdef", 1..4), "{key:?}");
        assert!(!edit.replace_and_mark(None, key, None));
        assert_eq!(
            (edit.content(), edit.selection(), edit.marked()),
            ("abcdef", 1..4, None),
            "{key:?}"
        );
    }
    // Empty text still deletes: that is how an IME cancels a composition.
    let mut edit = with_selection("abcdef", 1, 4);
    assert!(edit.replace_text_in_range(None, ""));
    assert_eq!(edit.content(), "aef");
    let mut edit = with_selection("abcdef", 1, 4);
    assert!(edit.replace_and_mark(None, "", None));
    assert_eq!(edit.content(), "aef");
}

#[test]
fn moving_the_caret_keeps_the_composition() {
    let mut edit = TextEdit::new("ab");
    edit.replace_and_mark(None, "cd", None);
    edit.move_cursor(Motion::Left, false);
    edit.select_all();
    edit.move_to(1);
    assert_eq!(edit.marked(), Some(2..4));
}

// ---- horizontal scroll ---------------------------------------------------------------------------------------

#[test]
fn scroll_keeps_the_caret_inside_the_field() {
    // (scroll, caret_x, caret_w, width, text_w) -> scroll
    let cases = [
        ((0.0, 50.0, 1.0, 100.0, 50.0), 0.0),     // fits entirely
        ((0.0, 99.0, 1.0, 100.0, 120.0), 0.0),    // caret flush with the right edge
        ((0.0, 100.0, 1.0, 100.0, 120.0), 1.0),   // one px past it
        ((0.0, 150.0, 1.0, 100.0, 300.0), 51.0),  // scrolls right just enough
        ((51.0, 40.0, 1.0, 100.0, 300.0), 40.0),  // scrolls left to the caret
        ((51.0, 60.0, 1.0, 100.0, 300.0), 51.0),  // already visible
        ((0.5, 80.0, 1.0, 100.0, 300.0), 0.5),    // already visible, fractional
        ((20.0, 119.0, 1.0, 100.0, 300.0), 20.0), // flush with the right edge
        ((20.0, 120.0, 1.0, 100.0, 300.0), 21.0),
        ((20.0, 20.0, 1.0, 100.0, 300.0), 20.0), // flush with the left edge
        ((20.0, 19.0, 1.0, 100.0, 300.0), 19.0),
        ((0.0, 300.0, 1.0, 100.0, 300.0), 201.0), // end of text: the caret bar fits at the right edge
        ((500.0, 300.0, 1.0, 100.0, 300.0), 201.0), // stale scroll past the text
        ((30.0, 50.0, 1.0, 100.0, 50.0), 0.0),    // text shrank
        ((-4.0, 10.0, 1.0, 100.0, 300.0), 0.0),   // negative scroll
        ((10.0, -5.0, 1.0, 100.0, 300.0), 0.0),   // caret left of the text start
        ((0.0, 10.0, 2.0, 100.0, 100.0), 0.0),    // text exactly fills, caret bar sticks out by its width
        ((0.0, 100.0, 2.0, 100.0, 100.0), 2.0),
    ];
    for ((scroll, caret_x, caret_w, width, text_w), want) in cases {
        assert_eq!(
            scroll_for_caret(scroll, caret_x, caret_w, width, text_w),
            want,
            "scroll {scroll} caret {caret_x}+{caret_w} width {width} text {text_w}"
        );
    }
}

/// A field for a secret shows one bullet for each character, and a place in one is a place in the other.
#[test]
fn a_secret_is_drawn_as_bullets() {
    let mut edit = TextEdit::with_capacity(64);
    assert!(edit.is_empty() && edit.masked().is_empty());
    edit.insert("aü€");
    assert_eq!(edit.masked(), "•••");
    for (text, shown) in [(0, 0), (1, 3), (3, 6), (6, 9)] {
        assert_eq!(edit.to_masked(text), shown);
        assert_eq!(edit.from_masked(shown), text);
    }
    assert_eq!(edit.to_masked(2), 6, "inside of ü: behind it");
    let text = edit.take();
    assert_eq!(text, "aü€");
    assert!(text.capacity() >= 64, "the buffer it was typed into");
    assert!(edit.is_empty() && edit.cursor() == 0);
}
