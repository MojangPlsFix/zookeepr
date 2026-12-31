//! Overlay scrollbars (accepted default 2026-12-17, ui-spec `[metrics.scrollbar]`, AC-PANEL-44): a scrollable list
//! shows a thumb only while its content overflows, the thumb's length and place follow the scroll, dragging it and
//! pressing the track scroll the list, and nothing ticks while idle.

use std::time::Duration;

use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, px};

use crate::harness::{Backend, Scenario, Spec, case, render::Driver};
use crate::tree::root_of;

const TREE: &str = "panel.tree.list";
const TREE_THUMB: &str = "panel.tree.scrollbar.thumb";

fn metric(key: &str) -> f32 {
    crate::layout::metric("scrollbar", key)
}

fn dispatch(d: &mut Driver, event: PlatformInput) {
    d.cx.update_window(d.window, |_, window, cx| window.dispatch_event(event, cx))
        .expect("window open");
    d.cx.run_until_parked();
}

fn at((x, y): (f32, f32)) -> Point<gpui::Pixels> {
    Point { x: px(x), y: px(y) }
}

/// A left drag from `from` to `to` in `steps` moves, the button held.
fn drag(d: &mut Driver, from: (f32, f32), to: (f32, f32), steps: u32) {
    dispatch(
        d,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(from),
            ..Default::default()
        }),
    );
    dispatch(
        d,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(from),
            click_count: 1,
            ..Default::default()
        }),
    );
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        dispatch(
            d,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
        );
    }
    dispatch(
        d,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at(to),
            click_count: 1,
            ..Default::default()
        }),
    );
}

/// c3-main, settled.
fn c3() -> Driver {
    c3_on(Backend::NoGpu)
}

fn c3_on(backend: Backend) -> Driver {
    let mut d = Scenario::new("c3-main").backend(backend).open();
    crate::harness::fake_core::settle(&mut d);
    d
}

/// c3-main with the Agents section dragged up until the tree overflows its viewport.
fn overflowing_tree() -> Driver {
    let mut d = c3();
    overflow_tree(&mut d);
    d
}

fn overflow_tree(d: &mut Driver) {
    let band = d.bounds_now("panel.split:agents").center();
    let tree = d.bounds_now(TREE);
    drag(d, band, (band.0, tree.y + 40.0), 4);
}

/// The tree's content height: its rows at the 100 % row height.
fn tree_content(d: &mut Driver) -> f32 {
    let root = root_of(d);
    let rows = d.cx.update(|cx| root.read(cx).projects().read(cx).tree().rows().len());
    rows as f32
        * Spec::get().raw["metrics"]["row_height"]
            .as_integer()
            .expect("metrics.row_height") as f32
}

/// The first tree row drawn inside the viewport.
fn first_row(d: &mut Driver) -> String {
    let shot = d.capture();
    let list = shot.bounds_of(TREE);
    shot.ids_matching("panel.tree.row:")
        .into_iter()
        .filter(|b| b.visible && b.bounds.bottom() > list.y + 0.5)
        .min_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y))
        .map(|b| b.id.to_string())
        .expect("a drawn row")
}

/// The tree shows no thumb while its rows fit and one once they overflow: `thumb_width` wide, `inset` from the
/// viewport's right edge, as long as the viewport's share of the rows; it moves with the wheel from the top to the
/// bottom of the track.
#[test]
fn ac_panel_44_a_thumb_shows_while_overflowing_and_follows_the_scroll() {
    case(
        "ac_panel_44_a_thumb_shows_while_overflowing_and_follows_the_scroll",
        Some("AC-PANEL-44"),
        "c3-main",
        "interact, layout",
        || {
            let mut d = c3();
            let content = tree_content(&mut d);
            assert!(d.bounds_now(TREE).h >= content - 0.5, "c3-main's tree fits");
            d.capture().assert_absent(TREE_THUMB);
            overflow_tree(&mut d);
            // The row of the current worktree came along (AC-TREE-33).
            d.wheel(TREE, 100_000.0);
            let shot = d.capture();
            let (list, thumb) = (shot.bounds_of(TREE), shot.bounds_of(TREE_THUMB));
            assert!(list.h < content, "the tree overflows now");
            let tol = shot.layout_tolerance();
            assert!((thumb.w - metric("thumb_width")).abs() <= tol, "{thumb:?}");
            assert!(
                (list.right() - metric("inset") - thumb.right()).abs() <= tol,
                "{thumb:?} in {list:?}"
            );
            let len = (list.h * list.h / content).max(metric("min_thumb"));
            assert!((thumb.h - len).abs() <= 1.0, "length {} for {len}", thumb.h);
            assert!((thumb.y - list.y).abs() <= tol, "at the top");

            d.wheel(TREE, -30.0);
            let down = d.bounds_now(TREE_THUMB);
            assert!(down.y > thumb.y + 0.5, "the thumb moves down with the list");
            d.wheel(TREE, -100_000.0);
            let end = d.bounds_now(TREE_THUMB);
            assert!(
                (end.bottom() - list.bottom()).abs() <= tol,
                "at the bottom: {end:?} in {list:?}"
            );
            d.wheel(TREE, 100_000.0);
            assert!((d.bounds_now(TREE_THUMB).y - list.y).abs() <= tol, "back at the top");
        },
    );
}

/// Dragging the thumb scrolls the list with the pointer and a press on the track beside it jumps a page; the rows
/// under the track are not clicked; afterwards nothing ticks.
#[test]
fn ac_panel_44_b_drag_and_track_press_scroll_and_nothing_ticks() {
    case(
        "ac_panel_44_b_drag_and_track_press_scroll_and_nothing_ticks",
        Some("AC-PANEL-44"),
        "c3-main",
        "interact, perf",
        || {
            let mut d = overflowing_tree();
            let list = d.bounds_now(TREE);
            let thumb = d.bounds_now(TREE_THUMB);
            let top_row = first_row(&mut d);
            let travel = list.h - thumb.h;
            let grab = thumb.center();
            drag(&mut d, grab, (grab.0, grab.1 + travel / 2.0), 3);
            let dragged = d.bounds_now(TREE_THUMB);
            assert!(
                (dragged.y - (thumb.y + travel / 2.0)).abs() <= 1.0,
                "the thumb stays under the pointer: {} → {}",
                thumb.y,
                dragged.y
            );
            assert_ne!(first_row(&mut d), top_row, "the list scrolled");

            // A press on the track above the thumb: a page (one viewport) up; below it: a page down.
            let max = tree_content(&mut d) - list.h;
            let thumb_at = |offset: f32| list.y + travel * (offset / max).clamp(0.0, 1.0);
            let offset = (dragged.y - list.y) / travel * max;
            let selected = |d: &mut Driver| {
                let root = root_of(d);
                d.cx.update(|cx| {
                    root.read(cx)
                        .projects()
                        .read(cx)
                        .tree()
                        .selected_id()
                        .map(str::to_owned)
                })
            };
            let before = selected(&mut d);
            d.click_at((dragged.center().0, list.y + 1.0));
            let up = d.bounds_now(TREE_THUMB).y;
            assert!((up - thumb_at(offset - list.h)).abs() <= 1.0, "a page up: {up}");
            assert_eq!(selected(&mut d), before, "the row under the track was not clicked");
            d.click_at((dragged.center().0, list.bottom() - 1.0));
            let down = d.bounds_now(TREE_THUMB).y;
            assert!((down - thumb_at(offset)).abs() <= 1.0, "a page down: {down}");

            d.advance(Duration::from_secs(30));
            d.assert_idle_quiescent(1);
        },
    );
}

/// The palette's result list has the same thumb while its rows overflow, and none once a query leaves a few.
#[test]
fn ac_panel_44_c_the_palette_list_shows_a_thumb_only_while_overflowing() {
    case(
        "ac_panel_44_c_the_palette_list_shows_a_thumb_only_while_overflowing",
        Some("AC-PANEL-44"),
        "c3-main",
        "interact",
        || {
            let mut d = c3();
            let root = root_of(&mut d);
            d.cx.update_window(d.window, |_, window, cx| {
                root.update(cx, |r, cx| r.hand(cx).run_action("palette.open", window, cx))
            })
            .expect("window open");
            let shot = d.capture();
            let (boxed, thumb) = (shot.bounds_of("palette"), shot.bounds_of("palette.scrollbar.thumb"));
            shot.assert_inside("palette.scrollbar.thumb", "palette");
            let tol = shot.layout_tolerance();
            // The list's right edge is the box's, inside its hairline border.
            let right = boxed.right() - Spec::get().raw["metrics"]["hairline"].as_integer().unwrap_or(1) as f32;
            assert!(
                (right - metric("inset") - thumb.right()).abs() <= tol,
                "{thumb:?} in {boxed:?}"
            );
            d.type_text("zoom in");
            d.capture().assert_absent("palette.scrollbar.thumb");
        },
    );
}

/// With pixels: the thumb is `line_strong` at rest and `muted` under the pointer; nothing else is drawn.
#[test]
fn ac_panel_44_d_thumb_ink_brightens_under_the_pointer() {
    case(
        "ac_panel_44_d_thumb_ink_brightens_under_the_pointer",
        Some("AC-PANEL-44"),
        "c3-main",
        "probe",
        || {
            let mut d = c3_on(Backend::selected());
            overflow_tree(&mut d);
            let shot = d.capture();
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let ink = |shot: &crate::harness::render::Shot| {
                let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(TREE_THUMB));
                shot.pixel((x0 + x1) / 2, (y0 + y1) / 2)
            };
            let spec = Spec::get();
            let token = |key: &str| {
                let name = spec.raw["metrics"]["scrollbar"][key].as_str().expect("a colour token");
                spec.color(name)
            };
            assert_eq!(ink(&shot), token("thumb_color"));
            d.hover(TREE_THUMB);
            let lit = d.capture();
            assert_eq!(ink(&lit), token("thumb_color_active"));
        },
    );
}
