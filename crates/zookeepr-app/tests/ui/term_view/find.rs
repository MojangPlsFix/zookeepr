//! Find in the terminal (AC-TERM-17 to 19): the line over the terminal, its marks, steps and focus.

use std::time::Duration;

use zookeepr_app::{icons::Icon, ui::theme};
use zookeepr_vt::text::Scrollbar;

use super::scrolling::{finger, frame, smooth};
use super::{Term, cells, is, open, rgb};
use crate::harness::{Backend, Spec, case, render::Shot};

fn numbered(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\r\n")).collect()
}

fn open_find(t: &mut Term) {
    t.ime(|v, window, cx| v.open_find(window, cx));
    t.driver.capture();
}

/// The count as the last frame showed it.
fn count(t: &mut Term) -> Option<String> {
    t.driver.capture();
    t.update(|v, _| v.find_count().map(str::to_owned))
}

fn offset(t: &mut Term) -> u64 {
    let bar: Scrollbar = t.update(|v, _| v.scrollbar().expect("scrollbar"));
    bar.offset
}

/// Cell `col` of `row` has the fill of a mark, or not, seen at its bottom left corner inside an outline. A backend without
/// pixels (Windows' CI) checks the rest of a test.
fn marked(t: &mut Term, col: usize, row: usize, want: bool) {
    let shot = t.driver.capture();
    if Backend::selected().has_pixels() {
        let (x, _, _, y) = cells(t, &shot, (col, col + 1), row);
        let fill = is(&shot, x + 1, y - 2, rgb(theme::INPUT_SELECTION));
        assert_eq!(fill, want, "row {row}, cell {col}");
    }
}

/// AC-TERM-17: typing marks the matches and says how many, Enter goes to older ones and Shift+Enter back, Escape closes
/// the line and gives the terminal its focus back. No key of the line reaches the program.
#[test]
fn ac_term_17_find_marks_counts_steps_and_closes() {
    case(
        "ac_term_17_find_marks_counts_steps_and_closes",
        Some("AC-TERM-17"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(&numbered(100));
            let bottom = offset(&mut t);
            assert_eq!(count(&mut t), None);
            open_find(&mut t);
            assert_eq!(count(&mut t).as_deref(), Some(""));
            t.driver.type_text("LINE 9");
            assert_eq!(count(&mut t).as_deref(), Some("11 matches"));
            assert_eq!(offset(&mut t), bottom, "typing does not scroll");
            // The row above the empty last one is line 100, the one above that line 99.
            let rows = usize::from(t.update(|v, _| v.grid().1));
            for (col, row, want) in [
                (0, rows - 3, true),
                (5, rows - 3, true),
                (6, rows - 3, false),
                (0, rows - 2, false),
            ] {
                marked(&mut t, col, row, want);
            }

            t.driver.keys("enter");
            assert_eq!(count(&mut t).as_deref(), Some("1 of 11"));
            t.driver.keys("shift-enter");
            assert_eq!(count(&mut t).as_deref(), Some("11 of 11"));
            // Line 9 is row 8 of the scrollback: in view now, away from the line over the terminal.
            assert!((1..8).contains(&offset(&mut t)), "{}", offset(&mut t));
            t.driver.keys("enter");
            assert_eq!(count(&mut t).as_deref(), Some("1 of 11"));

            // The arrows step as they point.
            for (key, want) in [("up", "2 of 11"), ("up", "3 of 11"), ("down", "2 of 11")] {
                t.driver.keys(key);
                assert_eq!(count(&mut t).as_deref(), Some(want), "{key}");
            }

            t.driver.type_text("x");
            assert_eq!(count(&mut t).as_deref(), Some("No matches"));
            open_find(&mut t);
            t.driver.type_text("line 9");
            assert_eq!(count(&mut t).as_deref(), Some("11 matches"));
            assert!(t.take_sent().is_empty(), "the program got a key of the line");

            t.driver.keys("escape");
            assert_eq!(count(&mut t), None);
            marked(&mut t, 0, 3, false);
            assert!(t.take_sent().is_empty());
            t.driver.keys("a escape");
            assert_eq!(t.take_sent(), [b"a".to_vec(), b"\x1b".to_vec()]);
        },
    );
}

/// AC-TERM-17: the buttons beside the count step like the keys their tooltips name. A click leaves the focus in the
/// field, `Tab` reaches them, and without a match they are off: no stop, and a click does nothing.
#[test]
fn ac_term_17_the_buttons_step_by_pointer_and_keyboard() {
    case(
        "ac_term_17_the_buttons_step_by_pointer_and_keyboard",
        Some("AC-TERM-17"),
        "term-view",
        "interact, probe",
        || {
            const OLDER: &str = "term.find.older";
            const NEWER: &str = "term.find.newer";
            let mut t = open();
            t.feed(&numbered(9));
            open_find(&mut t);
            let focus = |t: &mut Term| t.driver.capture().focus().map(str::to_owned);
            let tab = |t: &mut Term, back: bool| {
                t.ime(|_, window, cx| {
                    if back {
                        window.focus_prev(cx)
                    } else {
                        window.focus_next(cx)
                    }
                });
            };
            let looks = |t: &mut Term, id: &str, token: &str| {
                let shot = t.driver.capture();
                let icon = if id == OLDER {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                };
                let inked = |shot: &Shot| shot.icons_inked(&[(id, icon, 16.0)], Spec::get().color(token));
                assert!(!shot.backend.has_pixels() || inked(&shot), "{id} is not {token}");
            };

            // Nothing to step through.
            t.driver.type_text("nothing");
            assert_eq!(count(&mut t).as_deref(), Some("No matches"));
            for id in [OLDER, NEWER] {
                looks(&mut t, id, "disabled");
                t.driver.click(id);
                assert_eq!(count(&mut t).as_deref(), Some("No matches"));
                assert_eq!(focus(&mut t).as_deref(), Some("term.find.input"));
            }
            tab(&mut t, false);
            assert_eq!(focus(&mut t).as_deref(), Some("term.find.input"), "the only stop");

            open_find(&mut t);
            t.driver.type_text("line");
            for (id, want) in [(OLDER, "1 of 9"), (OLDER, "2 of 9"), (NEWER, "1 of 9")] {
                looks(&mut t, id, "muted");
                t.driver.click(id);
                assert_eq!(count(&mut t).as_deref(), Some(want), "{id}");
            }
            // The field still has the keys, and the text.
            assert_eq!(focus(&mut t).as_deref(), Some("term.find.input"));
            t.driver.type_text(" 7");
            assert_eq!(count(&mut t).as_deref(), Some("1 match"));
            open_find(&mut t);
            t.driver.type_text("line");

            for (id, tip) in [
                (OLDER, "Older match  Up, Enter"),
                (NEWER, "Newer match  Down, Shift+Enter"),
            ] {
                t.driver.hover(id).advance(Duration::from_millis(600));
                assert!(t.driver.text_dump().has(tip), "{:?}", t.driver.text_dump().strings());
            }

            // By keyboard: field, older, newer, and back.
            for (back, want) in [(false, OLDER), (false, NEWER), (true, OLDER)] {
                tab(&mut t, back);
                assert_eq!(focus(&mut t).as_deref(), Some(want));
            }
            for (key, want) in [("enter", "1 of 9"), ("space", "2 of 9"), ("up", "3 of 9")] {
                t.driver.keys(key);
                assert_eq!(count(&mut t).as_deref(), Some(want), "{key}");
            }
            tab(&mut t, false);
            t.driver.keys("enter");
            assert_eq!(count(&mut t).as_deref(), Some("2 of 9"));
            assert!(t.take_sent().is_empty(), "the program got a key of the line");
            t.driver.keys("escape");
            assert_eq!(count(&mut t), None);
            t.driver.keys("a");
            assert_eq!(t.take_sent(), [b"a".to_vec()]);
        },
    );
}

/// AC-TERM-17: a click in the terminal gives it the keys while the line stays; the action goes back into the line with
/// its text selected.
#[test]
fn ac_term_17_the_terminal_takes_the_focus_beside_an_open_line() {
    case(
        "ac_term_17_the_terminal_takes_the_focus_beside_an_open_line",
        Some("AC-TERM-17"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(&numbered(3));
            open_find(&mut t);
            t.driver.type_text("line");
            t.click(gpui::MouseButton::Left, 2, 6, 1);
            t.driver.keys("escape b");
            assert_eq!(t.take_sent(), [b"\x1b".to_vec(), b"b".to_vec()]);
            assert_eq!(count(&mut t).as_deref(), Some("3 matches"));
            // A press on the line is not one in the terminal behind it.
            t.driver.click("term.find.count");
            t.driver.keys("c");
            assert_eq!(t.take_sent(), [b"c".to_vec()]);
            open_find(&mut t);
            t.driver.type_text("2");
            assert_eq!(count(&mut t).as_deref(), Some("1 match"));
            assert!(t.take_sent().is_empty());
        },
    );
}

/// AC-TERM-18: a full scrollback is read in turns with input between them, steps wait for it, and the marks follow new
/// output, a hidden view and a new mirror.
#[test]
fn ac_term_18_a_search_reads_in_turns_and_follows_the_output() {
    case(
        "ac_term_18_a_search_reads_in_turns_and_follows_the_output",
        Some("AC-TERM-18"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(&numbered(9_000));
            open_find(&mut t);
            // Two keys with no turn between them: the step waits until all of it is read.
            let view = t.view.clone();
            for key in ["l", "shift-enter"] {
                t.driver
                    .cx
                    .update_window(t.driver.window, |_, window, cx| {
                        window.dispatch_keystroke(gpui::Keystroke::parse(key).expect("a key"), cx);
                    })
                    .expect("dispatch");
            }
            let first = t.driver.cx.update(|cx| view.read(cx).find_count().map(str::to_owned));
            let first = first.expect("the line is open");
            let found: usize = first.split(' ').next().and_then(|n| n.parse().ok()).expect("a count");
            assert!(
                (1..2_000).contains(&found),
                "{first}: a page or two before any turn ran"
            );
            t.driver.cx.run_until_parked();
            assert_eq!(count(&mut t).as_deref(), Some("9000 of 9000"), "the oldest one");
            t.feed("line 9001\r\n");
            assert_eq!(count(&mut t).as_deref(), Some("9001 of 9001"));

            t.update(|v, cx| v.set_visible(false, cx));
            t.feed("line 9002\r\n");
            t.update(|v, cx| v.set_visible(true, cx));
            assert_eq!(count(&mut t).as_deref(), Some("9002 matches"));

            t.update(|v, cx| v.begin_paint(40, 10, cx).expect("begin paint"));
            t.feed("line a\r\nline b\r\n");
            t.update(|v, cx| v.end_paint(cx));
            assert_eq!(count(&mut t).as_deref(), Some("2 matches"));
        },
    );
}

/// AC-TERM-19: over a full-screen program, which has no history, the line finds in the screen only and says so.
#[test]
fn ac_term_19_a_full_screen_program_is_searched_on_its_screen() {
    case(
        "ac_term_19_a_full_screen_program_is_searched_on_its_screen",
        Some("AC-TERM-19"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(&numbered(50));
            t.feed("\x1b[?1049h\x1b[Hone line");
            open_find(&mut t);
            let shown = |t: &mut Term| {
                t.driver.capture();
                t.driver.text_dump().flow()
            };
            assert!(shown(&mut t).iter().any(|l| l.contains("Find on this screen")));
            t.driver.type_text("line");
            assert_eq!(count(&mut t).as_deref(), Some("1 match"));
            t.driver.type_text(" 7");
            assert_eq!(count(&mut t).as_deref(), Some("Not on this screen"));
            t.feed("\x1b[?1049l");
            assert_eq!(count(&mut t).as_deref(), Some("1 match"));
        },
    );
}

/// AC-TERM-17: the Escape that closes the line is the line's until it is up, also in a terminal that reports releases,
/// and the view stays at the match it was closed on.
#[test]
fn ac_term_17_the_closing_escape_never_reaches_the_program() {
    case(
        "ac_term_17_the_closing_escape_never_reaches_the_program",
        Some("AC-TERM-17"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(&numbered(100));
            // win32-input mode, as ConPTY sets it.
            t.feed("\x1b[?9001h");
            open_find(&mut t);
            t.driver.type_text("line 9").keys("shift-enter");
            let at = offset(&mut t);
            assert!(at < 10, "{at}");
            let escape = gpui::Keystroke::parse("escape").expect("a key");
            // Held down: the press closes the line, its repeats come to the terminal.
            for _ in 0..3 {
                t.dispatch(gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                    keystroke: escape.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }));
            }
            t.dispatch(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: escape }));
            assert!(t.take_sent().is_empty());
            assert_eq!(offset(&mut t), at);
            // The next one is the program's, press and release.
            t.driver.keys("escape");
            assert_eq!(t.take_sent().len(), 2);
        },
    );
}

/// The release of a key whose press went elsewhere (a palette closed by Escape) types nothing: the view stays where it
/// was scrolled to.
#[test]
fn ac_term_08_a_key_release_alone_does_not_scroll() {
    case(
        "ac_term_08_a_key_release_alone_does_not_scroll",
        Some("AC-TERM-08"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(&numbered(100));
            t.feed("\x1b[?9001h");
            t.update(|v, cx| v.scroll_step(zookeepr_app::vm::scroll_step::ScrollStep::Top, cx));
            let keystroke = gpui::Keystroke::parse("escape").expect("a key");
            t.dispatch(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }));
            assert_eq!(offset(&mut t), 0);
        },
    );
}

/// AC-TERM-18: the marks are right in every frame of a view that moves by pixels, also in the row its bottom edge cuts.
#[test]
fn ac_term_18_marks_follow_a_scroll_by_pixels() {
    let mut t = smooth();
    open_find(&mut t);
    t.driver.type_text("line 4");
    t.driver.capture();
    let rows = usize::from(t.update(|v, _| v.grid().1));
    // `line 4`, `line 40` to `line 49`; a line stands in the row of its number.
    let matches = |row: u64| row == 4 || (40..50).contains(&row);
    let right = |t: &mut Term, last: usize| {
        for row in 2..last {
            let line = offset(t) + row as u64;
            marked(t, 1, row, matches(line));
        }
    };
    let (_, (_, cell)) = t.geometry();
    finger(&mut t, cell * 17.0 - 12.0);
    // The edge leaves 12 px of the last one, line 45.
    for by in [0.0, 2.0, -1.0, -5.0 * cell] {
        finger(&mut t, by);
        let edge = usize::from(t.update(|v, _| v.cut()) > 4.0);
        right(&mut t, rows);
        let shot = t.driver.capture();
        if edge == 1 && Backend::selected().has_pixels() {
            let (x, y, _, _) = cells(&mut t, &shot, (1, 2), rows);
            let fill = is(&shot, x + 1, y + 1, rgb(theme::INPUT_SELECTION));
            assert_eq!(fill, matches(offset(&mut t) + rows as u64), "the cut row");
        }
    }
    t.wheel(6.0);
    for _ in 0..4 {
        frame(&mut t, 20);
        right(&mut t, rows);
    }
}
