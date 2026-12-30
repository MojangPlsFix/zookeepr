//! What a double and a triple click select, and how it is copied (AC-TERM-33, 34, 36).

use gpui::{Modifiers, MouseButton, point, px};
use zookeepr_app::ui::terminal_view::TerminalEvent;
use zookeepr_app::vm::paste::PasteTarget;
use zookeepr_app::vm::scroll_step::ScrollStep;
use zookeepr_app::vm::tabs::Harness;

use super::{Term, open};

fn selected(t: &mut Term) -> Option<String> {
    t.update(|v, _| v.selection_text().expect("selection"))
}

fn clicked(t: &mut Term, (col, row): (usize, usize), clicks: usize) -> Option<String> {
    t.click(MouseButton::Left, col, row, clicks);
    selected(t)
}

/// AC-TERM-33: a double click takes a path or an address whole, also over the edge of the window; a word stays a word, and
/// a drag goes on from there.
#[test]
fn ac_term_33_a_double_click_takes_a_whole_path_or_address() {
    let mut t = open();
    let cols = usize::from(t.update(|v, _| v.grid().0));
    let url = format!("https://a.example/{}?a=1,2&b=(3)", "x".repeat(cols));
    t.feed(&format!(
        "at C:\\dev\\shop\\main.rs:12:5 now\r\n({url}).\r\nplain words here\r\nsrc/a.rs src/b.rs"
    ));
    assert_eq!(clicked(&mut t, (12, 0), 2).as_deref(), Some("C:\\dev\\shop\\main.rs"));
    assert_eq!(clicked(&mut t, (4, 1), 2), Some(url.clone()));
    assert_eq!(clicked(&mut t, (4, 2), 2), Some(url));
    let rows = 1 + (2 + cols + 31).div_ceil(cols);
    assert_eq!(clicked(&mut t, (7, rows), 2).as_deref(), Some("words"));

    let (a, b, next) = (t.at(2, rows + 1), t.at(5, rows + 1), t.at(12, rows + 1));
    t.press(MouseButton::Left, a, 2, Modifiers::default());
    t.drag(MouseButton::Left, b);
    assert_eq!(
        selected(&mut t).as_deref(),
        Some("src/a.rs"),
        "within the path it stays whole"
    );
    t.drag(MouseButton::Left, next);
    t.release(MouseButton::Left, next, 2);
    assert_eq!(selected(&mut t).as_deref(), Some("src/a.rs src/b.rs"));
}

/// AC-TERM-34: a triple click in the output of a command takes all of it; on the prompt, and without a shell's marks, the
/// line.
#[test]
fn ac_term_34_a_triple_click_takes_the_whole_output() {
    let mut t = open();
    let prompt = "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\";
    t.feed(&format!(
        "{prompt}test\r\n\x1b]133;C\x1b\\ok login\r\n\r\n3 passed\r\n\x1b]133;D;0\x1b\\{prompt}"
    ));
    for row in [1, 2, 3] {
        assert_eq!(
            clicked(&mut t, (1, row), 3).as_deref(),
            Some("ok login\n\n3 passed"),
            "row {row}"
        );
    }
    assert!(clicked(&mut t, (3, 0), 3).is_some_and(|line| !line.contains("passed")));
    // The command that runs wrote so much that its prompt fell out of the history: all that is there is its output.
    t.feed("yes\r\n\x1b]133;C\x1b\\");
    t.feed(&format!("{}\r\n", "y ".repeat(20)).repeat(14_000));
    let all = clicked(&mut t, (1, 3), 3).expect("text");
    assert!(
        all.lines().count() > 5_000 && all.lines().all(|line| line.starts_with("y y")),
        "{}",
        all.lines().count()
    );
    let mut t = open();
    t.feed("one\r\ntwo words\r\n");
    assert_eq!(clicked(&mut t, (1, 1), 3).as_deref(), Some("two words"));
}

fn numbered(from: usize, count: usize) -> String {
    (from..from + count).map(|n| format!("line {n}\r\n")).collect()
}

/// A selection made while a command prints begins where the button went down, also after the full history dropped its oldest
/// rows, which gives every row another number.
#[test]
fn a_drag_goes_on_while_the_history_drops_rows() {
    let mut t = open();
    t.feed(&numbered(0, 12_000));
    for _ in 0..3 {
        t.update(|v, cx| v.scroll_step(ScrollStep::PageUp, cx));
    }
    t.driver.capture();
    let offset = |t: &mut Term| t.update(|v, _| v.scrollbar().expect("scrollbar").offset);
    let (from, to, on) = (t.at(0, 2), t.at(3, 4), t.at(5, 4));
    t.press(MouseButton::Left, from, 1, Modifiers::default());
    t.drag(MouseButton::Left, to);
    let three = selected(&mut t).expect("three lines");
    assert_eq!(three.lines().count(), 3);
    let (mut before, mut dropped) = (offset(&mut t), false);
    for n in 0..100 {
        t.feed(&numbered(12_000 + n * 100, 100));
        t.driver.capture();
        // The view stays on what it shows.
        t.drag(MouseButton::Left, if n % 2 == 0 { on } else { to });
        let want = if n % 2 == 0 {
            format!("{three} 1")
        } else {
            three.clone()
        };
        assert_eq!(selected(&mut t), Some(want), "{n}");
        let now = offset(&mut t);
        if now < before {
            dropped = true;
            break;
        }
        before = now;
    }
    assert!(dropped, "the history dropped nothing");
    // Dropped itself: there is nothing left to begin at.
    t.feed(&numbered(0, 14_000));
    t.driver.capture();
    t.drag(MouseButton::Left, to);
    assert_eq!(selected(&mut t), None);
    t.release(MouseButton::Left, to, 1);
    assert!(t.events.borrow().is_empty());
}

/// AC-TERM-34: the output that arrives between the third press and the release belongs to it, though the hand moves.
#[test]
fn ac_term_34_a_hand_that_moves_keeps_the_growing_output() {
    let mut t = open();
    t.feed(&format!(
        "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\seq\r\n\x1b]133;C\x1b\\{}",
        numbered(0, 60)
    ));
    let at = t.at(2, 5);
    t.press(MouseButton::Left, at, 3, Modifiers::default());
    t.feed(&numbered(60, 30));
    t.driver.capture();
    let next = at + point(px(1.0), px(0.0));
    t.drag(MouseButton::Left, next);
    t.release(MouseButton::Left, next, 3);
    let text = selected(&mut t).expect("the output");
    assert_eq!((text.lines().count(), text.lines().next()), (90, Some("line 0")));
}

/// A selection whose text fell out of the history, or was cleared, is none: `Ctrl+C` is the program's again and the clipboard
/// keeps what it had.
#[test]
fn ctrl_c_is_the_programs_once_the_selected_text_is_gone() {
    let mut t = open();
    for gone in [&*numbered(0, 12_000), "\x1b[3J"] {
        t.set_clipboard("before");
        t.feed(&numbered(0, 60));
        t.update(|v, cx| v.scroll_step(ScrollStep::PageUp, cx));
        t.driver.capture();
        let (from, to) = (t.at(0, 0), t.at(3, 2));
        t.press(MouseButton::Left, from, 1, Modifiers::default());
        t.drag(MouseButton::Left, to);
        t.release(MouseButton::Left, to, 1);
        assert!(selected(&mut t).is_some());
        t.feed(gone);
        t.driver.capture();
        assert_eq!(selected(&mut t), None);
        t.take_sent();
        t.driver.keys("ctrl-c");
        assert_eq!(t.take_sent(), [b"\x03".to_vec()]);
        assert_eq!(t.clipboard().as_deref(), Some("before"));
        assert!(t.events.borrow().is_empty());
    }
}

/// AC-TERM-34: what an agent marked stays in a shell that marks nothing. There three clicks take the line, as they did before
/// the agent; where the shell marks its commands they take the output again.
#[test]
fn ac_term_34_an_agents_marks_are_no_commands() {
    let mut t = open();
    let target = |harness, marks| PasteTarget {
        marks,
        ..PasteTarget::new("native", "/bin/sh", false, None, harness, true)
    };
    t.feed("$ claude\r\n");
    t.set_target(target(Some(Harness::Claude), false));
    t.feed("\x1b]133;A\x07> hello\x1b]133;B\x07\r\n\x1b]133;C\x07an answer\r\n");
    t.set_target(target(None, false));
    t.feed("$ ls\r\none\r\ntwo\r\n$ ");
    assert_eq!(clicked(&mut t, (1, 4), 3).as_deref(), Some("one"));
    t.set_target(target(None, true));
    assert_eq!(
        clicked(&mut t, (1, 4), 3).as_deref(),
        Some("an answer\n$ ls\none\ntwo\n$")
    );
}

/// AC-TERM-36: the window's edge puts no line break into copied text, neither before a wide character that did not fit nor
/// after the window got another width; a line the program ended stays one.
#[test]
fn ac_term_36_copied_text_has_no_breaks_from_the_edge() {
    let mut t = open();
    let cols = usize::from(t.update(|v, _| v.grid().0));
    let long = format!("{}漢字 and {}", "a".repeat(cols - 1), "b c ".repeat(cols / 2));
    let long = long.trim_end();
    t.feed(&format!("{long}\r\nnext"));
    let (from, to) = (t.at(0, 0), t.at(3, 4));
    t.press(MouseButton::Left, from, 1, Modifiers::default());
    t.drag(MouseButton::Left, to);
    t.release(MouseButton::Left, to, 1);
    let text = selected(&mut t).expect("text");
    assert_eq!(text, format!("{long}\nnext"));
    t.driver.keys("ctrl-shift-c");
    assert_eq!(t.clipboard(), Some(text));
    assert_eq!(*t.events.borrow(), [TerminalEvent::Copied(true)]);
}

/// The button came up over another tab: back here a pointer without a button selects nothing, and a program that had the press
/// hears that it is over.
#[test]
fn a_press_that_ended_elsewhere_is_over() {
    let mut t = open();
    t.feed("one two three");
    let (from, to) = (t.at(1, 0), t.at(6, 0));
    let away = |t: &mut Term| {
        t.press(MouseButton::Left, from, 1, Modifiers::default());
        t.update(|v, cx| v.set_visible(false, cx));
        t.update(|v, cx| v.set_visible(true, cx));
        t.driver.capture();
        super::links::hover(t, (6, 0), Modifiers::default());
    };
    away(&mut t);
    assert_eq!(selected(&mut t), None);
    t.release(MouseButton::Left, to, 1);
    assert_eq!(selected(&mut t), None);

    t.feed("\x1b[?1002h\x1b[?1006h");
    t.take_sent();
    away(&mut t);
    assert_eq!(t.take_sent().concat(), b"\x1b[<0;2;1M\x1b[<0;7;1m");
}
