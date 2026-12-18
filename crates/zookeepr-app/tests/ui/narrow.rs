//! Narrow windows (accepted default 2026-12-17, AC-TABS-27): the caption buttons always end inside the window's
//! right edge, the work column keeps the caption buttons, the drag gap, `+` and one tab, and the panel gives way
//! first, narrowing to `metrics.panel.width_min`, then collapsing on its own (the saved preference unchanged) and
//! coming back as the window widens.

use gpui::{px, size};
use zookeepr_app::ui::root::RootView;

use crate::harness::{Backend, Scenario, case, render::Driver};
use crate::tree::root_of;

const HEIGHT: f32 = 600.0;

fn open(width: f32) -> Driver {
    let mut d = Scenario::new("c3-main")
        .size(width, HEIGHT)
        .backend(Backend::NoGpu)
        .open();
    crate::harness::fake_core::settle(&mut d);
    d
}

/// The window is resized to `width` × [`HEIGHT`], as the OS reports a resize.
fn resize(d: &mut Driver, width: f32) {
    d.cx.update_window(d.window, |_, window, _| window.resize(size(px(width), px(HEIGHT))))
        .expect("window open");
    let scale =
        d.cx.update_window(d.window, |_, window, _| window.scale_factor())
            .expect("window open");
    d.cx.simulate_window_scale_factor_change(d.window, scale);
    d.cx.run_until_parked();
}

/// The window moves to a display at `scale`, as the harness opens every scene at its scale.
fn rescale(d: &mut Driver, scale: f32) {
    d.cx.simulate_window_scale_factor_change(d.window, scale);
    d.scale = scale;
    crate::harness::fake_core::settle(d);
}

/// `ui.json`'s panel: shown, and its width.
fn saved_panel(d: &mut Driver) -> (bool, u32) {
    let root = root_of(d);
    d.cx.update(|cx| {
        let panel = root.read(cx).ui_state().panel;
        (panel.visible, panel.width)
    })
}

fn run(d: &mut Driver, action: &str) {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| {
        root.update(cx, |r: &mut RootView, cx| r.run_action(action, window, cx))
    })
    .expect("window open");
    d.cx.run_until_parked();
}

/// The caption buttons end at the window's right edge, side by side and inside it (with server-side decorations,
/// which draw none, the strip and its `+` end inside it). At a fractional scale the window's edge is its width in
/// whole device px, and GPUI's layout rounding may leave the buttons one device px short of it.
fn assert_caption_inside(d: &mut Driver, logical_width: f32) {
    let shot = d.capture();
    let tol = shot.layout_tolerance() + 1e-3;
    let width = (logical_width * shot.scale).round() / shot.scale;
    if !chrome(d).caption_buttons() {
        assert!(
            (shot.bounds_of("tabs").right() - width).abs() <= tol,
            "{width}: the strip ends at the edge"
        );
        assert!(shot.bounds_of("tabs.add").right() <= width + tol, "{width}: `+` inside");
        return;
    }
    let (min, max, close) = (
        shot.bounds_of("tabs.ctl:min"),
        shot.bounds_of("tabs.ctl:max"),
        shot.bounds_of("tabs.ctl:close"),
    );
    assert!(
        (close.right() - width).abs() <= tol,
        "{width}: close ends at the edge: {close:?}"
    );
    assert!(
        min.x >= -tol && min.right() <= max.x + tol && max.right() <= close.x + tol,
        "{width}: in order"
    );
    for id in ["tabs.ctl:min", "tabs.ctl:max", "tabs.ctl:close"] {
        let b = shot.bounds_of(id);
        assert!(shot.ids_matching(id).iter().all(|r| r.visible), "{width}: {id} drawn");
        assert!(b.w > 0.0 && b.right() <= width + tol, "{width}: {id} inside: {b:?}");
    }
}

/// At 300, 480 and 640 px the caption buttons stay inside the window, and the panel is drawn as wide as fits beside
/// the work column's minimum (with custom chrome: narrowed at 640, collapsed on its own at 480 and 300): collapsed,
/// there is no panel, the worktree label shows without the show-panel tool, and `ui.json` still says shown at its
/// width.
#[test]
fn ac_tabs_27_a_caption_buttons_stay_inside_narrow_windows() {
    case(
        "ac_tabs_27_a_caption_buttons_stay_inside_narrow_windows",
        Some("AC-TABS-27"),
        "c3-main",
        "layout",
        || {
            for width in [300.0, 480.0, 640.0] {
                let mut d = open(width);
                assert_caption_inside(&mut d, width);
                let work = work_min(&mut d);
                let shot = d.capture();
                if let Some(room) = zookeepr_app::vm::panel::room(width, work) {
                    assert_eq!(
                        shot.bounds_of("panel").w,
                        room.min(220) as f32,
                        "{width}: the panel fits"
                    );
                    assert!(
                        shot.bounds_of("tabs").w >= work - 0.5,
                        "{width}: the work column keeps its minimum"
                    );
                    let viewport = shot.bounds_of("tabs.viewport");
                    assert!(
                        viewport.w >= zookeepr_app::vm::tabs::TAB_MIN_WIDTH - 0.5,
                        "{width}: one tab"
                    );
                } else {
                    shot.assert_absent("panel");
                    shot.assert_absent("tabs.show_panel");
                    // Below the window's minimum width (the OS keeps it there) the label may have no room left.
                    let min = f32::from(zookeepr_app::ui::titlebar::min_size().width);
                    if width >= min {
                        assert!(shot.has_id("tabs.worktree"), "{width}: the worktree label shows");
                    }
                }
                assert_eq!(
                    saved_panel(&mut d),
                    (true, 220),
                    "{width}: the saved preference is unchanged"
                );
            }
        },
    );
}

fn chrome(d: &mut Driver) -> zookeepr_app::vm::tabs::Chrome {
    d.cx.update_window(d.window, |_, window, cx| zookeepr_app::ui::titlebar::chrome(window, cx))
        .expect("window open")
}

/// The work column's minimum in this window's chrome.
fn work_min(d: &mut Driver) -> f32 {
    zookeepr_app::vm::panel::work_min_width(chrome(d))
}

/// The rail and its hairline.
const RAIL: f32 = 45.0;

/// Narrowing a window collapses the panel on its own and widening brings it back at its width; while collapsed,
/// `sidebar.toggle` changes nothing, and the saved preference never changes.
#[test]
fn ac_tabs_27_b_the_panel_collapses_and_comes_back() {
    case(
        "ac_tabs_27_b_the_panel_collapses_and_comes_back",
        Some("AC-TABS-27"),
        "c3-main",
        "interact, layout",
        || {
            let mut d = open(1280.0);
            assert_eq!(d.bounds_now("panel").w, 220.0);
            let work = work_min(&mut d);
            let narrowed = RAIL + work + 211.0;
            resize(&mut d, narrowed);
            assert_eq!(d.bounds_now("panel").w, 211.0, "narrowed to fit");
            assert_caption_inside(&mut d, narrowed);
            let collapsed = RAIL + work + 150.0;
            resize(&mut d, collapsed);
            let shot = d.capture();
            shot.assert_absent("panel");
            shot.assert_absent("tabs.show_panel");
            assert!(shot.has_id("tabs.worktree"), "the worktree label shows");
            assert_caption_inside(&mut d, collapsed);
            run(&mut d, "sidebar.toggle");
            d.capture().assert_absent("panel");
            assert_eq!(saved_panel(&mut d), (true, 220), "the toggle did nothing");
            resize(&mut d, 900.0);
            let shot = d.capture();
            assert_eq!(shot.bounds_of("panel").w, 220.0, "back at its width");
            shot.assert_absent("tabs.worktree");
            assert_eq!(saved_panel(&mut d), (true, 220));
        },
    );
}

/// The window at its minimum size, at every `a11y.scales` value: the caption buttons (custom chrome) or the strip and
/// `+` end inside the window, and the work column keeps room for one tab, with the panel collapsed on its own (custom
/// chrome; the worktree label has given way too) or fitted beside the work column's minimum.
#[test]
fn ac_tabs_27_d_the_minimum_window_at_every_scale() {
    case(
        "ac_tabs_27_d_the_minimum_window_at_every_scale",
        Some("AC-TABS-27"),
        "c3-main",
        "layout",
        || {
            let min = zookeepr_app::ui::titlebar::min_size();
            let (width, height) = (f32::from(min.width), f32::from(min.height));
            let mut d = Scenario::new("c3-main")
                .size(width, height)
                .backend(Backend::NoGpu)
                .open();
            for &scale in &crate::harness::Spec::get().a11y.scales {
                rescale(&mut d, scale);
                assert_caption_inside(&mut d, width);
                let work = work_min(&mut d);
                let shot = d.capture();
                match zookeepr_app::vm::panel::room(width, work) {
                    Some(_) => assert!(
                        shot.bounds_of("tabs").w >= work - 0.5,
                        "{scale}: the work column's minimum"
                    ),
                    None => shot.assert_absent("panel"),
                }
                let viewport = shot.bounds_of("tabs.viewport");
                assert!(
                    viewport.w >= zookeepr_app::vm::tabs::TAB_MIN_WIDTH - shot.layout_tolerance(),
                    "{scale}: one tab: {viewport:?}"
                );
            }
        },
    );
}

/// The main window's minimum size is the rail and the work column's minimum by `metrics.window.min_height`.
#[test]
fn ac_tabs_27_c_window_minimum_size() {
    case(
        "ac_tabs_27_c_window_minimum_size",
        Some("AC-TABS-27"),
        "c3-main",
        "unit",
        || {
            let min = zookeepr_app::ui::titlebar::min_size();
            let spec = &crate::harness::Spec::get().raw["metrics"]["window"];
            assert_eq!(f32::from(min.width), spec["min_width"].as_integer().unwrap() as f32);
            assert_eq!(f32::from(min.height), spec["min_height"].as_integer().unwrap() as f32);
        },
    );
}
