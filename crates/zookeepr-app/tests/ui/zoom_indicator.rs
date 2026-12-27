//! The terminal zoom indicator through the app root (AC-TERM-12, AC-TABS-26; user 2026-12-17): the pill after each
//! change of the terminal zoom, driven by one re-armed one-shot timer that leaves nothing armed, and the strip's label
//! that resets the zoom when clicked. c3-main's unfocused window (no spinner, so an idle window arms no timer).

use std::time::Duration;

use zookeepr_app::vm::{metrics::ZoomState, zoom_indicator::PILL_TOP};

use crate::harness::{Backend, Scenario, Spec, case, render::Driver};
use crate::tree::root_of;

const SCENARIO: &str = "s-unfocused";
const PILL: &str = "term.zoom_pill";

fn open(slides: bool) -> Driver {
    let mut driver = Scenario::new(SCENARIO).backend(Backend::NoGpu).open();
    driver
        .cx
        .update(|cx| zookeepr_app::ui::motion::set_test_slides(cx, slides));
    driver.capture();
    driver
}

fn zoom(driver: &mut Driver) -> ZoomState {
    let root = root_of(driver);
    driver.cx.update(|cx| root.read(cx).zoom())
}

fn run(driver: &mut Driver, action: &str) {
    let root = root_of(driver);
    let ran = driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_action(action, window, cx))
        })
        .expect("window open");
    assert!(ran, "{action} runs");
    driver.cx.run_until_parked();
}

fn pill_ms() -> u64 {
    Spec::get().motion_value("zoom_pill_ms") as u64
}

fn painted(driver: &mut Driver, text: &str) -> bool {
    driver.capture();
    driver.text_dump().has(text)
}

/// The pill shows after a change, centred at the top of the terminal area, and is gone once `zoom_pill_ms` have
/// passed since the last change, with no timer left (AC-PERF-01).
#[test]
fn ac_term_12_the_pill_follows_each_change_and_leaves_no_timer() {
    case(
        "ac_term_12_the_pill_follows_each_change_and_leaves_no_timer",
        Some("AC-TERM-12"),
        SCENARIO,
        "interact, perf",
        || {
            assert_eq!(pill_ms(), 1200);
            let mut d = open(false);
            d.capture().assert_absent(PILL);
            assert!(!d.advance_to_next_timer(), "an idle window arms no timer");

            d.keys("ctrl-=");
            let shot = d.capture();
            assert!(shot.has_id(PILL), "no pill after Ctrl+=");
            assert!(painted(&mut d, "Zoom 110%"));
            let (pill, term) = (shot.bounds_of(PILL), shot.bounds_of("term"));
            let tolerance = shot.layout_tolerance();
            assert!(
                (pill.center().0 - term.center().0).abs() <= tolerance,
                "centred: {pill:?} in {term:?}"
            );
            assert!(
                (pill.y - term.y - PILL_TOP).abs() <= tolerance,
                "{PILL_TOP} px below the top: {pill:?} in {term:?}"
            );

            // A change inside the time re-arms the timer: the first change's deadline passes, the pill stays
            // with the latest level, and it ends `zoom_pill_ms` after the last change.
            d.advance(Duration::from_millis(pill_ms() - 200));
            d.keys("ctrl-=");
            assert!(painted(&mut d, "Zoom 125%"));
            d.advance(Duration::from_millis(pill_ms() - 1));
            assert!(
                d.capture().has_id(PILL),
                "still showing {} ms after the last change",
                pill_ms() - 1
            );
            d.advance(Duration::from_millis(1));
            d.capture().assert_absent(PILL);
            assert!(!d.advance_to_next_timer(), "no timer is left once the pill ended");
            d.assert_idle_quiescent(60);
        },
    );
}

/// Every route of a terminal zoom change shows the pill; a UI zoom change and a command that changes nothing do not.
#[test]
fn ac_term_12_every_terminal_change_shows_it_and_nothing_else_does() {
    case(
        "ac_term_12_every_terminal_change_shows_it_and_nothing_else_does",
        Some("AC-TERM-12"),
        SCENARIO,
        "interact",
        || {
            let mut d = open(false);
            let settle = Duration::from_millis(pill_ms());
            run(&mut d, "zoom.reset");
            d.capture().assert_absent(PILL);
            run(&mut d, "zoom.ui.125");
            assert_eq!((zoom(&mut d).ui.percent(), zoom(&mut d).terminal.percent()), (125, 100));
            d.capture().assert_absent(PILL);
            d.capture().assert_absent("tabs.zoom");

            run(&mut d, "zoom.terminal.150");
            assert!(painted(&mut d, "Zoom 150%"), "a palette row");
            d.advance(settle);
            run(&mut d, "zoom.out");
            assert!(painted(&mut d, "Zoom 125%"), "the palette action");
            d.advance(settle);
            d.keys("ctrl--");
            assert!(painted(&mut d, "Zoom 110%"), "the chord");
            d.advance(settle);
            d.capture().assert_absent(PILL);
            d.keys("ctrl-0");
            assert!(
                painted(&mut d, "Zoom 100%"),
                "the reset shows 100 %, then the label is gone"
            );
            d.capture().assert_absent("tabs.zoom");
            d.advance(settle);
            d.capture().assert_absent(PILL);
            assert!(!d.advance_to_next_timer(), "no timer is left");
        },
    );
}

/// The label of the strip follows the terminal level and a click resets it (the pill then shows 100 %).
#[test]
fn ac_tabs_26_the_label_follows_the_level_and_a_click_resets_it() {
    case(
        "ac_tabs_26_the_label_follows_the_level_and_a_click_resets_it",
        Some("AC-TABS-26"),
        SCENARIO,
        "interact",
        || {
            let mut d = open(false);
            run(&mut d, "zoom.terminal.175");
            run(&mut d, "zoom.ui.150");
            d.click("tabs.zoom");
            let level = zoom(&mut d);
            assert_eq!(
                (level.terminal.percent(), level.ui.percent()),
                (100, 150),
                "only the terminal resets"
            );
            d.capture().assert_absent("tabs.zoom");
            assert!(painted(&mut d, "Zoom 100%"));
        },
    );
}

#[test]
fn ac_tabs_26_the_label_shows_the_terminals_level_alone() {
    case(
        "ac_tabs_26_the_label_shows_the_terminals_level_alone",
        Some("AC-TABS-26"),
        SCENARIO,
        "interact",
        || {
            let mut d = open(false);
            d.capture().assert_absent("tabs.zoom");
            run(&mut d, "zoom.terminal.175");
            assert!(d.capture().has_id("tabs.zoom"));
            assert!(painted(&mut d, "175%"));
            run(&mut d, "zoom.ui.150");
            assert!(painted(&mut d, "175%"), "a UI zoom change leaves the terminal label");
        },
    );
}

/// With slides on, a new pill comes in with the open slide and a re-arm does not restart it; under reduced motion
/// only the slide goes: the pill still shows, in its place at once.
#[test]
fn ac_term_12_reduced_motion_drops_only_the_slide() {
    case(
        "ac_term_12_reduced_motion_drops_only_the_slide",
        Some("AC-TERM-12"),
        "s-reduced-motion",
        "interact",
        || {
            let mut d = open(true);
            d.cx.update(|cx| cx.set_reduce_motion(true));
            d.keys("ctrl-=");
            assert!(painted(&mut d, "Zoom 110%"), "the pill shows under reduced motion");
            assert!((pill_top(&mut d) - PILL_TOP).abs() < 0.5, "in its place at once");
            d.advance(Duration::from_millis(pill_ms()));
            d.capture().assert_absent(PILL);
            assert!(!d.advance_to_next_timer(), "no timer is left");
        },
    );
}

fn pill_top(d: &mut Driver) -> f32 {
    let shot = d.capture();
    shot.bounds_of(PILL).y - shot.bounds_of("term").y
}

#[test]
fn ac_term_12_the_pill_slides_in_once() {
    case(
        "ac_term_12_the_pill_slides_in_once",
        Some("AC-TERM-12"),
        "s-reduced-motion",
        "interact",
        || {
            let slide_px = Spec::get().motion_value("open_slide_px");
            let slide_ms = Spec::get().motion_value("open_slide_ms") as u64;
            let mut d = open(true);
            d.keys("ctrl-=");
            assert!(
                (pill_top(&mut d) - (PILL_TOP - slide_px)).abs() < 0.5,
                "slides in from above"
            );
            d.advance(Duration::from_millis(slide_ms + 20));
            assert!((pill_top(&mut d) - PILL_TOP).abs() < 0.5, "settled");
            d.keys("ctrl-=");
            assert!(
                (pill_top(&mut d) - PILL_TOP).abs() < 0.5,
                "a re-arm does not slide again"
            );
            d.advance(Duration::from_millis(pill_ms()));
            d.capture().assert_absent(PILL);
        },
    );
}
