//! What a double and a triple click select, and how it is copied (AC-TERM-33, 34, 36).

use gpui::{Modifiers, MouseButton};
use zookeepr_app::ui::terminal_view::TerminalEvent;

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
