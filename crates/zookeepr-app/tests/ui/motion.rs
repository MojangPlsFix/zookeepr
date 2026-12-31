//! Slides (D27 as amended 2026-12-17, ui-spec `[motion]`): the palette and the dialogs come in from `open_slide_px` above
//! over `open_slide_ms` and go back out over `close_slide_ms`; every slide ends exactly where the instant layout is, asks
//! for frames only while it lasts, and reduced motion draws the end state at once. The side panes are in `panes.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px,
};
use zookeepr_app::ui::motion::{Leaving, OverlaySlide, Slides};

use crate::harness::render::new_context;
use crate::harness::{Backend, Scenario, Spec, case, render::Driver};
use crate::tree::root_of;

const SCENARIO: &str = "s-unfocused";

fn motion_ms(key: &str) -> u64 {
    Spec::get().motion_value(key) as u64
}

/// An unfocused c3-main (no spinner timer) with slides on, or off as every other test has them.
fn open(slides: bool) -> Driver {
    let mut driver = Scenario::new(SCENARIO).backend(Backend::NoGpu).open();
    driver.slides(slides);
    driver
}

fn run(driver: &mut Driver, action: &str) {
    let root = root_of(driver);
    let ran = driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |r, cx| r.hand(cx).run_action(action, window, cx))
        })
        .expect("window open");
    assert!(ran, "{action} runs");
}

/// Lets one-shot timers run out (the toggle's `ui.json` save, others the scene arms whatever the slides do; the
/// scene's own idle budget is AC-PERF-01's), then nothing may be left: a slide that kept its frames running would
/// still be armed, and requested frames show.
fn settle_then_idle(driver: &mut Driver) {
    driver.deliver_frames();
    driver.advance(SETTLE);
    driver.assert_idle_quiescent(1);
}

/// Longer than any one-shot timer of the scene.
const SETTLE: Duration = Duration::from_secs(30);

/// A sliding-out box's bounds: drawn, but paint-only, so it reads as not visible to the pointer and the harness.
fn leaving(shot: &crate::harness::render::Shot, id: &str) -> crate::harness::ids::Rect {
    let b = shot.id(id).unwrap_or_else(|| panic!("{id} is not drawn"));
    assert!(!b.visible, "{id} sliding out takes no pointer input");
    b.bounds
}

/// Every recorded element and its bounds: the frame's layout.
fn layout(driver: &mut Driver) -> Vec<String> {
    let shot = driver.capture();
    shot.ids_matching("")
        .iter()
        .map(|b| format!("{} {:?} {}", b.id, b.bounds, b.visible))
        .collect()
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

/// The open state's layout, and the closed state's, of an overlay opened by `action` and closed with Escape, slides
/// off.
fn instant_open_and_closed(action: &str) -> (Vec<String>, Vec<String>) {
    let mut instant = open(false);
    let closed = layout(&mut instant);
    run(&mut instant, action);
    let shown = layout(&mut instant);
    instant.keys("escape");
    assert_eq!(layout(&mut instant), closed, "{action}: closed at once with slides off");
    (shown, closed)
}

/// The palette closes by sliding back up `open_slide_px` over `close_slide_ms` (user 2026-12-17), then goes; while
/// it slides out the scrim is gone and its box takes no clicks, and its timer stops with it.
#[test]
fn palette_slides_out_and_ends_on_the_instant_layout() {
    case(
        "palette_slides_out_and_ends_on_the_instant_layout",
        None,
        SCENARIO,
        "perf",
        || {
            let ms = motion_ms("close_slide_ms");
            let px = Spec::get().motion_value("open_slide_px");
            let (_, closed) = instant_open_and_closed("palette.open");

            let mut slid = open(true);
            run(&mut slid, "palette.open");
            settle_then_idle(&mut slid);
            let place = slid.capture().bounds_of("palette");
            slid.keys("escape");
            let root = root_of(&mut slid);
            assert!(
                slid.cx.update(|cx| root.read(cx).palette().is_none()),
                "closed for the app at once"
            );
            let start = slid.capture();
            assert!((leaving(&start, "palette").y - place.y).abs() < 0.01, "starts in place");
            start.assert_absent("palette.scrim");
            slid.advance(Duration::from_millis(ms / 2));
            let mid = leaving(&slid.capture(), "palette").y;
            assert!(
                mid < place.y - px / 2.0 && mid > place.y - px,
                "eased: past half way back up at half time, {mid}"
            );
            slid.advance(Duration::from_millis(ms));
            assert_eq!(layout(&mut slid), closed, "same end state");
            settle_then_idle(&mut slid);
        },
    );
}

/// The Agents page, a dialog-like overlay of its own view, slides out the same way.
#[test]
fn skills_page_slides_out_and_ends_on_the_instant_layout() {
    case(
        "skills_page_slides_out_and_ends_on_the_instant_layout",
        None,
        SCENARIO,
        "perf",
        || {
            let ms = motion_ms("close_slide_ms");
            let (_, closed) = instant_open_and_closed("skills.open");
            let mut slid = open(true);
            run(&mut slid, "skills.open");
            settle_then_idle(&mut slid);
            let place = slid.capture().bounds_of("skills.page").y;
            slid.keys("escape");
            let start = slid.capture();
            assert!((leaving(&start, "skills.page").y - place).abs() < 0.01);
            start.assert_absent("skills.scrim");
            slid.advance(Duration::from_millis(ms / 2));
            assert!(slid.frame_requests() > 0, "a frame is asked for while it slides out");
            assert!(leaving(&slid.capture(), "skills.page").y < place, "on its way up");
            slid.advance(Duration::from_millis(ms));
            assert_eq!(layout(&mut slid), closed, "same end state");
            settle_then_idle(&mut slid);
        },
    );
}

/// An overlay opening while a closed one still slides out replaces it at once (the user's 2026-12-17 regression: a
/// refusal dialog right after a confirmation showed its buttons twice, and a click on `dialog.btn:action` reached
/// the leaving box): only the open dialog's controls are drawn, and a click on them acts.
#[test]
fn an_overlay_opening_replaces_the_one_sliding_out() {
    case(
        "an_overlay_opening_replaces_the_one_sliding_out",
        None,
        SCENARIO,
        "interact",
        || {
            let mut slid = open(true);
            run(&mut slid, "worktree.remove");
            let root = root_of(&mut slid);
            let dialog = |d: &mut Driver| d.cx.update(|cx| root.read(cx).dialog(cx).is_some());
            assert!(dialog(&mut slid), "removing a worktree asks");
            slid.keys("escape");
            leaving(&slid.capture(), "dialog");
            run(&mut slid, "worktree.remove");
            let shot = slid.capture();
            assert_eq!(shot.ids_matching("dialog.btn:action").len(), 1, "one dialog's buttons");
            let titles = shot
                .ids_matching("dialog.title")
                .into_iter()
                .filter(|b| b.id == "dialog.title")
                .count();
            assert_eq!(titles, 1);
            slid.click("dialog.btn:cancel");
            assert!(!dialog(&mut slid), "the click reached the open dialog");
            // The palette over a dialog sliding out, and over a palette sliding out, likewise.
            run(&mut slid, "palette.open");
            slid.keys("escape");
            run(&mut slid, "palette.open");
            let shot = slid.capture();
            let palettes = shot
                .ids_matching("palette")
                .into_iter()
                .filter(|b| b.id == "palette")
                .count();
            assert_eq!(palettes, 1, "one palette");
            shot.assert_absent("dialog");
            settle_then_idle(&mut slid);
        },
    );
}

/// A sliding-out box takes no pointer input (DECISIONS 2026-12-17): a click on a tree row under a dialog during its
/// close slide reaches the row from the moment the close starts, and the row under it shows its hover.
#[test]
fn a_row_under_a_closing_dialog_takes_the_click() {
    case(
        "a_row_under_a_closing_dialog_takes_the_click",
        None,
        SCENARIO,
        "interact",
        || {
            // A window narrow enough for the dialog to lie over the panel's tree.
            let mut slid = Scenario::new(SCENARIO)
                .size(640.0, 800.0)
                .backend(Backend::NoGpu)
                .open();
            slid.slides(true);
            let root = root_of(&mut slid);
            let selected = |d: &mut Driver| {
                d.cx.update(|cx| {
                    root.read(cx)
                        .projects()
                        .read(cx)
                        .tree()
                        .selected_id()
                        .map(str::to_owned)
                })
            };
            let before = selected(&mut slid);
            run(&mut slid, "worktree.remove");
            let shot = slid.capture();
            let dialog = shot.bounds_of("dialog");
            let worktrees: Vec<String> = slid.cx.update(|cx| {
                let tree = root.read(cx).projects().read(cx).tree();
                tree.worktrees()
                    .iter()
                    .map(|w| format!("panel.tree.row:{}", w.id.as_str()))
                    .collect()
            });
            let worktree = |id: &str| worktrees.iter().any(|w| w == id);
            let target = shot
                .ids_matching("panel.tree.row:")
                .into_iter()
                .filter(|b| b.visible && dialog.contains_point(b.bounds.center()))
                .map(|b| (b.id.to_string(), b.bounds.center()))
                .find(|(id, _)| worktree(id) && Some(id.trim_start_matches("panel.tree.row:")) != before.as_deref())
                .expect("an unselected worktree row under the dialog");
            slid.keys("escape");
            let start = slid.capture();
            leaving(&start, "dialog");
            slid.click_at(target.1);
            assert!(
                slid.cx.update(|cx| root.read(cx).dialog(cx).is_none()),
                "nothing reopened"
            );
            assert_eq!(
                selected(&mut slid).as_deref(),
                Some(target.0.trim_start_matches("panel.tree.row:")),
                "the row under the closing dialog opened"
            );
        },
    );
}

/// Under reduced motion the panel collapses and the palette opens and closes at once, with no frame armed.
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
            instant.keys("escape");
            let closed = layout(&mut instant);
            drop(instant);
            let mut reduced = open(true);
            reduced.cx.update(|cx| cx.set_reduce_motion(true));
            for (action, want) in actions.iter().zip(want) {
                run(&mut reduced, action);
                assert_eq!(layout(&mut reduced), want, "{action}: the end state at once");
                settle_then_idle(&mut reduced);
            }
            reduced.keys("escape");
            assert_eq!(layout(&mut reduced), closed, "the palette closed at once");
            settle_then_idle(&mut reduced);
        },
    );
}

/// A box on its way out, and a window that draws it. The clock moves by `between` after the window looked whether it is
/// still on its way, as it does by itself in a real frame.
struct Host {
    leaving: Vec<Leaving>,
    between: Duration,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = Leaving::drawn(&mut self.leaving, window, cx);
        cx.background_executor().advance_clock(self.between);
        div().size_full().children(drawn)
    }
}

#[derive(Default)]
struct Boxed(OverlaySlide);

impl Render for Boxed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.place(div().relative().size(px(10.0)), window, cx)
    }
}

impl Slides for Boxed {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.0
    }
}

/// The slide of a closed box can end while the window is being drawn: it is drawn once more then, and still goes.
#[test]
fn a_box_whose_slide_ends_while_it_is_drawn_goes() {
    let ms = motion_ms("close_slide_ms");
    let (mut cx, _) = new_context(Backend::NoGpu);
    let host = Rc::new(RefCell::new(None));
    let window = Driver::open_view(&mut cx, (400.0, 300.0), Rc::default(), |_, cx| {
        let boxed = cx.new(|_| Boxed::default());
        let leaving = Leaving::start(boxed, cx).into_iter().collect();
        let view = cx.new(|_| Host {
            leaving,
            between: Duration::from_millis(ms),
        });
        *host.borrow_mut() = Some(view.clone());
        view
    });
    let host = host.take().expect("built");
    cx.run_until_parked();
    let left = |cx: &mut HeadlessAppContext| cx.update(|cx| host.read(cx).leaving.len());
    assert_eq!(left(&mut cx), 1, "it was on its way when the window looked");
    cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("the window is open");
    cx.run_until_parked();
    assert_eq!(left(&mut cx), 0, "and is gone in the display's next frame");
}
