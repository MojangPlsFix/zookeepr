//! Names of files as links (AC-TERM-37) and the right click on a link (AC-TERM-38).

use std::time::Duration;

use gpui::{Modifiers, MouseButton};
use zookeepr_app::{ui::terminal_view::TerminalEvent, vm::links::Opens};
use zookeepr_proto::terminal::LocatedFile;

use super::{
    Term,
    links::{CTRL, HINT, PLAIN, hover, tells, underlined},
    open,
};
use crate::harness::case;

fn events(t: &mut Term) -> Vec<TerminalEvent> {
    std::mem::take(&mut *t.events.borrow_mut())
}

/// The names asked about since the last call.
fn asked(t: &mut Term) -> Vec<Vec<String>> {
    let names = |e| match e {
        TerminalEvent::Locate(names) => Some(names),
        _ => None,
    };
    events(t).into_iter().filter_map(names).collect()
}

fn rest(t: &mut Term) {
    t.driver.advance(Duration::from_millis(80));
}

/// The core's answer: the `at`-th of `names` is the file `path`.
fn answer(t: &mut Term, names: &[&str], found: Option<(usize, &str)>) {
    let names = names.iter().map(|name| (*name).to_owned()).collect();
    let file = found.map(|(name, path)| LocatedFile {
        name,
        path: path.to_owned(),
    });
    t.update(|v, cx| v.located(names, file, cx));
    t.driver.capture();
}

/// Only what the core knows is a link: it is underlined with its line, opens there by Ctrl+click, and text that names nothing
/// stays text. A pointer on its way asks nothing, and a text is asked about once.
#[test]
fn ac_term_37_the_name_of_a_file_that_exists_is_a_link() {
    case(
        "ac_term_37_the_name_of_a_file_that_exists_is_a_link",
        Some("AC-TERM-37"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("error at a.rs:12:5 gone.rs end\r\n\x1b]8;;file://box/w/src/b.rs#L7\x1b\\here\x1b]8;;\x1b\\");
            hover(&mut t, (10, 0), PLAIN);
            assert!(asked(&mut t).is_empty(), "the pointer is on its way");
            rest(&mut t);
            assert_eq!(asked(&mut t), [["a.rs"]]);
            underlined(&mut t, (9, 18), 0, false);
            answer(&mut t, &["a.rs"], Some((0, "src/a.rs")));
            underlined(&mut t, (9, 18), 0, true);
            underlined(&mut t, (18, 26), 0, false);
            assert!(tells(&mut t, HINT));
            let at = t.at(17, 0);
            t.press(MouseButton::Left, at, 1, CTRL);
            t.release(MouseButton::Left, at, 1);
            let file = |path: &str, line| TerminalEvent::OpenFile {
                path: path.to_owned(),
                line: Some(line),
            };
            assert_eq!(events(&mut t), [file("src/a.rs", 12)]);

            hover(&mut t, (20, 0), CTRL);
            t.driver.advance(Duration::ZERO);
            assert_eq!(asked(&mut t), [["gone.rs"]], "with Ctrl at once");
            answer(&mut t, &["gone.rs"], None);
            underlined(&mut t, (19, 26), 0, false);
            let at = t.at(20, 0);
            t.press(MouseButton::Left, at, 1, CTRL);
            t.release(MouseButton::Left, at, 1);
            hover(&mut t, (21, 0), CTRL);
            hover(&mut t, (12, 0), CTRL);
            rest(&mut t);
            assert_eq!(events(&mut t), [], "both are known");
            underlined(&mut t, (9, 18), 0, true);

            // A program's own link to a file.
            hover(&mut t, (1, 1), PLAIN);
            rest(&mut t);
            assert_eq!(asked(&mut t), [["/w/src/b.rs"]]);
            answer(&mut t, &["/w/src/b.rs"], Some((0, "src/b.rs")));
            assert!(tells(&mut t, "src/b.rs:7"));
            let at = t.at(2, 1);
            t.press(MouseButton::Left, at, 1, CTRL);
            t.release(MouseButton::Left, at, 1);
            assert_eq!(events(&mut t), [file("src/b.rs", 7)]);
        },
    );
}

/// A right click on a link asks for its menu, also before the core said that it is a file; anywhere else it does nothing, and
/// a program that has the mouse gets it, but for Shift.
#[test]
fn ac_term_38_a_right_click_on_a_link_opens_its_menu() {
    let mut t = open();
    t.feed("see https://a.example/x or a.rs:3 end");
    let url = || TerminalEvent::LinkMenu(Opens::Address("https://a.example/x".into()));
    t.click(MouseButton::Right, 8, 0, 1);
    assert_eq!(events(&mut t), [url()]);
    t.click(MouseButton::Right, 28, 0, 1);
    t.driver.advance(Duration::ZERO);
    assert_eq!(asked(&mut t), [["a.rs"]]);
    answer(&mut t, &["a.rs"], Some((0, "src/a.rs")));
    let file = Opens::File {
        path: "src/a.rs".into(),
        line: Some(3),
    };
    assert_eq!(events(&mut t), [TerminalEvent::LinkMenu(file)]);
    t.click(MouseButton::Right, 35, 0, 1);
    t.driver.advance(Duration::ZERO);
    assert_eq!(asked(&mut t), [["end"]]);
    answer(&mut t, &["end"], None);
    assert_eq!(events(&mut t), []);
    assert_eq!(t.update(|v, _| v.selection_text().unwrap()), None);

    t.feed("\x1b[?1000h\x1b[?1006h");
    t.click(MouseButton::Right, 8, 0, 1);
    assert_eq!(events(&mut t), []);
    assert_eq!(t.take_sent().len(), 2, "the program's");
    let at = t.at(8, 0);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    t.press(MouseButton::Right, at, 1, shift);
    assert_eq!(events(&mut t), [url()]);
    assert!(t.take_sent().is_empty());
}

/// AC-TERM-38: the menu waits for the answer about what was clicked. One about a text the pointer rested on before, which
/// comes late, neither opens it nor uses it up.
#[test]
fn ac_term_38_a_late_answer_leaves_the_menu_to_the_text_clicked() {
    let mut t = open();
    t.feed("one.rs and two.rs");
    hover(&mut t, (2, 0), PLAIN);
    rest(&mut t);
    assert_eq!(asked(&mut t), [["one.rs"]]);
    t.click(MouseButton::Right, 13, 0, 1);
    t.driver.advance(Duration::ZERO);
    assert_eq!(asked(&mut t), [["two.rs"]]);
    answer(&mut t, &["one.rs"], Some((0, "one.rs")));
    assert_eq!(events(&mut t), []);
    answer(&mut t, &["two.rs"], Some((0, "two.rs")));
    let two = Opens::File {
        path: "two.rs".into(),
        line: None,
    };
    assert_eq!(events(&mut t), [TerminalEvent::LinkMenu(two)]);
}
