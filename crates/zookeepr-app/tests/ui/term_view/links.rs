//! Links in the terminal (AC-TERM-14, AC-TERM-15): what Ctrl and the pointer show, and what a click opens.

use gpui::{Modifiers, ModifiersChangedEvent, MouseButton, MouseMoveEvent, PlatformInput};
use zookeepr_app::ui::terminal_view::TerminalEvent;

use super::{Term, cells, open};
use crate::harness::{Backend, Spec, case, render::Shot};

const CTRL: Modifiers = Modifiers {
    control: true,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

fn hover(t: &mut Term, (col, row): (usize, usize), modifiers: Modifiers) {
    let position = t.at(col, row);
    t.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button: None,
        modifiers,
    }));
}

fn hold(t: &mut Term, modifiers: Modifiers) {
    t.dispatch(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
        modifiers,
        ..Default::default()
    }));
}

/// The addresses asked for since the last call.
fn opened(t: &mut Term) -> Vec<String> {
    let events = std::mem::take(&mut *t.events.borrow_mut());
    let url = |e| match e {
        TerminalEvent::OpenLink(url) => Some(url),
        _ => None,
    };
    events.into_iter().filter_map(url).collect()
}

fn ctrl_click(t: &mut Term, (col, row): (usize, usize), clicks: usize) -> Vec<String> {
    let at = t.at(col, row);
    t.press(MouseButton::Left, at, clicks, CTRL);
    t.release(MouseButton::Left, at, clicks);
    opened(t)
}

/// Cells `cols` of `row` have a line under them, or not. A backend without pixels (Windows' CI) checks the rest of a test.
fn underlined(t: &mut Term, cols: (usize, usize), row: usize, want: bool) {
    let shot = t.driver.capture();
    if Backend::selected().has_pixels() {
        let (x0, y0, x1, y1) = cells(t, &shot, cols, row);
        assert_eq!(
            (y0..y1).any(|y| line(&shot, x0, x1, y)),
            want,
            "row {row}, cells {cols:?}"
        );
    }
}

fn line(shot: &Shot, x0: u32, x1: u32, y: u32) -> bool {
    let fg = Spec::get().color("fg");
    (x0..x1).all(|x| shot.pixel(x, y).max_channel_delta(fg) <= 8)
}

/// AC-TERM-14: Ctrl underlines the address under the pointer over its wrapped rows, wherever the focus is; a click
/// opens it, also one the program would get, and without Ctrl everything stays as it was.
#[test]
fn ac_term_14_ctrl_click_opens_the_address_under_the_pointer() {
    case(
        "ac_term_14_ctrl_click_opens_the_address_under_the_pointer",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let cols = usize::from(t.update(|v, _| v.grid().0));
            let url = format!("https://a.example/{}", "x".repeat(cols));
            t.feed(&format!(
                "ab {url}, end\r\n漢字 http://b.example/ü 漢字\r\nfile:///etc/passwd"
            ));
            let last = 3 + url.len() - cols;

            hover(&mut t, (6, 0), Modifiers::default());
            underlined(&mut t, (3, 8), 0, false);
            t.focus_host();
            hold(&mut t, CTRL);
            for (cells, row, want) in [
                ((3, cols), 0, true),
                ((0, last), 1, true),
                ((0, 3), 0, false),
                ((last, last + 1), 1, false),
            ] {
                underlined(&mut t, cells, row, want);
            }
            hold(&mut t, Modifiers::default());
            underlined(&mut t, (3, cols), 0, false);

            assert_eq!(ctrl_click(&mut t, (2, 1), 1), [url]);
            assert_eq!(ctrl_click(&mut t, (8, 2), 1), ["http://b.example/ü"]);
            // A second click of a double click opens nothing more; blank cells and other schemes open nothing.
            assert_eq!(ctrl_click(&mut t, (8, 2), 2), [""; 0]);
            assert_eq!(ctrl_click(&mut t, (1, 0), 1), [""; 0]);
            assert_eq!(ctrl_click(&mut t, (9, 3), 1), [""; 0]);
            // A press dragged off the address, and a click without Ctrl.
            let (on, off) = (t.at(8, 2), t.at(1, 0));
            t.press(MouseButton::Left, on, 1, CTRL);
            t.release(MouseButton::Left, off, 1);
            t.click(MouseButton::Left, 8, 2, 1);
            assert_eq!(opened(&mut t), [""; 0]);

            // A program that has the mouse gets every click but the one that opens.
            t.feed("\x1b[?1000h\x1b[?1006h");
            t.take_sent();
            assert_eq!(ctrl_click(&mut t, (8, 2), 1), ["http://b.example/ü"]);
            assert!(t.take_sent().is_empty());
            assert_eq!(ctrl_click(&mut t, (1, 0), 1), [""; 0]);
            assert_eq!(t.take_sent().concat(), b"\x1b[<16;2;1M\x1b[<0;2;1m");
        },
    );
}

/// AC-TERM-14: the link follows what the screen shows while Ctrl is held: new output, a scroll, another row.
#[test]
fn ac_term_14_the_underline_follows_the_screen() {
    case(
        "ac_term_14_the_underline_follows_the_screen",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://a.example/1");
            hover(&mut t, (4, 0), CTRL);
            underlined(&mut t, (0, 19), 0, true);
            t.feed("\r\x1b[Kplain text here ok");
            underlined(&mut t, (0, 5), 0, false);
            t.feed("\rhttps://b.example/2");
            underlined(&mut t, (0, 19), 0, true);
            assert_eq!(ctrl_click(&mut t, (4, 0), 1), ["https://b.example/2"]);
            // Scrolled away, then back.
            t.feed(&"\r\n".repeat(30));
            underlined(&mut t, (0, 19), 0, false);
            t.driver.capture();
            t.update(|v, cx| v.scroll_step(zookeepr_app::vm::scroll_step::ScrollStep::Top, cx));
            underlined(&mut t, (0, 19), 0, true);
            // Moving along one link asks for no frame.
            let before = t.notifies[0].get();
            for col in [5, 6, 7] {
                hover(&mut t, (col, 0), CTRL);
            }
            assert_eq!(t.notifies[0].get(), before);
            hover(&mut t, (30, 0), CTRL);
            assert_eq!(t.notifies[0].get(), before + 1);
            // Without Ctrl, and without a link, the pointer asks for none at all.
            hover(&mut t, (31, 0), Modifiers::default());
            hover(&mut t, (4, 0), Modifiers::default());
            assert_eq!(t.notifies[0].get(), before + 1);
        },
    );
}

/// AC-TERM-15: an OSC 8 link whose text is not its address tells the address, and opens only once that was on the
/// screen; one that shows its address opens at once, and one to another scheme never.
#[test]
fn ac_term_15_a_link_with_another_text_tells_its_address_first() {
    case(
        "ac_term_15_a_link_with_another_text_tells_its_address_first",
        Some("AC-TERM-15"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let link = |url: &str, text: &str| format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\");
            t.feed(&link("https://evil.example/login", "https://good.example"));
            t.feed("\r\n");
            t.feed(&link("https://good.example/", "https://good.example"));
            t.feed("\r\n");
            t.feed(&link("file:///etc/passwd", "https://good.example"));
            let tip = |t: &mut Term| {
                t.driver.capture();
                t.driver
                    .text_dump()
                    .flow()
                    .iter()
                    .any(|l| l.contains("https://evil.example/login"))
            };

            // A click that arrives before any frame showed the address opens nothing.
            let at = t.at(4, 0);
            t.driver
                .cx
                .update_window(t.driver.window, |_, window, cx| {
                    for event in [
                        PlatformInput::MouseDown(gpui::MouseDownEvent {
                            button: MouseButton::Left,
                            position: at,
                            modifiers: CTRL,
                            click_count: 1,
                            first_mouse: false,
                        }),
                        PlatformInput::MouseUp(gpui::MouseUpEvent {
                            button: MouseButton::Left,
                            position: at,
                            modifiers: CTRL,
                            click_count: 1,
                        }),
                    ] {
                        window.dispatch_event(event, cx);
                    }
                })
                .expect("dispatch");
            t.driver.cx.run_until_parked();
            assert_eq!(opened(&mut t), [""; 0]);

            hover(&mut t, (4, 0), CTRL);
            assert!(tip(&mut t), "the tooltip tells the address");
            assert_eq!(ctrl_click(&mut t, (4, 0), 1), ["https://evil.example/login"]);
            hover(&mut t, (4, 1), CTRL);
            assert!(!tip(&mut t));
            assert_eq!(ctrl_click(&mut t, (4, 1), 1), ["https://good.example/"]);
            assert_eq!(ctrl_click(&mut t, (4, 2), 1), [""; 0]);
        },
    );
}
