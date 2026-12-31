//! Output and zoom: hidden terminals parse without painting, output drains in 6 ms turns, an idle terminal arms
//! no timer, and terminal zoom (`Ctrl+wheel`, cell size).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AppContext as _, Modifiers};
use zookeepr_app::conn::mirror::ByteSource;
use zookeepr_app::ui::terminal_view::{TerminalEvent, TerminalView};
use zookeepr_app::vm::keymap::Keymap;
use zookeepr_app::vm::metrics::{TerminalFont, ZoomStep};

use super::{Capture, Term, open};
use crate::harness::case;

#[test]
fn ac_term_09_hidden_terminals_parse_but_never_paint() {
    case(
        "ac_term_09_hidden_terminals_parse_but_never_paint",
        Some("AC-TERM-09"),
        "term-view",
        "perf",
        || {
            let mut t = Term::open(1.0, (800.0, 200.0), Keymap::defaults(), true);
            let hidden = t.hidden.clone().expect("hidden");
            // Both painted while the window opened; from the hide on, only the visible one does.
            let paints = |t: &mut Term| {
                let (view, hidden) = (t.view.clone(), hidden.clone());
                t.driver
                    .cx
                    .update(|cx| (view.read(cx).paints(), hidden.read(cx).paints()))
            };
            let (visible_before, hidden_before) = paints(&mut t);
            let notified = t.notifies[1].get();
            t.feed_to(1, b"parsed while hidden");
            t.feed_to(0, b"shown");
            t.driver.capture();
            t.driver.capture();
            let (visible_paints, hidden_paints) = paints(&mut t);
            let hidden_text = t.driver.cx.update(|cx| hidden.read(cx).text(1).expect("text"));
            assert!(
                visible_paints >= visible_before + 2,
                "visible view painted {visible_paints}×"
            );
            assert_eq!(hidden_paints, hidden_before, "a hidden terminal painted");
            assert_eq!(hidden_text, "parsed while hidden");
            assert_eq!(t.notifies[1].get(), notified, "hidden output asked for a frame");
            // Shown again, it paints what it parsed.
            t.driver
                .cx
                .update(|cx| hidden.update(cx, |v, cx| v.set_visible(true, cx)));
            t.driver.capture();
            assert!(t.driver.cx.update(|cx| hidden.read(cx).paints()) > hidden_before);
        },
    );
}

/// A source that takes `ms` per chunk, so a turn runs out after a few.
struct Slow {
    left: Rc<Cell<usize>>,
    ms: u64,
}

impl ByteSource for Slow {
    fn next_chunk(&mut self) -> Option<Vec<u8>> {
        let left = self.left.get().checked_sub(1)?;
        self.left.set(left);
        std::thread::sleep(Duration::from_millis(self.ms));
        Some(b"x".to_vec())
    }
}

#[test]
fn term_view_output_drains_in_6_ms_turns() {
    case(
        "term_view_output_drains_in_6_ms_turns",
        None,
        "term-view",
        "perf",
        || {
            let mut t = open();
            let left = Rc::new(Cell::new(10));
            let source = Slow {
                left: left.clone(),
                ms: 2,
            };
            let window = t.driver.window;
            // A fresh view over the slow source, pumped once without running other tasks.
            let slow = t
                .driver
                .cx
                .update_window(window, |_, window, cx| {
                    cx.new(|cx| {
                        TerminalView::new(
                            Box::new(source),
                            Box::new(Capture::default()),
                            Keymap::defaults(),
                            window,
                            cx,
                        )
                        .expect("view")
                    })
                })
                .expect("window");
            t.driver.cx.update(|cx| slow.update(cx, |v, cx| v.pump(cx)));
            let taken = 10 - left.get();
            assert!((1..=3).contains(&taken), "one turn took {taken} chunks of 2 ms");
            t.driver.cx.run_until_parked();
            assert_eq!(left.get(), 0, "the rest drains on later turns");
            let text = t.driver.cx.update(|cx| slow.read(cx).text(1).expect("text"));
            assert_eq!(text, "x".repeat(10));
        },
    );
}

#[test]
fn term_view_delivered_output_parses_in_turns_with_input_between() {
    case(
        "term_view_delivered_output_parses_in_turns_with_input_between",
        Some("AC-PERF-09"),
        "term-view",
        "perf",
        || {
            let mut t = open();
            let left = Rc::new(Cell::new(10));
            let source = Slow {
                left: left.clone(),
                ms: 2,
            };
            let window = t.driver.window;
            let slow = t
                .driver
                .cx
                .update_window(window, |_, window, cx| {
                    cx.new(|cx| {
                        TerminalView::new(
                            Box::new(source),
                            Box::new(Capture::default()),
                            Keymap::defaults(),
                            window,
                            cx,
                        )
                        .expect("view")
                    })
                })
                .expect("window");
            // A batch of stream frames announces output twice in one task: nothing is parsed inside it.
            t.driver.cx.update(|cx| {
                slow.update(cx, |v, cx| {
                    v.queue_pump(cx);
                    v.queue_pump(cx);
                })
            });
            assert_eq!(left.get(), 10, "delivering output parsed it inline");
            let executor = t.driver.cx.background_executor().clone();
            let dispatcher = executor.dispatcher().as_test().expect("test dispatcher");
            while left.get() == 10 {
                assert!(dispatcher.tick(false), "no turn was queued");
            }
            assert!(left.get() > 0, "one turn parsed everything");
            // A key typed between turns reaches the PTY before the rest of the output is parsed.
            let keystroke = gpui::Keystroke::parse("a").expect("keystroke");
            t.driver
                .cx
                .update_window(window, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .expect("dispatch");
            assert_eq!(t.take_sent(), [b"a".to_vec()]);
            assert!(left.get() > 0, "the key waited for the whole backlog");
            t.driver.cx.run_until_parked();
            assert_eq!(left.get(), 0);
            let text = t.driver.cx.update(|cx| slow.read(cx).text(1).expect("text"));
            assert_eq!(text, "x".repeat(10));
        },
    );
}

#[test]
fn ac_term_03_an_idle_terminal_arms_no_timer() {
    case(
        "ac_term_03_an_idle_terminal_arms_no_timer",
        Some("AC-TERM-03"),
        "term-view",
        "perf",
        || {
            let mut t = open();
            t.feed("$ ");
            t.driver.capture();
            assert!(!t.driver.advance_to_next_timer(), "an idle terminal armed a timer");
        },
    );
}

#[test]
fn ac_a11y_09_terminal_zoom_changes_the_cell_size() {
    case(
        "ac_a11y_09_terminal_zoom_changes_the_cell_size",
        Some("AC-A11Y-09"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let (_, before) = t.geometry();
            let grid = t.driver.cx.update(|cx| t.view.read(cx).grid());
            t.update(|v, cx| v.set_font(TerminalFont::DEFAULT, ZoomStep::DEFAULT.zoom_in(), cx));
            t.driver.capture();
            let (_, after) = t.geometry();
            assert!(after.0 > before.0 && after.1 > before.1, "{before:?} -> {after:?}");
            let zoomed = t.driver.cx.update(|cx| t.view.read(cx).grid());
            assert!(zoomed.0 < grid.0, "{grid:?} -> {zoomed:?}");
            assert_eq!(t.capture.resizes.borrow().last(), Some(&zoomed));
        },
    );
}

/// `Ctrl+wheel` asks the host to zoom (a notch is three lines) and never scrolls or reaches the program, even
/// one that tracks the mouse.
#[test]
fn ctrl_wheel_asks_to_zoom_and_never_scrolls() {
    case(
        "ctrl_wheel_asks_to_zoom_and_never_scrolls",
        Some("AC-A11Y-09"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?1000h");
            t.driver.capture();
            let ctrl = Modifiers {
                control: true,
                ..Modifiers::default()
            };
            t.wheel_with(3.0, ctrl);
            t.wheel_with(-6.0, ctrl);
            t.wheel_with(1.5, ctrl);
            assert_eq!(
                *t.events.borrow(),
                [TerminalEvent::Zoom(1), TerminalEvent::Zoom(-2)],
                "half a notch waits for the other half"
            );
            assert!(t.take_sent().is_empty(), "Ctrl+wheel reached the program");
            // Without Ctrl the program gets its wheel report.
            t.wheel(1.0);
            assert!(!t.take_sent().is_empty());
        },
    );
}

/// A key that changes nothing on the screen asks for no frame: the echo is the next one, not held up by a frame before
/// it. One that ends a selection or leaves the scrollback shows that at once.
#[test]
fn a_typed_key_draws_nothing_until_its_echo() {
    case(
        "a_typed_key_draws_nothing_until_its_echo",
        None,
        "term-view",
        "perf",
        || {
            let mut t = open();
            t.feed(&"line\r\n".repeat(100));
            t.driver.keys("a");
            let notified = |t: &Term| t.notifies[0].get();
            let before = notified(&t);
            t.driver.keys("b");
            t.driver.type_text("c");
            assert_eq!(t.take_sent(), [b"a".to_vec(), b"b".to_vec(), b"c".to_vec()]);
            assert_eq!(notified(&t), before, "nothing on the screen changed");
            t.feed("bc");
            assert_eq!(notified(&t), before + 1, "the echo");

            t.wheel(3.0);
            t.driver.layout();
            let scrolled = notified(&t);
            assert!(scrolled > before + 1);
            t.driver.keys("d");
            assert_eq!(notified(&t), scrolled + 1, "back to the output");
            t.driver.keys("e");
            assert_eq!(notified(&t), scrolled + 1);
        },
    );
}
