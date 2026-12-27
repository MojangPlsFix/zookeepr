//! Links in the terminal (AC-TERM-14, AC-TERM-15): what the pointer and Ctrl show, and what a click opens.

use gpui::{
    EntityInputHandler as _, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput,
};
use zookeepr_app::ui::terminal_view::TerminalEvent;

use super::{Term, cells, open};
use crate::harness::{Backend, Spec, case, render::Shot};

pub(super) const CTRL: Modifiers = Modifiers {
    control: true,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
pub(super) const PLAIN: Modifiers = Modifiers { control: false, ..CTRL };
pub(super) const HINT: &str = "Ctrl+click to open";

pub(super) fn hover(t: &mut Term, (col, row): (usize, usize), modifiers: Modifiers) {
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

/// Whether a tooltip on the screen has `address`.
pub(super) fn tells(t: &mut Term, address: &str) -> bool {
    t.driver.capture();
    t.driver.text_dump().flow().iter().any(|l| l.contains(address))
}

pub(super) fn ctrl_click(t: &mut Term, (col, row): (usize, usize), clicks: usize) -> Vec<String> {
    let at = t.at(col, row);
    t.press(MouseButton::Left, at, clicks, CTRL);
    t.release(MouseButton::Left, at, clicks);
    opened(t)
}

/// Cells `cols` of `row` have a line under them, or not. A backend without pixels (Windows' CI) checks the rest of a test.
pub(super) fn underlined(t: &mut Term, cols: (usize, usize), row: usize, want: bool) {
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

/// AC-TERM-14: the address under the pointer is underlined over its wrapped rows and says how to open it, with Ctrl and
/// without, wherever the focus is; Ctrl+click opens it, also one the program would get, and every other click goes where
/// it went.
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

            t.focus_host();
            hover(&mut t, (6, 0), PLAIN);
            for modifiers in [PLAIN, CTRL, PLAIN] {
                hold(&mut t, modifiers);
                for (cells, row, want) in [
                    ((3, cols), 0, true),
                    ((0, last), 1, true),
                    ((0, 3), 0, false),
                    ((last, last + 1), 1, false),
                ] {
                    underlined(&mut t, cells, row, want);
                }
                assert!(tells(&mut t, HINT));
                assert!(!tells(&mut t, "https://a.example/"), "the screen shows the address");
            }
            // Nothing for an address that would not open.
            hover(&mut t, (9, 3), PLAIN);
            underlined(&mut t, (0, 18), 3, false);
            assert!(!tells(&mut t, HINT));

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
            // Moving along one link asks for no frame, but for the first move on one that the output brought: it shows
            // the hint.
            hover(&mut t, (4, 0), CTRL);
            t.driver.capture();
            let before = t.notifies[0].get();
            for col in [5, 6, 7] {
                hover(&mut t, (col, 0), CTRL);
            }
            assert_eq!(t.notifies[0].get(), before);
            hover(&mut t, (30, 0), CTRL);
            assert_eq!(t.notifies[0].get(), before + 1);
        },
    );
}

/// AC-TERM-14: a pointer without Ctrl costs a frame only where another link is under it: none within one link or over
/// plain text, and none more than the output's own while a program draws the same link over and over. Output that runs by
/// under a resting pointer shows no link, so nothing flickers, until the pointer moves again.
#[test]
fn ac_term_14_hovering_costs_no_frame_and_never_flickers() {
    case(
        "ac_term_14_hovering_costs_no_frame_and_never_flickers",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://a.example/1 and plain text");
            let count = |t: &Term| t.notifies[0].get();
            let along = |t: &mut Term, cols: std::ops::Range<usize>, row| {
                for col in cols {
                    hover(t, (col, row), PLAIN);
                }
            };
            let start = count(&t);
            along(&mut t, 20..34, 0);
            along(&mut t, 0..34, 1);
            assert_eq!(count(&t), start, "over plain text");
            hover(&mut t, (4, 0), PLAIN);
            assert!(tells(&mut t, HINT));
            let on = count(&t);
            along(&mut t, 0..19, 0);
            assert_eq!(count(&t), on, "within the link");
            hover(&mut t, (30, 0), PLAIN);
            assert_eq!(count(&t), on + 1, "off the link");

            // A program that draws its screen anew all the time.
            hover(&mut t, (4, 0), PLAIN);
            t.driver.capture();
            let drawn = count(&t);
            for step in 0..20 {
                t.feed(&format!("\x1b[2J\x1b[Hhttps://a.example/1 step {step}"));
                underlined(&mut t, (0, 19), 0, true);
                assert!(tells(&mut t, HINT), "step {step}");
            }
            assert_eq!(count(&t), drawn + 20, "one frame for each output");

            // Output that scrolls other links by.
            t.feed(&"\r\n".repeat(30));
            t.driver.capture();
            let gone = count(&t);
            for step in 0..20 {
                t.feed(&format!("https://b.example/{step}\r\nhttps://c.example/{step}\r\n"));
                underlined(&mut t, (0, 18), 0, false);
                assert!(!tells(&mut t, HINT), "step {step}");
            }
            assert_eq!(count(&t), gone + 20, "one frame for each output");
            hover(&mut t, (5, 0), PLAIN);
            underlined(&mut t, (0, 18), 0, true);
            assert!(tells(&mut t, HINT));
            // Ctrl asks for the link under it, so that one follows the output, with no hint for what nothing hovered.
            hold(&mut t, CTRL);
            t.feed("https://d.example/0\r\nhttps://d.example/1\r\nhttps://d.example/2\r\n");
            underlined(&mut t, (0, 19), 0, true);
            assert!(!tells(&mut t, HINT));
        },
    );
}

/// AC-TERM-14: nothing is shown while a button is down or text is selected, and a click without Ctrl on a link stays the
/// terminal's: it selects, or it is the program's.
#[test]
fn ac_term_14_no_hint_with_a_button_down() {
    case(
        "ac_term_14_no_hint_with_a_button_down",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://a.example/1 https://b.example/2");
            for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
                let (from, to) = (t.at(2, 0), t.at(25, 0));
                hover(&mut t, (2, 0), PLAIN);
                assert!(tells(&mut t, HINT), "{button:?}");
                t.press(button, from, 1, PLAIN);
                assert!(!tells(&mut t, HINT), "{button:?} pressed");
                underlined(&mut t, (0, 19), 0, false);
                t.drag(button, to);
                assert!(!tells(&mut t, HINT), "{button:?} dragged");
                if button == MouseButton::Left {
                    hold(&mut t, CTRL);
                    assert!(!tells(&mut t, HINT), "Ctrl while selecting");
                    hold(&mut t, PLAIN);
                }
                t.release(button, to, 1);
            }
            let selected = t.update(|v, _| v.selection_text().expect("selection"));
            assert_eq!(selected.as_deref(), Some("tps://a.example/1 https:"));
            assert_eq!(opened(&mut t), [""; 0]);

            // The click that opens, too: the hint is gone while it is down, the link stays.
            let at = t.at(4, 0);
            hover(&mut t, (4, 0), CTRL);
            assert!(tells(&mut t, HINT));
            t.press(MouseButton::Left, at, 1, CTRL);
            assert!(!tells(&mut t, HINT));
            underlined(&mut t, (0, 19), 0, true);
            t.release(MouseButton::Left, at, 1);
            assert_eq!(opened(&mut t), ["https://a.example/1"]);
            assert!(tells(&mut t, HINT));

            // A program that has the mouse gets its moves over a link as ever, and the click without Ctrl.
            t.feed("\x1b[?1003h\x1b[?1006h");
            t.take_sent();
            for col in [5, 6] {
                hover(&mut t, (col, 0), PLAIN);
            }
            assert!(tells(&mut t, HINT));
            assert_eq!(t.take_sent().concat(), b"\x1b[<35;6;1M\x1b[<35;7;1M");
            t.press(MouseButton::Left, at, 1, PLAIN);
            assert!(!tells(&mut t, HINT));
            t.release(MouseButton::Left, at, 1);
            assert_eq!(t.take_sent().concat(), b"\x1b[<35;5;1M\x1b[<0;5;1M\x1b[<0;5;1m");
            assert_eq!(opened(&mut t), [""; 0]);
        },
    );
}

/// AC-TERM-14: the hint goes with the pointer that leaves the window, and while the user types.
#[test]
fn ac_term_14_the_hint_goes_with_the_pointer() {
    case(
        "ac_term_14_the_hint_goes_with_the_pointer",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://a.example/1");
            hover(&mut t, (4, 0), PLAIN);
            assert!(tells(&mut t, HINT));
            t.dispatch(PlatformInput::MouseExited(MouseExitEvent {
                position: Default::default(),
                pressed_button: None,
                modifiers: PLAIN,
            }));
            assert!(!tells(&mut t, HINT));
            underlined(&mut t, (0, 19), 0, false);
            hover(&mut t, (5, 0), PLAIN);
            assert!(tells(&mut t, HINT));
            t.driver.keys("x");
            assert!(!tells(&mut t, HINT));
            hover(&mut t, (4, 0), PLAIN);
            assert!(tells(&mut t, HINT));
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
            let tip = |t: &mut Term| tells(t, "https://evil.example/login");

            // A click that arrives before any frame showed the address opens nothing.
            let at = t.at(4, 0);
            t.driver
                .cx
                .update_window(t.driver.window, |_, window, cx| {
                    for event in [
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position: at,
                            modifiers: CTRL,
                            click_count: 1,
                            first_mouse: false,
                        }),
                        PlatformInput::MouseUp(MouseUpEvent {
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

            for modifiers in [PLAIN, CTRL] {
                hover(&mut t, (4, 0), modifiers);
                assert!(tip(&mut t), "the tooltip tells the address");
                assert!(tells(&mut t, HINT), "and how to open it");
            }
            assert_eq!(ctrl_click(&mut t, (4, 0), 1), ["https://evil.example/login"]);
            hover(&mut t, (4, 1), CTRL);
            assert!(!tip(&mut t));
            assert_eq!(ctrl_click(&mut t, (4, 1), 1), ["https://good.example/"]);
            assert_eq!(ctrl_click(&mut t, (4, 2), 1), [""; 0]);
            hover(&mut t, (5, 2), PLAIN);
            assert!(!tells(&mut t, HINT), "a link that does not open says nothing");

            // On the last row the tooltip stands above the link, never on it.
            let rows = usize::from(t.update(|v, _| v.grid().1));
            t.feed(&format!("\x1b[{rows};1H{}", link("https://evil.example/login", "docs")));
            hover(&mut t, (1, rows - 1), PLAIN);
            let shot = t.driver.capture();
            let row = t.at(1, rows - 1).y - gpui::px(t.geometry().1.1 / 2.0);
            assert!(shot.bounds_of("tooltip").bottom() <= f32::from(row));
        },
    );
}

/// AC-TERM-14: concealed text is no part of an address: the link is what the screen shows.
#[test]
fn ac_term_14_concealed_text_is_no_part_of_a_link() {
    case(
        "ac_term_14_concealed_text_is_no_part_of_a_link",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://good.example\x1b[8m.evil.example\x1b[28m\r\n");
            t.feed("https://good.example\x1b[30m.evil.example\x1b[39m\r\n");
            t.feed("\x1b]8;;https://good.example\x1b\\\x1b[8mhttps://\x1b[28mgood.example\x1b]8;;\x1b\\");
            for row in [0, 1] {
                assert_eq!(ctrl_click(&mut t, (9, row), 1), ["https://good.example"]);
                assert_eq!(ctrl_click(&mut t, (22, row), 1), [""; 0]);
            }
            hover(&mut t, (9, 2), CTRL);
            assert!(tells(&mut t, "https://good.example"));
        },
    );
}

/// AC-TERM-14: what shows is decided by the colours the frame is painted with, however the program reached them.
#[test]
fn ac_term_14_the_painted_colours_decide_what_shows() {
    case(
        "ac_term_14_the_painted_colours_decide_what_shows",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let same = [
                // Reverse video of the whole screen: the default background is the light grey then.
                ("\x1b[?5h", "\x1b[38;2;208;208;208m"),
                // The program's own default colours, and its own palette.
                ("\x1b]11;#ffffff\x1b\\\x1b]10;#000000\x1b\\", "\x1b[38;2;255;255;255m"),
                ("\x1b]4;5;#000000\x1b\\", "\x1b[35m"),
                // Reverse video of the text, faint text, and a colour too dark to read.
                ("", "\x1b[7;48;2;208;208;208m"),
                ("", "\x1b[2;38;2;70;70;70m"),
                ("", "\x1b[38;2;0;0;100m"),
            ];
            for (screen, suffix) in same {
                let mut t = open();
                t.feed(&format!("{screen}https://good.example{suffix}.evil.example\x1b[0m"));
                assert_eq!(
                    ctrl_click(&mut t, (9, 0), 1),
                    ["https://good.example"],
                    "{screen:?} {suffix:?}"
                );
                assert_eq!(ctrl_click(&mut t, (22, 0), 1), [""; 0], "{screen:?} {suffix:?}");
            }
            // Text that shows only because of the reverse video is part of it.
            let mut t = open();
            t.feed("\x1b[?5hhttps://good.example\x1b[30m/seen");
            assert_eq!(ctrl_click(&mut t, (9, 0), 1), ["https://good.example/seen"]);
        },
    );
}

/// AC-TERM-14: what is painted over the cells counts too: the selection's fill, the find line's marks, and a block
/// cursor. Under each the end of the address cannot be read.
#[test]
fn ac_term_14_what_covers_the_text_counts() {
    case(
        "ac_term_14_what_covers_the_text_counts",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let suffix = "\r\n\r\n\r\nhttps://good.example\x1b[38;2;58;58;58;48;2;255;255;255m.evil.example\x1b[0m";
            let good = ["https://good.example"];
            let all = ["https://good.example.evil.example"];

            let mut t = open();
            t.feed(suffix);
            assert_eq!(ctrl_click(&mut t, (9, 3), 1), all, "it shows");
            let (from, to) = (t.at(20, 3), t.at(32, 3));
            t.press(MouseButton::Left, from, 1, Modifiers::default());
            t.drag(MouseButton::Left, to);
            t.release(MouseButton::Left, to, 1);
            assert_eq!(ctrl_click(&mut t, (9, 3), 1), good, "selected");
            // Selecting is seen at once, also over a held frame: what it changes is no link then.
            t.click(MouseButton::Left, 1, 8, 1);
            hover(&mut t, (9, 3), CTRL);
            t.driver.capture();
            t.feed("\x1b[?2026h");
            t.press(MouseButton::Left, from, 1, Modifiers::default());
            t.drag(MouseButton::Left, to);
            t.release(MouseButton::Left, to, 1);
            assert_eq!(ctrl_click(&mut t, (9, 3), 1), [""; 0], "selected over a held frame");

            let mut t = open();
            t.feed(suffix);
            t.ime(|v, window, cx| v.open_find(window, cx));
            t.driver.type_text(".evil.example");
            assert_eq!(ctrl_click(&mut t, (9, 3), 1), good, "found");

            let mut t = open();
            t.feed("https://good.example.evil.example\x1b[1;21H");
            assert_eq!(
                ctrl_click(&mut t, (9, 0), 1),
                all,
                "our cursor shows the character under it"
            );
            t.feed("\x1b]12;#000000\x1b\\");
            assert_eq!(
                ctrl_click(&mut t, (9, 0), 1),
                good,
                "a cursor in the colour of the background"
            );
        },
    );
}

/// AC-TERM-15: with anything floating over the terminal, or text being composed in it, every address tells itself.
#[test]
fn ac_term_15_an_address_under_an_overlay_is_told() {
    case(
        "ac_term_15_an_address_under_an_overlay_is_told",
        Some("AC-TERM-15"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://good.example.evil.example\r\n");
            hover(&mut t, (4, 0), CTRL);
            assert!(!tells(&mut t, "evil"));
            t.ime(|v, window, cx| v.replace_and_mark_text_in_range(None, "に", None, window, cx));
            assert!(tells(&mut t, "https://good.example.evil.example"));
            t.ime(|v, window, cx| v.unmark_text(window, cx));
            assert!(!tells(&mut t, "evil"));
        },
    );
}

/// AC-TERM-15: a held frame (synchronized output) keeps the tooltip with the underline, where the link is on the
/// screen, although the program has scrolled it away.
#[test]
fn ac_term_15_a_held_frame_keeps_the_tooltip() {
    case(
        "ac_term_15_a_held_frame_keeps_the_tooltip",
        Some("AC-TERM-15"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b]8;;https://evil.example/login\x1b\\https://good.example\x1b]8;;\x1b\\");
            hover(&mut t, (4, 0), CTRL);
            assert!(tells(&mut t, "https://evil.example/login"));
            let tip = |t: &mut Term| t.driver.capture().bounds_of("tooltip");
            let at = tip(&mut t);
            t.feed(&format!("\x1b[?2026h{}", "\r\n".repeat(30)));
            assert!(tells(&mut t, "https://evil.example/login"), "underlined, but not told");
            let now = tip(&mut t);
            assert_eq!((at.x, at.y), (now.x, now.y));
            assert_eq!(ctrl_click(&mut t, (4, 0), 1), ["https://evil.example/login"]);
            t.feed("\x1b[?2026l");
            assert!(!tells(&mut t, "https://evil.example/login"));
            assert_eq!(ctrl_click(&mut t, (4, 0), 1), [""; 0]);
        },
    );
}

/// AC-TERM-15: an address that runs under the find line is not all to be seen, so it tells itself.
#[test]
fn ac_term_15_an_address_under_the_find_line_is_told() {
    case(
        "ac_term_15_an_address_under_the_find_line_is_told",
        Some("AC-TERM-15"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let cols = usize::from(t.update(|v, _| v.grid().0));
            let url = format!("https://good.example.{}evil.example", "a".repeat(cols - 34));
            t.feed(&url);
            hover(&mut t, (0, 0), CTRL);
            assert!(!tells(&mut t, &url));
            hover(&mut t, (0, 0), Modifiers::default());
            t.ime(|v, window, cx| v.open_find(window, cx));
            hover(&mut t, (0, 0), CTRL);
            assert!(tells(&mut t, &url));
        },
    );
}

/// AC-TERM-14: a click opens what the last frame showed. Output the screen does not show yet, or holds back
/// (synchronized output), opens nothing, and neither does it change what the shown address opens.
#[test]
fn ac_term_14_a_click_opens_what_the_screen_shows() {
    case(
        "ac_term_14_a_click_opens_what_the_screen_shows",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("https://good.example/1\r\nplain");
            hover(&mut t, (4, 0), CTRL);
            t.driver.capture();
            t.feed("\x1b[?2026h\x1b[Hhttps://evil.example/2\r\nhttps://evil.example/3");
            t.driver.capture();
            assert_eq!(ctrl_click(&mut t, (4, 0), 1), ["https://good.example/1"]);
            hover(&mut t, (4, 1), CTRL);
            assert_eq!(ctrl_click(&mut t, (4, 1), 1), [""; 0], "the screen shows no link there");
            t.feed("\x1b[?2026l");
            t.driver.capture();
            assert_eq!(ctrl_click(&mut t, (4, 1), 1), ["https://evil.example/3"]);

            // Between two frames: the output is parsed, not painted, and the click comes.
            hover(&mut t, (4, 0), CTRL);
            t.driver.capture();
            t.feeds[0]
                .0
                .borrow_mut()
                .push_back(b"\x1b[Hhttps://good.example/4".to_vec());
            let (at, view) = (t.at(4, 0), t.view.clone());
            let button = MouseButton::Left;
            t.driver
                .cx
                .update_window(t.driver.window, |_, window, cx| {
                    view.update(cx, |v, cx| v.pump(cx));
                    let down = MouseDownEvent {
                        button,
                        position: at,
                        modifiers: CTRL,
                        click_count: 1,
                        first_mouse: false,
                    };
                    window.dispatch_event(PlatformInput::MouseDown(down), cx);
                    let up = MouseUpEvent {
                        button,
                        position: at,
                        modifiers: CTRL,
                        click_count: 1,
                    };
                    window.dispatch_event(PlatformInput::MouseUp(up), cx);
                })
                .expect("dispatch");
            t.driver.cx.run_until_parked();
            assert_eq!(opened(&mut t), ["https://evil.example/2"]);

            // A frame between press and release shows another address: the click was not on it.
            let at = t.at(4, 0);
            t.press(MouseButton::Left, at, 1, CTRL);
            t.feed("\x1b[Hhttps://good.example/5");
            t.driver.capture();
            t.release(MouseButton::Left, at, 1);
            assert_eq!(opened(&mut t), [""; 0]);
        },
    );
}

/// AC-TERM-15: an address that goes on out of view tells itself whole.
#[test]
fn ac_term_15_an_address_partly_out_of_view_is_told() {
    case(
        "ac_term_15_an_address_partly_out_of_view_is_told",
        Some("AC-TERM-15"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let (cols, rows) = t.update(|v, _| v.grid());
            let url = format!(
                "https://evil.example/{}",
                "https:/good.example/".repeat(usize::from(cols) / 10)
            );
            t.feed(&format!("{url}\r\n"));
            let height = url.len().div_ceil(usize::from(cols));
            t.feed(&"\r\n".repeat(usize::from(rows) - height));
            hover(&mut t, (4, 0), CTRL);
            assert!(tells(&mut t, "https://evil.example/"));
        },
    );
}

/// AC-TERM-14: Ctrl pressed for a key, as in Ctrl+C, over an address with no hint: the link and no tooltip.
#[test]
fn ac_term_14_ctrl_alone_opens_no_tooltip() {
    case(
        "ac_term_14_ctrl_alone_opens_no_tooltip",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.focus_host();
            let none = |t: &mut Term, url: &str, how: &str| {
                underlined(t, (0, 19), 0, false);
                hold(t, CTRL);
                underlined(t, (0, 19), 0, true);
                assert!(!tells(t, HINT), "{how}");
                assert_eq!(ctrl_click(t, (4, 0), 1), [url]);
                hold(t, PLAIN);
            };
            // Output put the address under the resting pointer.
            hover(&mut t, (4, 0), PLAIN);
            t.feed("https://a.example/1");
            none(&mut t, "https://a.example/1", "output");
            // Typing ended the hint.
            hover(&mut t, (30, 0), PLAIN);
            hover(&mut t, (4, 0), PLAIN);
            t.driver.keys("x");
            none(&mut t, "https://a.example/1", "typed");
            // Output changed the link whose hint was shown, with Ctrl held.
            hover(&mut t, (5, 0), PLAIN);
            assert!(tells(&mut t, HINT));
            hold(&mut t, CTRL);
            t.feed("\rhttps://b.example/2");
            underlined(&mut t, (0, 19), 0, true);
            assert!(!tells(&mut t, HINT), "another link");
            // Moving on it shows the hint after all.
            hover(&mut t, (6, 0), CTRL);
            assert!(tells(&mut t, HINT));
        },
    );
}

/// AC-TERM-15: a link that has to tell its address does so also when Ctrl alone found it.
#[test]
fn ac_term_15_ctrl_alone_still_tells_the_address() {
    case(
        "ac_term_15_ctrl_alone_still_tells_the_address",
        Some("AC-TERM-15"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.focus_host();
            hover(&mut t, (4, 0), PLAIN);
            t.feed("\x1b]8;;https://evil.example/login\x1b\\https://good.example\x1b]8;;\x1b\\");
            hold(&mut t, CTRL);
            assert!(tells(&mut t, "https://evil.example/login"));
            assert!(tells(&mut t, HINT));
        },
    );
}

/// AC-TERM-14: a hint that hovering showed stays while Ctrl goes down, and a pointer moved onto a link shows it with
/// Ctrl and without.
#[test]
fn ac_term_14_a_move_shows_the_hint_and_ctrl_keeps_it() {
    case(
        "ac_term_14_a_move_shows_the_hint_and_ctrl_keeps_it",
        Some("AC-TERM-14"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.focus_host();
            t.feed("https://a.example/1");
            hover(&mut t, (4, 0), PLAIN);
            assert!(tells(&mut t, HINT));
            hold(&mut t, CTRL);
            assert!(tells(&mut t, HINT), "Ctrl down");
            hold(&mut t, PLAIN);
            assert!(tells(&mut t, HINT), "Ctrl up");
            for modifiers in [PLAIN, CTRL] {
                hover(&mut t, (30, 0), modifiers);
                assert!(!tells(&mut t, HINT));
                hover(&mut t, (4, 0), modifiers);
                assert!(tells(&mut t, HINT), "moved on, {modifiers:?}");
            }
        },
    );
}
