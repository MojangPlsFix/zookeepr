//! Scrolling with the mouse: by pixels (AC-TERM-31), the thumb (AC-TERM-30) and the button to the newest line (AC-TERM-29).

use std::time::Duration;

use gpui::{Modifiers, MouseButton, PlatformInput, Point, ScrollDelta, ScrollEvent, point, px};
use zookeepr_app::ui::root::UiZoom;
use zookeepr_app::ui::{motion, theme};
use zookeepr_app::vm::glide::WHEEL_MS;
use zookeepr_app::vm::metrics::{TerminalFont, ZoomStep};
use zookeepr_vt::text::Scrollbar;

use super::links::{HINT, PLAIN, hover, tells};
use super::{SMALL, Term, is, open, rgb};
use crate::harness::case;

fn bar(t: &mut Term) -> Scrollbar {
    t.update(|v, _| v.scrollbar().expect("scrollbar"))
}

/// Where the view stands, in px from the first row.
fn stands(t: &mut Term) -> f32 {
    let (_, (_, cell)) = t.geometry();
    let row = bar(t).offset;
    row as f32 * cell + t.update(|v, _| v.cut())
}

fn history(t: &mut Term) {
    t.feed(&(0..60).map(|i| format!("line {i}\r\n")).collect::<String>());
    t.driver.capture();
}

pub(super) fn smooth() -> Term {
    let mut t = open();
    t.driver.cx.update(|cx| motion::set_test_slides(cx, true));
    history(&mut t);
    t
}

/// The display's next frame, `ms` later.
pub(super) fn frame(t: &mut Term, ms: u64) {
    t.driver.advance(Duration::from_millis(ms));
    t.driver
        .cx
        .update_window(t.driver.window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("window");
    t.driver.capture();
}

pub(super) fn finger(t: &mut Term, down: f32) {
    let position = t.at(2, 2);
    t.dispatch(PlatformInput::Scroll(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.0), px(down))),
        ..Default::default()
    }));
    t.driver.capture();
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

/// A turn of the wheel is a way of [`WHEEL_MS`] that ends on whole rows; output and typing meanwhile do what they always do.
#[test]
fn ac_term_31_the_wheel_moves_the_terminal_by_pixels() {
    case(
        "ac_term_31_the_wheel_moves_the_terminal_by_pixels",
        Some("AC-TERM-31"),
        "term-view",
        "interact",
        || {
            let mut t = smooth();
            let (_, (_, cell)) = t.geometry();
            let bottom = stands(&mut t);
            t.wheel(3.0);
            t.driver.capture();
            assert!(near(stands(&mut t), bottom), "no jump");
            frame(&mut t, 30);
            let way = bottom - stands(&mut t);
            assert!(way > 1.0 && way < 3.0 * cell, "{way}");
            // New output does not move what he reads.
            let before = stands(&mut t);
            t.feed("more\r\n");
            t.driver.capture();
            assert!(near(stands(&mut t), before));
            frame(&mut t, WHEEL_MS);
            assert!(near(stands(&mut t), bottom - 3.0 * cell), "three whole rows");
            let paints = t.update(|v, _| v.paints());
            frame(&mut t, 100);
            assert_eq!(
                t.update(|v, _| v.paints()),
                paints + 1,
                "at rest only this capture draws"
            );

            // Typing goes to the output at once, also in the middle of a turn.
            t.wheel(3.0);
            frame(&mut t, 30);
            t.driver.keys("a");
            t.driver.capture();
            assert!(bar(&mut t).at_bottom());
            frame(&mut t, WHEEL_MS);
            assert!(bar(&mut t).at_bottom(), "the turn is over");
            assert_eq!(t.take_sent(), [b"a".to_vec()]);

            // A program that has the wheel gets its lines as before.
            t.feed("\x1b[?1049h");
            t.wheel(2.0);
            assert_eq!(t.take_sent(), [b"\x1b[A\x1b[A".to_vec()]);
        },
    );
}

/// A finger moves the terminal by what it did. Where it stands between two rows both ends of the grid cut a row, nothing is
/// drawn into the padding, and a press finds the cell that is seen.
#[test]
fn ac_term_31_a_finger_leaves_the_terminal_between_two_rows() {
    case(
        "ac_term_31_a_finger_leaves_the_terminal_between_two_rows",
        Some("AC-TERM-31"),
        "term-view",
        "probe",
        || {
            for scale in [1.0, 1.5] {
                let mut t = Term::open(scale, SMALL, zookeepr_app::vm::keymap::Keymap::defaults(), false);
                t.driver.cx.update(|cx| motion::set_test_slides(cx, true));
                let blocks: String = (0..60).map(|_| "\x1b[31m█████\x1b[0m\r\n").collect();
                t.feed(&format!("{}\x1b[?25l", blocks.trim_end()));
                t.driver.capture();
                let (top, (_, cell)) = t.geometry();
                let bottom = stands(&mut t);
                finger(&mut t, 7.0);
                assert!(near(stands(&mut t), bottom - 7.0));
                finger(&mut t, -2.0);
                assert!(near(stands(&mut t), bottom - 5.0));
                assert!(!bar(&mut t).at_bottom(), "it does not follow the output now");
                let shot = t.driver.capture();
                if shot.backend.has_pixels() {
                    let device = |v: f32| (v * scale).round() as u32;
                    let rows = t.update(|v, _| v.grid().1);
                    let (x, y0) = (device(f32::from(top.x)) + 3, device(f32::from(top.y)));
                    let y1 = device(f32::from(top.y) + cell * f32::from(rows));
                    let red = shot.pixel(x, y0 + 2);
                    assert!(red.0[0] > 100 && red.0[1] < 130, "{red}");
                    for y in y0..y1 {
                        assert_eq!(shot.pixel(x, y), red, "@{scale}: a gap at {y}");
                    }
                    for y in (0..y0).chain(y1..shot.pixels().height()) {
                        assert!(is(&shot, x, y, rgb(theme::BG)), "@{scale}: ink in the padding at {y}");
                    }
                }
                finger(&mut t, -500.0);
                assert!(bar(&mut t).at_bottom() && near(stands(&mut t), bottom));
            }

            let mut t = smooth();
            let (top, (width, cell)) = t.geometry();
            finger(&mut t, cell * 2.0 + 6.0);
            // The first row is cut by all but 6 px: 8 px down is the row below it.
            let row = bar(&mut t).offset;
            let at = top + point(px(width * 5.5), px(8.0));
            t.press(MouseButton::Left, at, 2, Modifiers::default());
            t.release(MouseButton::Left, at, 2);
            let text = t.update(|v, _| v.selection_text().expect("selection"));
            assert_eq!(text, Some(format!("{}", row + 1)));
        },
    );
}

/// With reduced motion the terminal moves by whole rows, at once.
#[test]
fn ac_term_31_reduced_motion_scrolls_whole_lines() {
    let mut t = smooth();
    t.driver.cx.update(|cx| cx.set_reduce_motion(true));
    let bottom = bar(&mut t).offset;
    t.wheel(3.0);
    assert_eq!((bar(&mut t).offset, t.update(|v, _| v.cut())), (bottom - 3, 0.0));
    let (_, (_, cell)) = t.geometry();
    finger(&mut t, cell * 0.6);
    assert_eq!((bar(&mut t).offset, t.update(|v, _| v.cut())), (bottom - 3, 0.0));
    finger(&mut t, cell * 0.6);
    assert_eq!((bar(&mut t).offset, t.update(|v, _| v.cut())), (bottom - 4, 0.0));
}

/// A point on the thumb's lane, `y` px below the top of the grid.
fn lane(t: &mut Term, y: f32) -> Point<gpui::Pixels> {
    let (top, _) = t.geometry();
    point(px(SMALL.0 - 3.0), top.y + px(y))
}

/// The thumb shows once the pointer is on its lane, follows a drag to both ends, and a press beside it goes a page. The
/// program hears nothing of it, and where there is no history the lane is no lane.
#[test]
fn ac_term_30_the_thumb_is_dragged() {
    case(
        "ac_term_30_the_thumb_is_dragged",
        Some("AC-TERM-30"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let at = lane(&mut t, 20.0);
            t.press(MouseButton::Left, at, 1, Modifiers::default());
            t.drag(MouseButton::Left, at + point(px(-80.0), px(20.0)));
            t.release(MouseButton::Left, at, 1);
            history(&mut t);
            t.feed("\x1b[?1000h\x1b[?1006h");
            let (rows, (_, (_, cell))) = (t.update(|v, _| v.grid().1), t.geometry());
            let track = cell * f32::from(rows);
            let end = bar(&mut t);
            let lit = |t: &mut Term| {
                let shot = t.driver.capture();
                let (x, height) = ((SMALL.0 * shot.scale) as u32 - 5, shot.pixels().height());
                shot.backend
                    .has_pixels()
                    .then(|| (0..height).any(|y| is(&shot, x, y, rgb(theme::MUTED))))
            };
            assert_ne!(lit(&mut t), Some(true), "at rest there is none at the output");
            let at = lane(&mut t, track - 4.0);
            t.press(MouseButton::Left, at, 1, Modifiers::default());
            assert_ne!(lit(&mut t), Some(false));
            assert!(bar(&mut t).at_bottom());
            // Halfway up, also with the pointer off the lane.
            t.drag(MouseButton::Left, at - point(px(60.0), px(30.0)));
            let half = bar(&mut t).offset;
            assert!(half > 0 && half < end.offset, "{half}");
            let above = lane(&mut t, -50.0);
            t.drag(MouseButton::Left, above);
            assert_eq!(bar(&mut t).offset, 0);
            let below = lane(&mut t, track * 2.0);
            t.drag(MouseButton::Left, below);
            assert!(bar(&mut t).at_bottom());
            t.feed("follows\r\n");
            assert!(bar(&mut t).at_bottom());
            let away = t.at(5, 3);
            t.release(MouseButton::Left, away, 1);
            assert_ne!(lit(&mut t), Some(true), "the pointer is somewhere else");

            let at = lane(&mut t, 2.0);
            t.press(MouseButton::Left, at, 1, Modifiers::default());
            t.release(MouseButton::Left, at, 1);
            let now = bar(&mut t);
            assert_eq!(now.offset, now.max_offset() - (now.len - 1), "a page up");
            assert!(t.take_sent().is_empty());
        },
    );
}

/// The button is there while the newest line is not, takes the click from the program below, and goes there.
#[test]
fn ac_term_29_a_button_goes_to_the_newest_line() {
    case(
        "ac_term_29_a_button_goes_to_the_newest_line",
        Some("AC-TERM-29"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            history(&mut t);
            t.feed("\x1b[?1000h\x1b[?1006h");
            assert!(t.driver.capture().id("term.newest").is_none());
            t.update(|v, cx| v.scroll_step(zookeepr_app::vm::scroll_step::ScrollStep::PageUp, cx));
            assert!(t.driver.capture().id("term.newest").is_some());
            t.driver.click("term.newest");
            assert!(bar(&mut t).at_bottom());
            assert!(t.driver.capture().id("term.newest").is_none());
            assert!(t.take_sent().is_empty());
            // The keys stayed the terminal's.
            t.driver.keys("a");
            assert_eq!(t.take_sent(), [b"a".to_vec()]);
        },
    );
}

/// The cut row at the bottom is a row as the others: a press there selects in it, and the view stays.
#[test]
fn a_press_in_the_cut_bottom_row_stays_there() {
    let mut t = smooth();
    finger(&mut t, 40.0 + 5.0);
    let stood = stands(&mut t);
    let rows = usize::from(t.update(|v, _| v.grid().1));
    // The row the bottom edge cuts, 2 px above that.
    let (origin, (width, cell)) = t.geometry();
    let cut = t.update(|v, _| v.cut());
    let at = origin + point(px(width * 1.5), px(cell * rows as f32 + cut - 2.0));
    assert!(cut > 4.0, "{cut}");
    let last = bar(&mut t).offset + rows as u64;
    for (clicks, want) in [(2, Some("line".to_owned())), (1, Some("i".to_owned()))] {
        t.press(MouseButton::Left, at, clicks, Modifiers::default());
        t.drag(MouseButton::Left, at + point(px(1.0), px(0.0)));
        assert!(near(stands(&mut t), stood), "{clicks} clicks moved the view");
        if clicks == 1 {
            t.drag(MouseButton::Left, at + point(px(width * 4.0), px(0.0)));
            let text = t.update(|v, _| v.selection_text().expect("selection")).expect("cells");
            assert!(
                format!("line {last}").contains(&text) && text.starts_with(&*want.unwrap()),
                "{text}"
            );
        } else {
            assert_eq!(t.update(|v, _| v.selection_text().expect("selection")), want);
        }
        t.release(MouseButton::Left, at, clicks);
    }
}

/// While a program holds its frame (synchronized output) the picture stands still, also between two rows, and a press finds what
/// is seen; what was scrolled meanwhile shows when the hold ends.
#[test]
fn a_held_frame_stands_still_while_the_view_scrolls() {
    let mut t = smooth();
    finger(&mut t, 45.0);
    let before = t.driver.capture();
    let (seen, stood) = (t.at(6, 3), stands(&mut t));
    let word = |t: &mut Term| {
        t.press(MouseButton::Left, seen, 2, Modifiers::default());
        t.release(MouseButton::Left, seen, 2);
        t.update(|v, _| v.selection_text().expect("selection"))
    };
    let under = word(&mut t).expect("a word");
    t.update(|v, cx| v.deselect(cx));
    t.feed("\x1b[?2026h");
    for by in [3.0, 9.0, 40.0] {
        finger(&mut t, by);
        let held = t.driver.capture();
        if held.backend.has_pixels() {
            // The text; the thumb may move.
            let (width, height) = (held.pixels().width() - 20, held.pixels().height() - 40);
            for (x, y) in (0..width).step_by(3).flat_map(|x| (0..height).map(move |y| (x, y))) {
                assert_eq!(held.pixel(x, y), before.pixel(x, y), "({x}, {y}) after {by} px");
            }
        }
    }
    assert_eq!(word(&mut t).as_deref(), Some(&*under));
    t.feed("\x1b[?2026l");
    t.driver.capture();
    assert!(near(stands(&mut t), stood - 52.0));
    assert_ne!(word(&mut t), Some(under));
}

/// Other rows of another height: a part of one of the old ones is no measure for them, and the grid stays full.
#[test]
fn a_zoom_leaves_no_gap_in_a_view_between_two_rows() {
    let mut t = smooth();
    let (_, (_, cell)) = t.geometry();
    finger(&mut t, cell * 30.0 - 16.0);
    assert!(near(t.update(|v, _| v.cut()), 16.0));
    t.update(|v, cx| v.set_font(TerminalFont::DEFAULT, ZoomStep::MIN, cx));
    t.driver.capture();
    let (cut, (_, (_, cell))) = (t.update(|v, _| v.cut()), t.geometry());
    assert!(cell < 16.0 && cut < cell, "{cut} of {cell}");
}

/// AC-TERM-15: an address the edge of the grid cuts is not all to be seen, neither at the top nor under the button to the
/// newest line at any zoom of the app.
#[test]
fn ac_term_15_an_address_that_is_cut_tells_itself() {
    let mut t = smooth();
    t.feed("\x1b[2J\x1b[3J\x1b[H");
    let cols = usize::from(t.update(|v, _| v.grid().0));
    let rows = usize::from(t.update(|v, _| v.grid().1));
    let head = "https://evil.example/?";
    let url = format!("{head}{}=https://good.example/login", "x".repeat(cols - head.len() - 1));
    t.feed(&format!("{url}\r\n{}", "\r\n".repeat(rows + 5)));
    t.update(|v, cx| v.scroll_step(zookeepr_app::vm::scroll_step::ScrollStep::Top, cx));
    t.driver.capture();
    hover(&mut t, (3, 1), PLAIN);
    assert!(tells(&mut t, HINT) && !tells(&mut t, head), "all of it shows");
    let (_, (_, cell)) = t.geometry();
    finger(&mut t, -(cell - 1.0));
    assert_eq!(bar(&mut t).offset, 0, "its first row shows by 1 px");
    hover(&mut t, (30, 4), PLAIN);
    hover(&mut t, (3, 1), PLAIN);
    assert!(tells(&mut t, head));

    // The button to the newest line grows with the zoom of the app.
    let mut t = smooth();
    let lines: Vec<String> = (0..30).map(|n| format!("https://a.example/{n}")).collect();
    t.feed(&lines.join("\r\n"));
    t.update(|v, cx| v.scroll_step(zookeepr_app::vm::scroll_step::ScrollStep::PageUp, cx));
    for zoom in [ZoomStep::DEFAULT, ZoomStep::MAX] {
        t.driver.cx.update(|cx| cx.set_global(UiZoom(zoom)));
        t.update(|_, cx| cx.notify());
        let button = t.driver.capture().id("term.newest").expect("the button").bounds;
        for row in 1..rows {
            hover(&mut t, (30, row), PLAIN);
            hover(&mut t, (3, row), PLAIN);
            let (at, (_, (_, cell))) = (t.at(3, row), t.geometry());
            let under = f32::from(at.y) + cell / 2.0 > button.y + 0.5;
            assert_eq!(tells(&mut t, "https://a.example/"), under, "row {row} at {zoom:?}");
        }
    }
}

/// AC-TERM-29: a zoom that gives the grid more rows, or the last bit of a turn of the wheel, brings the view to the output while
/// a frame is drawn. The next one takes the button away, and none follows that.
#[test]
fn ac_term_29_the_button_goes_when_a_frame_reaches_the_output() {
    let mut t = open();
    history(&mut t);
    t.wheel(1.0);
    assert!(t.driver.capture().id("term.newest").is_some());
    t.update(|v, cx| v.set_font(TerminalFont::DEFAULT, ZoomStep::MIN, cx));
    // It is drawn as soon as it changes, and that frame had the button.
    assert!(bar(&mut t).at_bottom());
    let next = |t: &mut Term| {
        let before = t.notifies[0].get();
        t.driver
            .cx
            .update_window(t.driver.window, |_, window, cx| window.simulate_next_frame(cx))
            .expect("window");
        t.driver.cx.run_until_parked();
        t.notifies[0].get() - before
    };
    assert_eq!(next(&mut t), 1, "a frame is asked for");
    assert_eq!(next(&mut t), 0);
    assert!(t.driver.capture().id("term.newest").is_none());
}
