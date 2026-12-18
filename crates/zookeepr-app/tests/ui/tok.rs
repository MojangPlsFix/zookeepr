//! Token rows of the root layout (M1.U3, M1.U4): the all-`bg` first frame, flat `bg` slot interiors, the shared
//! 32 px hairline row and full-height column hairlines, single-pixel hairlines, and the chrome palette scan.

use crate::harness::{Scenario, Spec, case, render::Shot, spec::Rgb, ui_dir};

mod overlays;
mod scan;
mod spacing;

/// Every device pixel of the row `y` from `x0` to `x1` (exclusive) is `token`.
fn row_is(shot: &Shot, y: u32, (x0, x1): (u32, u32), token: &str) {
    let want = Spec::get().color(token);
    let bad: Vec<u32> = (x0..x1).filter(|&x| shot.pixel(x, y) != want).take(10).collect();
    assert!(
        bad.is_empty(),
        "{}: row y = {y} is not {token} at x = {bad:?}",
        shot.scenario
    );
}

/// Every device pixel of the column `x` over the window height is `token`.
fn column_is(shot: &Shot, x: u32, token: &str) {
    let want = Spec::get().color(token);
    let height = shot.pixels().height();
    let bad: Vec<u32> = (0..height).filter(|&y| shot.pixel(x, y) != want).take(10).collect();
    assert!(
        bad.is_empty(),
        "{}: column x = {x} is not {token} at y = {bad:?}",
        shot.scenario
    );
}

#[test]
fn ac_tok_16_first_frame_is_all_bg() {
    case(
        "ac_tok_16_first_frame_is_all_bg",
        Some("AC-TOK-16"),
        "s-first-frame",
        "probe",
        || {
            let shot = Scenario::new("s-first-frame").render();
            shot.probe_region(shot.window_rect(), Spec::get().color("bg"));
            assert_eq!(shot.bounds_of("window.root"), shot.window_rect());
            // Nothing but the root exists before the snapshot: no slot can paint a hairline yet.
            assert_eq!(shot.ids.len(), 1, "{:?}", shot.ids);
        },
    );
}

#[test]
fn ac_tok_03_slot_interiors_are_bg() {
    case(
        "ac_tok_03_slot_interiors_are_bg",
        Some("AC-TOK-03"),
        "c3-main",
        "probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let bg = Spec::get().color("bg");
            for id in ["rail", "panel", "tabs", "term"] {
                shot.probe_rect(id, bg);
            }
        },
    );
}

#[test]
fn ac_tok_05_shared_head_row_and_full_height_columns() {
    case(
        "ac_tok_05_shared_head_row_and_full_height_columns",
        Some("AC-TOK-05"),
        "c3-main",
        "probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let head = Spec::get().raw["metrics"]["panel"]["head_height"]
                .as_integer()
                .unwrap_or(0) as u32;
            let rail = shot.bounds_of("rail").right() as u32;
            let panel_right = shot.bounds_of("panel").right() as u32 - 1;
            // One row from the panel's left edge to the window's right edge, broken only under the active tab
            // (c3-main's t_update_ui_plan, the first tab).
            let active = shot.strip_tabs()[0].bounds;
            let (x0, x1) = (active.x as u32, active.right() as u32);
            row_is(&shot, head - 1, (rail + 1, x0), "line");
            row_is(&shot, head - 1, (x1, 1280), "line");
            let line = Spec::get().color("line");
            let broken = (x0 + 1..x1 - 1).filter(|&x| shot.pixel(x, head - 1) == line).count();
            assert_eq!(broken, 0, "the hairline runs under the active tab");
            column_is(&shot, rail, "line");
            column_is(&shot, panel_right, "line");
        },
    );
}

#[test]
fn ac_tok_06_hairlines_are_single_pixels() {
    case(
        "ac_tok_06_hairlines_are_single_pixels",
        Some("AC-TOK-06"),
        "c3-main",
        "probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let line = Spec::get().color("line");
            let rail = shot.bounds_of("rail").right() as u32;
            let panel_right = shot.bounds_of("panel").right() as u32 - 1;
            for x in [rail, panel_right] {
                for y in [100, 500] {
                    assert_eq!(shot.pixel(x, y), line);
                    assert_ne!(shot.pixel(x - 1, y), line, "doubled column at x = {}", x - 1);
                    assert_ne!(shot.pixel(x + 1, y), line, "doubled column at x = {}", x + 1);
                }
            }
            for x in [100, 700] {
                assert_eq!(shot.pixel(x, 31), line);
                assert_ne!(shot.pixel(x, 30), line, "doubled row at y = 30, x = {x}");
                assert_ne!(shot.pixel(x, 32), line, "doubled row at y = 32, x = {x}");
            }
        },
    );
}

#[test]
fn ac_tok_01_root_chrome_uses_only_neutral_tokens() {
    case(
        "ac_tok_01_root_chrome_uses_only_neutral_tokens",
        Some("AC-TOK-01"),
        "c3-main",
        "scan",
        || {
            let spec = Spec::get();
            let mut neutrals: Vec<_> = spec.raw["colors"]["chrome_neutrals"]
                .as_array()
                .expect("colors.chrome_neutrals")
                .iter()
                .filter_map(|name| name.as_str().map(|name| spec.color(name)))
                .collect();
            // The colour in effect for each visible project and group icon (base-c3: clay, slate, teal).
            let base = std::fs::read_to_string(ui_dir().join("fixtures/base-c3.toml")).expect("base-c3");
            let base: toml::Table = toml::from_str(&base).expect("base-c3 toml");
            let selected = base["app"]["selected_env"].as_str().expect("selected_env");
            let tints = ["project", "group"]
                .iter()
                .flat_map(|kind| base[*kind].as_array().into_iter().flatten())
                .filter(|node| node.get("env").is_none_or(|env| env.as_str() == Some(selected)))
                .filter_map(|node| node.get("color")?.as_str())
                .map(|swatch| Rgb::parse(spec.raw["swatches"][swatch].as_str().expect("swatch")).expect("hex"));
            neutrals.extend(tints);
            // The six status colours (agent glyphs, the rail badge, a collapsed project's count).
            neutrals.extend(spec.status.values().copied());
            // The terminal's grid shows the program's colours; the chrome is everything around it.
            for id in ["c3-main", "c3-collapsed"] {
                Scenario::new(id).render().scan_region(None, &neutrals, &["term"]);
            }
        },
    );
}
