//! Layout at 125–200 % (M5.U2): hairlines are `round(scale)` whole device px (AC-TOK-07, drawn over their boxes by
//! `theme::Hairlines` so the wider stroke takes no room), and the layout scales proportionally with no chrome text
//! cut short (AC-A11Y-10), at the default window and at the window's minimum size.
//!
//! GPUI lays out in device px with every authored length rounded half toward zero, so positions drift by a device
//! px per rounded length along a row; sizes stay within one device px of the 100 % frame, which is what the check
//! holds them to (MAN-DPI "layout sizes match within ±1 device px").

use std::sync::Arc;

use crate::harness::{Scenario, Spec, case, ids::Rect, probe::Edge, render::Shot, spec::Rgb};

/// The `s-scale-*` scenarios: c3-main at each `a11y.scales` value above 1.
const SCALED: [(&str, f32); 3] = [("s-scale-125", 1.25), ("s-scale-150", 1.5), ("s-scale-200", 2.0)];

/// The window's minimum size (`metrics.window.min_width` × `min_height`).
fn min_window() -> (f32, f32) {
    let min = zookeepr_app::ui::titlebar::min_size();
    (f32::from(min.width), f32::from(min.height))
}

fn line() -> Rgb {
    Spec::get().color("line")
}

/// The device column of `shot`'s row `y` (logical) from logical `x0` to `x1`.
fn row(shot: &Shot, y: f32, x0: f32, x1: f32) -> Vec<Rgb> {
    let s = shot.scale;
    let y = (y * s) as u32;
    ((x0 * s).floor() as u32..(x1 * s).ceil() as u32)
        .map(|x| shot.pixel(x, y))
        .collect()
}

/// The rail's hairline, right of the 44 px rail: one solid run of round(scale) `line` device px between `bg`.
fn assert_rail_hairline(shot: &Shot) {
    let rail = shot.bounds_of("rail");
    let samples = row(shot, rail.center().1 + 100.0, rail.right() - 3.0, rail.right() + 4.0);
    let bg = Spec::get().color("bg");
    let runs: Vec<usize> = samples
        .split(|c| *c != line())
        .map(<[Rgb]>::len)
        .filter(|n| *n > 0)
        .collect();
    let want = shot.scale.round() as usize;
    assert_eq!(
        runs,
        vec![want],
        "{}@{}: the rail hairline is not one run of {want} px: {samples:?}",
        shot.scenario,
        shot.scale
    );
    assert!(
        samples.iter().all(|c| *c == line() || *c == bg),
        "{}@{}: partial blends beside the rail hairline: {samples:?}",
        shot.scenario,
        shot.scale
    );
}

/// The chrome's hairlines: the rail's, the panel's edge, its head and search row, the Agents seam, the strip's bottom and
/// every tab's right edge.
fn assert_hairlines(shot: &Shot) {
    assert_rail_hairline(shot);
    for (id, edge) in [
        ("panel", Edge::Right),
        ("panel.head", Edge::Bottom),
        ("panel.search", Edge::Bottom),
        ("panel.agents", Edge::Top),
        ("tabs", Edge::Bottom),
    ] {
        shot.probe_hairline(id, edge, line());
    }
    let tabs = shot.strip_tabs();
    assert!(!tabs.is_empty(), "{}: no tabs", shot.scenario);
    for tab in tabs {
        shot.probe_hairline(&tab.id, Edge::Right, line());
    }
}

#[test]
fn ac_tok_07_hairlines_are_round_scale_device_px() {
    case(
        "ac_tok_07_hairlines_are_round_scale_device_px",
        Some("AC-TOK-07"),
        "s-scale-150",
        "probe",
        || {
            assert_hairlines(&Scenario::new("c3-main").render());
            for (id, scale) in SCALED {
                let shot = Scenario::new(id).render();
                assert_eq!(shot.scale, scale, "{id}");
                assert_hairlines(&shot);
            }
        },
    );
}

/// `a`'s and `b`'s chrome lines are the same text, except that a label cut with an ellipsis at both scales may be
/// cut one character apart (its box is a device px narrower or wider): nothing cut at 100 % is cut at `b`'s scale.
fn assert_same_text(a: &Shot, b: &Shot) {
    // A line is told once however often it is painted (the frame shapes it once), and two labels cut apart at one scale
    // may be cut alike at another: so each cut label counts as the same line.
    let told = |shot: &Shot| {
        let mut lines: Vec<String> = Vec::new();
        for line in shot.text().strings() {
            let line = if line.ends_with('…') { "…".to_owned() } else { line };
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        lines
    };
    assert_eq!(
        told(b),
        told(a),
        "{}@{}: other chrome lines than at 100 %",
        b.scenario,
        b.scale
    );
}

/// Every element drawn at 100 % is drawn at `scaled`'s scale, nothing clipped, at the same size within one device px;
/// the regions (rail, panel, strip, terminal) also keep their place within one device px.
fn assert_proportional(base: &Shot, scaled: &Shot) {
    let tol = 1.0 / scaled.scale + 1e-3;
    let what = format!("{}@{}", scaled.scenario, scaled.scale);
    for b in base.ids.iter().filter(|b| b.visible) {
        let got = scaled
            .id(&b.id)
            .unwrap_or_else(|| panic!("{what}: {} is not drawn", b.id));
        assert!(got.visible, "{what}: {} is clipped", b.id);
        // What is cut to fit between two others snaps to the device px at both its edges, each within one.
        let edges = (got.bounds.x - b.bounds.x).abs() <= tol && (got.bounds.right() - b.bounds.right()).abs() <= tol;
        assert!(
            (edges || (got.bounds.w - b.bounds.w).abs() <= tol) && (got.bounds.h - b.bounds.h).abs() <= tol,
            "{what}: {} is {:?}, {:?} at 100 %",
            b.id,
            got.bounds,
            b.bounds
        );
    }
    let extra: Vec<&str> = scaled
        .ids
        .iter()
        .filter(|s| s.visible && !base.has_id(&s.id))
        .map(|s| s.id.as_str())
        .collect();
    assert!(extra.is_empty(), "{what}: drawn only at this scale: {extra:?}");
    let near = |a: Rect, b: Rect| {
        [(a.x, b.x), (a.y, b.y), (a.right(), b.right()), (a.bottom(), b.bottom())]
            .iter()
            .all(|(p, q)| (p - q).abs() <= tol)
    };
    // The panel is gone at the minimum window with custom chrome (AC-TABS-27).
    for id in ["rail", "panel", "tabs", "term"]
        .into_iter()
        .filter(|id| base.has_id(id))
    {
        let (a, b) = (base.bounds_of(id), scaled.bounds_of(id));
        assert!(near(a, b), "{what}: {id} is {b:?}, {a:?} at 100 %");
    }
    assert_same_text(base, scaled);
}

fn at(size: Option<(f32, f32)>, scale: f32) -> Arc<Shot> {
    let scenario = Scenario::new("c3-main").scale(scale);
    match size {
        Some((w, h)) => scenario.size(w, h),
        None => scenario,
    }
    .render()
}

/// One test per scale, each rendering its own scale against the shared 100 % shot (`limits.max_test_ms`).
fn layout_scales_proportionally(scale: (&str, f32)) {
    assert_proportional(&at(None, 1.0), &Scenario::new(scale.0).render());
}

#[test]
fn ac_a11y_10_the_layout_scales_proportionally_at_125() {
    case(
        "ac_a11y_10_the_layout_scales_proportionally_at_125",
        Some("AC-A11Y-10"),
        "s-scale-125",
        "layout",
        || layout_scales_proportionally(SCALED[0]),
    );
}

#[test]
fn ac_a11y_10_the_layout_scales_proportionally_at_150() {
    case(
        "ac_a11y_10_the_layout_scales_proportionally_at_150",
        Some("AC-A11Y-10"),
        "s-scale-150",
        "layout",
        || layout_scales_proportionally(SCALED[1]),
    );
}

#[test]
fn ac_a11y_10_the_layout_scales_proportionally_at_200() {
    case(
        "ac_a11y_10_the_layout_scales_proportionally_at_200",
        Some("AC-A11Y-10"),
        "s-scale-200",
        "layout",
        || layout_scales_proportionally(SCALED[2]),
    );
}

/// The window's minimum size (AC-TABS-27) at `scale`: the same layout as at 100 %, nothing clipped. One test per
/// scale, each rendering its own scale against the shared 100 % shot (`limits.max_test_ms`).
fn minimum_window_scales_proportionally(scale: f32) {
    let size = Some(min_window());
    assert_proportional(&at(size, 1.0), &at(size, scale));
}

#[test]
fn ac_a11y_10_the_minimum_window_scales_proportionally_at_125() {
    case(
        "ac_a11y_10_the_minimum_window_scales_proportionally_at_125",
        Some("AC-A11Y-10"),
        "s-scale-125",
        "layout",
        || minimum_window_scales_proportionally(SCALED[0].1),
    );
}

#[test]
fn ac_a11y_10_the_minimum_window_scales_proportionally_at_150() {
    case(
        "ac_a11y_10_the_minimum_window_scales_proportionally_at_150",
        Some("AC-A11Y-10"),
        "s-scale-150",
        "layout",
        || minimum_window_scales_proportionally(SCALED[1].1),
    );
}

#[test]
fn ac_a11y_10_the_minimum_window_scales_proportionally_at_200() {
    case(
        "ac_a11y_10_the_minimum_window_scales_proportionally_at_200",
        Some("AC-A11Y-10"),
        "s-scale-200",
        "layout",
        || minimum_window_scales_proportionally(SCALED[2].1),
    );
}
