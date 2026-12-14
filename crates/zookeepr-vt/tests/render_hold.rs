//! Render hold (synchronized output, mode 2026) and its 1 s cap, with an injected clock (M1.T2).
#![cfg(any(target_os = "linux", target_os = "windows"))]

use std::time::{Duration, Instant};
use zookeepr_vt::render::{Dirty, Frame, RENDER_HOLD_CAP, RenderState, Row};
use zookeepr_vt::{Hooks, Mode, Terminal};

const SYNC: Mode = Mode::dec(2026);

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, Hooks::new()).unwrap()
}

fn text(row: &Row) -> String {
    let s: String = row
        .cells
        .iter()
        .map(|c| if c.text.is_empty() { " " } else { c.text.as_str() })
        .collect();
    s.trim_end().to_owned()
}

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

fn render(rs: &mut RenderState, t: &mut Terminal, now: Instant) -> Frame {
    rs.render(t, now).unwrap()
}

#[test]
fn the_cap_is_one_second() {
    assert_eq!(RENDER_HOLD_CAP, Duration::from_secs(1));
}

#[test]
fn a_held_screen_repeats_the_last_frame_until_the_cap_then_shows_the_update() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    t.write(b"A");
    let first = render(&mut rs, &mut t, t0);
    assert!(!first.held);

    // The program starts a synchronized update and draws into it.
    t.write(b"\x1b[?2026hB");
    assert!(t.mode(SYNC).unwrap());
    let held = render(&mut rs, &mut t, at(t0, 10));
    assert!(held.held);
    assert_eq!(held.dirty, Dirty::Clean);
    assert_eq!(text(&held.rows[0]), "A");
    assert!(held.rows.iter().all(|r| !r.dirty));
    assert_eq!(rs.hold_deadline(), Some(at(t0, 10) + RENDER_HOLD_CAP));

    // Still held just before the cap, and the deadline does not slide.
    let held = render(&mut rs, &mut t, at(t0, 10 + 999));
    assert!(held.held);
    assert_eq!(text(&held.rows[0]), "A");
    assert_eq!(rs.hold_deadline(), Some(at(t0, 1010)));
    assert!(t.mode(SYNC).unwrap());

    // At the cap the hold is forced off and the real screen shows.
    let shown = render(&mut rs, &mut t, at(t0, 10 + 1000));
    assert!(!shown.held);
    assert_eq!(text(&shown.rows[0]), "AB");
    assert!(shown.rows[0].dirty);
    assert_eq!(shown.dirty, Dirty::Partial);
    assert!(!t.mode(SYNC).unwrap());
    assert_eq!(rs.hold_deadline(), None);

    // The program's own end of the update afterwards changes nothing.
    t.write(b"\x1b[?2026l");
    assert_eq!(render(&mut rs, &mut t, at(t0, 1100)).dirty, Dirty::Clean);
}

#[test]
fn a_held_frame_reuses_the_rows_of_the_last_frame() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    t.write(b"A");
    let first = render(&mut rs, &mut t, t0);
    t.write(b"\x1b[?2026h\x1b[2;1Hnot yet\x1b[?25l");
    let held = render(&mut rs, &mut t, at(t0, 1));
    for (a, b) in first.rows.iter().zip(&held.rows) {
        assert_eq!(a.id, b.id);
        assert!(std::sync::Arc::ptr_eq(&a.cells, &b.cells));
    }
    // Neither the cursor nor the colours move while held.
    assert_eq!(held.cursor, first.cursor);
    assert_eq!(held.colors, first.colors);
}

#[test]
fn the_program_ending_the_update_shows_everything_at_once() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    let _ = render(&mut rs, &mut t, t0);
    t.write(b"\x1b[?2026hone\r\ntwo");
    assert!(render(&mut rs, &mut t, at(t0, 5)).held);
    assert!(rs.hold_deadline().is_some());
    t.write(b"\r\nthree\x1b[?2026l");
    let f = render(&mut rs, &mut t, at(t0, 50));
    assert!(!f.held);
    let texts: Vec<String> = f.rows.iter().take(3).map(text).collect();
    assert_eq!(texts, ["one", "two", "three"]);
    assert_eq!(rs.hold_deadline(), None);
}

#[test]
fn a_new_hold_after_a_release_gets_a_full_cap() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    let _ = render(&mut rs, &mut t, t0);
    t.write(b"\x1b[?2026hx");
    assert!(render(&mut rs, &mut t, at(t0, 100)).held);
    t.write(b"\x1b[?2026l");
    assert!(!render(&mut rs, &mut t, at(t0, 900)).held);

    t.write(b"\x1b[?2026hy");
    assert!(render(&mut rs, &mut t, at(t0, 950)).held);
    // 900 ms after the second hold began, though 1.85 s after the first.
    assert!(render(&mut rs, &mut t, at(t0, 1850)).held);
    assert!(!render(&mut rs, &mut t, at(t0, 1950)).held);
}

#[test]
fn resize_ends_a_hold() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    t.write(b"A");
    let _ = render(&mut rs, &mut t, t0);
    t.write(b"\x1b[?2026hB");
    assert!(render(&mut rs, &mut t, at(t0, 1)).held);
    t.resize(25, 5, 8, 16).unwrap();
    let f = render(&mut rs, &mut t, at(t0, 2));
    assert!(!f.held);
    assert_eq!((f.cols, f.rows.len(), f.dirty), (25, 5, Dirty::Full));
    assert_eq!(text(&f.rows[0]), "AB");
}

#[test]
fn there_is_nothing_to_hold_before_the_first_frame() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    t.write(b"\x1b[?2026hX");
    let f = render(&mut rs, &mut t, t0);
    assert!(!f.held);
    assert_eq!(text(&f.rows[0]), "X");
    assert_eq!(rs.hold_deadline(), None);
}

#[test]
fn a_held_update_leaves_the_terminal_untouched_for_the_next_capture() {
    let t0 = Instant::now();
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    let _ = render(&mut rs, &mut t, t0);
    t.write(b"\x1b[?2026h\x1b[3;1Hlate");
    let update = rs.update(&mut t, at(t0, 1)).unwrap();
    let held = rs.frame(update).unwrap();
    assert!(held.held);
    t.write(b"\x1b[?2026l");
    let f = render(&mut rs, &mut t, at(t0, 2));
    assert_eq!(text(&f.rows[2]), "late");
    assert!(f.rows[2].dirty && !f.rows[0].dirty);
}
