//! How the panel's drags feel (M1.U25, M3.U13): the panel edge and the section splitters follow the pointer in the
//! very frame each move draws, through clamps and over the terminal, keep the released size, and while the button
//! is held the drag owns the pointer: nothing under it lights up. AC-PANEL-32, AC-PANEL-42.

use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, px};
use zookeepr_app::vm::panel::{DEFAULT_WIDTH, clamp};

use crate::harness::{
    Scenario, case,
    fake_core::{real_id, settle},
    render::{Driver, Shot},
};

fn dispatch(d: &mut Driver, event: PlatformInput) {
    d.cx.update_window(d.window, |_, window, cx| window.dispatch_event(event, cx))
        .expect("window open");
    d.cx.run_until_parked();
}

fn at(x: f32, y: f32) -> Point<gpui::Pixels> {
    Point { x: px(x), y: px(y) }
}

pub(crate) fn move_to(d: &mut Driver, (x, y): (f32, f32), held: bool) {
    dispatch(
        d,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(x, y),
            pressed_button: held.then_some(MouseButton::Left),
            ..Default::default()
        }),
    );
}

pub(crate) fn press(d: &mut Driver, (x, y): (f32, f32)) {
    move_to(d, (x, y), false);
    dispatch(
        d,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(x, y),
            click_count: 1,
            ..Default::default()
        }),
    );
}

pub(crate) fn release(d: &mut Driver, (x, y): (f32, f32)) {
    dispatch(
        d,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at(x, y),
            click_count: 1,
            ..Default::default()
        }),
    );
}

/// Up to the panel's edge, the frame the app drew for the last event is the one a fresh draw gives: the move is on
/// screen at once. The terminal beside it is not compared: its program may draw between the two. Returns the fresh frame.
fn assert_on_screen(d: &mut Driver, what: &str) -> Shot {
    let shown = d.presented();
    let fresh = d.capture();
    let edge = fresh.bounds_of("panel.resize");
    let width = (edge.x + edge.w).ceil() as u32;
    let panel = |frame: &image::RgbaImage| image::imageops::crop_imm(frame, 0, 0, width, frame.height()).to_image();
    assert!(
        panel(&shown) == panel(fresh.pixels()),
        "{what}: the drawn frame lags the drag"
    );
    fresh
}

/// A point where the pointer lights nothing up: the terminal's middle.
fn neutral(d: &mut Driver) -> (f32, f32) {
    d.bounds_now("term").center()
}

#[test]
fn ac_panel_32_b_the_edge_follows_the_pointer_in_every_frame() {
    case(
        "ac_panel_32_b_the_edge_follows_the_pointer_in_every_frame",
        Some("AC-PANEL-32"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let (x, y) = d.bounds_now("panel.resize").center();
            let origin = d.bounds_now("panel.resize").x;
            let off = |dx: f32| clamp(DEFAULT_WIDTH as f32 + dx) as f32 - DEFAULT_WIDTH as f32;
            press(&mut d, (x, y));
            // Small and large steps, past the maximum and over the terminal, back past the minimum.
            for dx in [1.0, 4.0, 23.0, 179.0, 260.0, 120.0, -15.0, -140.0] {
                move_to(&mut d, (x + dx, y), true);
                let shot = assert_on_screen(&mut d, &format!("dx {dx}"));
                let shown = shot.bounds_of("panel.resize").x - origin;
                assert_eq!(shown, off(dx), "dx {dx}: the edge is off the pointer");
            }
            release(&mut d, (x - 140.0, y));
            let shot = assert_on_screen(&mut d, "release");
            assert_eq!(
                shot.bounds_of("panel.resize").x - origin,
                off(-140.0),
                "the released width moved"
            );
        },
    );
}

/// Past the minimum the pointer leaves the narrowed panel's edge and rests on a tree row; the row stays as it is
/// until the release (no hover fill under a drag), exactly as with the pointer away from it.
#[test]
fn ac_panel_32_c_a_width_drag_owns_the_pointer() {
    case(
        "ac_panel_32_c_a_width_drag_owns_the_pointer",
        Some("AC-PANEL-32"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let row = format!("panel.tree.row:{}", real_id("base-c3", "w_fix_pty"));
            let (_, y) = d.bounds_now(&row).center();
            let (x, _) = d.bounds_now("panel.resize").center();
            let end = (x - 80.0, y);
            press(&mut d, (x, y));
            for step in 1..=4 {
                move_to(&mut d, (x - 20.0 * step as f32, y), true);
            }
            // The narrower panel made the terminal wider, whose program draws its screen again: not mid-way in one of
            // the two frames compared.
            settle(&mut d);
            let held = d.capture();
            assert!(held.bounds_of(&row).contains_point(end), "the pointer rests on {row}");
            release(&mut d, end);
            let away = neutral(&mut d);
            move_to(&mut d, away, false);
            settle(&mut d);
            let after = d.capture();
            assert!(
                held.pixels() == after.pixels(),
                "a row under the held drag looked hovered"
            );
        },
    );
}

/// The Agents splitter dragged up past what Projects can give: every frame shows the boundary where the move left
/// it, and the rows the pointer crosses stay unhovered while the button is held.
#[test]
fn ac_panel_42_b_a_splitter_drag_follows_and_owns_the_pointer() {
    case(
        "ac_panel_42_b_a_splitter_drag_follows_and_owns_the_pointer",
        Some("AC-PANEL-42"),
        "s-panel-sections",
        "interact",
        || {
            let mut d = Scenario::new("s-panel-sections").open();
            let (x, y) = d.bounds_now("panel.split:agents").center();
            // The pointer ends on the topmost tree row, far past where Projects stops giving.
            let first = d.capture();
            let top = first
                .ids_matching("panel.tree.row:")
                .into_iter()
                .filter(|b| b.visible)
                .map(|b| b.bounds)
                .min_by(|a, b| a.y.total_cmp(&b.y))
                .expect("tree rows");
            let end = (x, top.center().1);
            let height = |d: &mut Driver| d.bounds_now("panel.agents").h;
            let before = height(&mut d);
            press(&mut d, (x, y));
            let mut last = before;
            for dy in [-1.0, -13.0, -90.0, (end.1 - y) / 2.0, end.1 - y] {
                move_to(&mut d, (x, y + dy), true);
                let now = assert_on_screen(&mut d, &format!("dy {dy}"))
                    .bounds_of("panel.agents")
                    .h;
                assert!(
                    now >= last,
                    "dy {dy}: the Agents list shrank on an upward drag ({last} → {now})"
                );
                if now - before < -dy - 1.0 {
                    // Stopped by the Projects minimum: it stays stopped.
                    last = now;
                    continue;
                }
                assert!((now - before + dy).abs() <= 1.0, "dy {dy}: {before} → {now}");
                last = now;
            }
            let held = d.capture();
            assert!(
                held.ids_matching("panel.tree.row:")
                    .iter()
                    .any(|b| b.visible && b.bounds.contains_point(end)),
                "the pointer rests on a tree row"
            );
            release(&mut d, end);
            assert_eq!(height(&mut d), last, "the released height is the dragged one");
            let away = neutral(&mut d);
            move_to(&mut d, away, false);
            let after = d.capture();
            assert!(
                held.pixels() == after.pixels(),
                "a row under the held splitter drag looked hovered"
            );
        },
    );
}
