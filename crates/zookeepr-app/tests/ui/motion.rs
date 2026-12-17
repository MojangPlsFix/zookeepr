//! Slides (D27 as amended 2026-12-17, ui-spec `[motion]`): the panel slides `panel_slide_ms` when it collapses or
//! expands, the palette comes in from `open_slide_px` above over `open_slide_ms`; both end exactly where the
//! instant layout is, run their timer only while they last, and reduced motion draws the end state at once.

use std::time::Duration;

use crate::harness::{Backend, Scenario, Spec, case, render::Driver};
use crate::tree::root_of;

const SCENARIO: &str = "s-unfocused";

fn motion_ms(key: &str) -> u64 {
    Spec::get().motion_value(key) as u64
}

/// An unfocused c3-main (no spinner timer) with slides on, or off as every other test has them.
fn open(slides: bool) -> Driver {
    let mut driver = Scenario::new(SCENARIO).backend(Backend::NoGpu).open();
    driver
        .cx
        .update(|cx| zookeepr_app::ui::motion::set_test_slides(cx, slides));
    driver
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
}

/// Lets one-shot timers run out (the toggle's `ui.json` save, others the scene arms whatever the slides do; the
/// scene's own idle budget is AC-PERF-01's), then nothing may be left: a slide that kept its frames running would
/// still be armed, and requested frames show.
fn settle_then_idle(driver: &mut Driver) {
    driver.advance(SETTLE);
    driver.assert_idle_quiescent(1);
}

/// Longer than any one-shot timer of the scene.
const SETTLE: Duration = Duration::from_secs(30);

/// `id`'s x, drawn or clipped away.
fn x_of(driver: &mut Driver, id: &str) -> f32 {
    driver.capture().id(id).unwrap_or_else(|| panic!("no {id}")).bounds.x
}

/// Every recorded element and its bounds: the frame's layout.
fn layout(driver: &mut Driver) -> Vec<String> {
    let shot = driver.capture();
    shot.ids_matching("")
        .iter()
        .map(|b| format!("{} {:?} {}", b.id, b.bounds, b.visible))
        .collect()
}

/// The panel collapses by sliding left out of its place over the work column, then expands by sliding in from
/// the left; each slide arms frames only while it lasts and ends on the instant layout. (One connected app at a
/// time: the instant run comes first.)
#[test]
fn panel_slides_and_ends_on_the_instant_layout() {
    case(
        "panel_slides_and_ends_on_the_instant_layout",
        None,
        SCENARIO,
        "perf",
        || {
            let ms = motion_ms("panel_slide_ms");
            let mut instant = open(false);
            run(&mut instant, "sidebar.toggle");
            assert!(
                instant.capture().ids_matching("panel.head").is_empty(),
                "off: collapsed at once"
            );
            let collapsed = layout(&mut instant);
            let term_collapsed = instant.capture().bounds_of("term");
            run(&mut instant, "sidebar.toggle");
            let expanded = layout(&mut instant);
            let term_expanded = instant.capture().bounds_of("term");
            drop(instant);

            let mut slid = open(true);
            let panel = slid.capture().bounds_of("panel");
            let (x0, width) = (panel.x, panel.w);
            run(&mut slid, "sidebar.toggle");
            let start = slid.capture();
            assert!(
                (start.bounds_of("panel").x - x0).abs() < 0.5,
                "collapsing starts in place"
            );
            assert_eq!(
                start.bounds_of("term"),
                term_collapsed,
                "the terminal takes the room at once"
            );
            slid.advance(Duration::from_millis(ms / 2));
            let mid = x_of(&mut slid, "panel");
            assert!(mid < x0 - width / 2.0 && mid > x0 - width, "past half way out: {mid}");
            slid.advance(Duration::from_millis(ms));
            assert_eq!(layout(&mut slid), collapsed, "collapsed: same end state");
            settle_then_idle(&mut slid);

            run(&mut slid, "sidebar.toggle");
            assert!(
                (x_of(&mut slid, "panel") - (x0 - width)).abs() < 0.5,
                "expanding starts a panel width left"
            );
            assert_eq!(
                slid.capture().bounds_of("term"),
                term_expanded,
                "the terminal resizes once"
            );
            assert!(slid.advance_to_next_timer(), "a frame is armed while the slide runs");
            slid.advance(Duration::from_millis(ms));
            assert_eq!(layout(&mut slid), expanded, "expanded: same end state");
            settle_then_idle(&mut slid);
        },
    );
}

/// The palette is drawn `open_slide_px` above its place when it opens, past half way at half time, and in place
/// (the instant layout) once `open_slide_ms` have passed; no timer is left.
#[test]
fn palette_slides_in_and_ends_on_the_instant_layout() {
    case(
        "palette_slides_in_and_ends_on_the_instant_layout",
        None,
        SCENARIO,
        "perf",
        || {
            let ms = motion_ms("open_slide_ms");
            let px = Spec::get().motion_value("open_slide_px");
            let mut instant = open(false);
            run(&mut instant, "palette.open");
            let place = instant.capture().bounds_of("palette").y;
            let end = layout(&mut instant);
            drop(instant);

            let mut slid = open(true);
            run(&mut slid, "palette.open");
            assert!((slid.capture().bounds_of("palette").y - (place - px)).abs() < 0.01);
            slid.advance(Duration::from_millis(ms / 2));
            let mid = slid.capture().bounds_of("palette").y;
            assert!(
                mid > place - px / 2.0 && mid < place,
                "eased: past half way at half time, {mid}"
            );
            slid.advance(Duration::from_millis(ms));
            assert_eq!(layout(&mut slid), end, "same end state");
            settle_then_idle(&mut slid);
        },
    );
}

/// Under reduced motion the panel collapses and the palette opens at once, with no frame armed.
#[test]
fn reduced_motion_slides_nothing() {
    case(
        "reduced_motion_slides_nothing",
        None,
        "s-reduced-motion",
        "perf",
        || {
            let actions = ["sidebar.toggle", "palette.open"];
            let mut instant = open(false);
            let want: Vec<Vec<String>> = actions
                .iter()
                .map(|action| {
                    run(&mut instant, action);
                    layout(&mut instant)
                })
                .collect();
            drop(instant);
            let mut reduced = open(true);
            reduced.cx.update(|cx| cx.set_reduce_motion(true));
            for (action, want) in actions.iter().zip(want) {
                run(&mut reduced, action);
                assert_eq!(layout(&mut reduced), want, "{action}: the end state at once");
                settle_then_idle(&mut reduced);
            }
        },
    );
}
