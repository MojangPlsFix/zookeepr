//! Overlay tokens (M1.U19, M2.U3, M1.U14): `line_strong` edges and button borders (AC-TOK-08), no shadow
//! (AC-TOK-09), radius ≤ `metrics.radius_max` (AC-TOK-11), the input selection fill (AC-TOK-14) and the scrim over
//! the whole window (AC-TOK-15). One test per scenario keeps each within `limits.max_test_ms`.

use std::sync::Arc;

use super::scan::dimmed;
use crate::harness::{Scenario, Spec, case, probe::Edge, render::Shot, scan::explained, spec::Rgb};

const EDGES: [Edge; 4] = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];

fn color(token: &str) -> Rgb {
    Spec::get().color(token)
}

/// The frame captured just before the step that opened `scenario`'s overlay: the state after its first `kept`
/// fixture steps (with none, on base-c3, that is c3-main's frame).
fn base_shot(scenario: &str, kept: usize) -> Arc<Shot> {
    let mut base = Scenario::new(scenario);
    if kept == 0 && base.fixture.base.as_deref() == Some("base-c3") {
        return Scenario::new("c3-main").render();
    }
    base.fixture.step.truncate(kept);
    base.step(&format!("base before step {kept}"), |_| {}).render()
}

/// The outermost device pixel of `id` at the middle of each side is `token`, and the pixel inside it is not
/// (one border, not a doubled one). Content of the scrimmed frame may touch the edge from outside, so the
/// sample is the border pixel itself rather than a profile across it.
fn edge_samples(shot: &Shot, id: &str, token: &str) {
    let tol = Spec::get().limits.probe_channel_tolerance;
    let want = color(token);
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let run = shot.scale.round().max(1.0) as u32;
    for edge in EDGES {
        let (border, inner) = match edge {
            Edge::Top => ((cx, y0), (cx, y0 + run)),
            Edge::Bottom => ((cx, y1 - 1), (cx, y1 - 1 - run)),
            Edge::Left => ((x0, cy), (x0 + run, cy)),
            Edge::Right => ((x1 - 1, cy), (x1 - 1 - run, cy)),
        };
        let got = shot.pixel(border.0, border.1);
        assert!(
            got.max_channel_delta(want) <= tol,
            "{}: {id} {edge:?} edge at {border:?} = {got}, expected {token} {want}",
            shot.scenario
        );
        let inside = shot.pixel(inner.0, inner.1);
        assert!(
            inside.max_channel_delta(want) > tol,
            "{}: {id} {edge:?} edge is doubled at {inner:?}",
            shot.scenario
        );
    }
}

/// AC-TOK-08: the overlay's outer edge samples `line_strong` at the middle of each side.
fn overlay_edge(shot: &Shot, overlay: &str) {
    edge_samples(shot, overlay, "line_strong");
}

/// AC-TOK-08: a button's border is `token` at the middle of each side.
fn button_border(shot: &Shot, id: &str, token: &str) {
    edge_samples(shot, id, token);
}

/// AC-TOK-09: the 12 px band outside the overlay is the base frame under the scrim, unchanged otherwise.
fn no_shadow(shot: &Shot, overlay: &str, base: &Shot) {
    let scrim = Spec::get().raw["colors"]["scrim_opacity"]
        .as_float()
        .expect("colors.scrim_opacity") as f32;
    shot.no_shadow(overlay, base, scrim, &[]);
}

/// AC-TOK-15: outside the overlay every base `fill_selected` pixel reads `fill_selected × (1 − scrim_opacity)` ±1
/// and every base `bg` pixel stays `bg`, over the rail, panel, tabs and terminal alike.
fn scrim_covers_window(shot: &Shot, overlay: &str, base: &Shot) {
    let (bg, selected) = (color("bg"), color("fill_selected"));
    let dim = dimmed(selected);
    let (ox0, oy0, ox1, oy1) = shot.device_rect(shot.bounds_of(overlay));
    let (w, h) = shot.pixels().dimensions();
    let (mut checked, mut bad) = (0, Vec::new());
    for y in 0..h {
        for x in 0..w {
            if x >= ox0 && x < ox1 && y >= oy0 && y < oy1 {
                continue;
            }
            let (was, now) = (base.pixel(x, y), shot.pixel(x, y));
            let want = if was == selected {
                checked += 1;
                dim
            } else if was == bg {
                bg
            } else {
                continue;
            };
            if now.max_channel_delta(want) > 1 && bad.len() < 20 {
                bad.push((x, y, was.hex(), now.hex()));
            }
        }
    }
    assert!(
        checked > 0,
        "{}: no fill_selected pixel outside the overlay",
        shot.scenario
    );
    assert!(
        bad.is_empty(),
        "{}: not under the scrim (x, y, base, now): {bad:?}",
        shot.scenario
    );
}

/// Every corner of `id`: the pixels `metrics.radius_max` in from the corner along both sides already equal the
/// edge colour sampled at the middle of those sides.
fn corners_within_radius(shot: &Shot, id: &str) {
    let tol = Spec::get().limits.probe_channel_tolerance;
    let r = (Spec::get().raw["metrics"]["radius_max"]
        .as_integer()
        .expect("radius_max") as f32
        * shot.scale)
        .round() as u32;
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    let (x1, y1) = (x1 - 1, y1 - 1);
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let (top, bottom, left, right) = (
        shot.pixel(cx, y0),
        shot.pixel(cx, y1),
        shot.pixel(x0, cy),
        shot.pixel(x1, cy),
    );
    let points = [
        ((x0 + r, y0), top),
        ((x1 - r, y0), top),
        ((x0 + r, y1), bottom),
        ((x1 - r, y1), bottom),
        ((x0, y0 + r), left),
        ((x0, y1 - r), left),
        ((x1, y0 + r), right),
        ((x1, y1 - r), right),
    ];
    for ((x, y), edge) in points {
        let got = shot.pixel(x, y);
        assert!(
            got.max_channel_delta(edge) <= tol,
            "{}: {id} at device ({x}, {y}) = {got}, edge {edge}: radius beyond {r} device px",
            shot.scenario
        );
    }
}

#[test]
fn ac_tok_08_09_15_s_palette_empty() {
    case(
        "ac_tok_08_09_15_s_palette_empty",
        Some("AC-TOK-08"),
        "s-palette-empty",
        "probe",
        || {
            let shot = Scenario::new("s-palette-empty").render();
            let base = base_shot("s-palette-empty", 0);
            overlay_edge(&shot, "palette");
            no_shadow(&shot, "palette", &base);
            scrim_covers_window(&shot, "palette", &base);
        },
    );
}

#[test]
fn ac_tok_08_09_15_f3_palette() {
    case(
        "ac_tok_08_09_15_f3_palette",
        Some("AC-TOK-08"),
        "f3-palette",
        "probe",
        || {
            let shot = Scenario::new("f3-palette").render();
            let base = base_shot("f3-palette", 0);
            overlay_edge(&shot, "palette");
            no_shadow(&shot, "palette", &base);
            scrim_covers_window(&shot, "palette", &base);
        },
    );
}

#[test]
fn ac_tok_08_09_11_15_c3_edit_project() {
    case(
        "ac_tok_08_09_11_15_c3_edit_project",
        Some("AC-TOK-08"),
        "c3-edit-project",
        "probe",
        || {
            let shot = Scenario::new("c3-edit-project").render();
            let base = base_shot("c3-edit-project", 0);
            overlay_edge(&shot, "modal");
            // The name field has focus: both buttons are unfocused.
            for id in ["modal.btn:cancel", "modal.btn:primary"] {
                button_border(&shot, id, "line_strong");
            }
            no_shadow(&shot, "modal", &base);
            scrim_covers_window(&shot, "modal", &base);
            for id in ["modal", "modal.btn:cancel", "modal.btn:primary"] {
                corners_within_radius(&shot, id);
            }
        },
    );
}

#[test]
fn ac_tok_08_09_11_15_s_confirm_shell_child() {
    case(
        "ac_tok_08_09_11_15_s_confirm_shell_child",
        Some("AC-TOK-08"),
        "s-confirm-shell-child",
        "probe",
        || {
            let shot = Scenario::new("s-confirm-shell-child").render();
            let base = base_shot("s-confirm-shell-child", 1);
            overlay_edge(&shot, "dialog");
            // Cancel has focus (AC-MODAL-28): `fg_strong`; the unfocused action is `line_strong`.
            button_border(&shot, "dialog.btn:action", "line_strong");
            button_border(&shot, "dialog.btn:cancel", "fg_strong");
            no_shadow(&shot, "dialog", &base);
            scrim_covers_window(&shot, "dialog", &base);
            for id in ["dialog", "dialog.btn:cancel", "dialog.btn:action"] {
                corners_within_radius(&shot, id);
            }
        },
    );
}

#[test]
fn ac_tok_11_c3_main_rail_buttons() {
    case(
        "ac_tok_11_c3_main_rail_buttons",
        Some("AC-TOK-11"),
        "c3-main",
        "probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let rail: Vec<String> = shot
                .ids
                .iter()
                .filter(|b| b.id.starts_with("rail.env:") || b.id == "rail.search" || b.id == "rail.config")
                .map(|b| b.id.clone())
                .collect();
            assert!(rail.len() >= 3, "c3-main rail buttons: {rail:?}");
            for id in &rail {
                corners_within_radius(&shot, id);
            }
        },
    );
}

#[test]
fn ac_tok_14_input_selection_backs_selected_text() {
    case(
        "ac_tok_14_input_selection_backs_selected_text",
        Some("AC-TOK-14"),
        "c3-edit-worktree",
        "probe",
        || {
            let spec = Spec::get();
            let tol = spec.limits.probe_channel_tolerance;
            let shot = Scenario::new("c3-edit-worktree").render();
            let selection = color("input_selection");
            let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of("modal.name"));
            // The selection rect: the bounding box of the `input_selection` pixels in the field.
            let mut rect: Option<(u32, u32, u32, u32)> = None;
            for y in y0..y1 {
                for x in x0..x1 {
                    if shot.pixel(x, y).max_channel_delta(selection) <= tol {
                        rect = Some(match rect {
                            None => (x, y, x + 1, y + 1),
                            Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x + 1), d.max(y + 1)),
                        });
                    }
                }
            }
            let (sx0, sy0, sx1, sy1) = rect.unwrap_or_else(|| panic!("no input_selection in modal.name"));
            // It backs the whole alias: at least one text line tall and wider than a few glyphs.
            assert!(
                sy1 - sy0 >= (14.0 * shot.scale) as u32 && sx1 - sx0 >= (40.0 * shot.scale) as u32,
                "selection rect {:?} is not a text selection",
                (sx0, sy0, sx1, sy1)
            );
            // No other fill inside it: every pixel is the selection or its text over it.
            let allowed = [selection, color("fg"), color("fg_strong")];
            let blend = spec.limits.scan_blend_distance;
            let mut bad = Vec::new();
            for y in sy0..sy1 {
                for x in sx0..sx1 {
                    let p = shot.pixel(x, y);
                    if !explained(p, &allowed, tol, blend) && bad.len() < 20 {
                        bad.push((x, y, p.hex()));
                    }
                }
            }
            assert!(bad.is_empty(), "other fills in the selection rect: {bad:?}");
        },
    );
}
