//! Token contrast computed from the spec (AC-A11Y-01, AC-A11Y-02), and the painted check that no text uses
//! `colors.faint` (AC-A11Y-01, c3-main).

use crate::harness::{Scenario, Spec, case, contrast::contrast_ratio, spec::Rgb};

fn names(key: &str) -> Vec<String> {
    Spec::get().raw["colors"][key]
        .as_array()
        .unwrap_or_else(|| panic!("colors.{key}"))
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// A colour name: `colors.<name>`, else `status.<name>.color`.
fn token(name: &str) -> Rgb {
    let spec = Spec::get();
    spec.colors
        .get(name)
        .or_else(|| spec.status.get(name))
        .copied()
        .unwrap_or_else(|| panic!("no colour {name}"))
}

#[test]
fn ac_a11y_01_text_tokens_reach_text_contrast_and_no_text_is_faint() {
    case(
        "ac_a11y_01_text_tokens_reach_text_contrast_and_no_text_is_faint",
        Some("AC-A11Y-01"),
        "c3-main",
        "a11y",
        || {
            let spec = Spec::get();
            let min = spec.a11y.text_contrast_min;
            let backgrounds: Vec<String> = spec.raw["a11y"]["text_backgrounds"]
                .as_array()
                .expect("a11y.text_backgrounds")
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let mut tokens = names("text_tokens");
            tokens.extend(names("text_tokens_state"));
            tokens.extend(spec.status.keys().cloned());
            let mut bad = Vec::new();
            for fg in &tokens {
                for bg in &backgrounds {
                    let ratio = contrast_ratio(token(fg), token(bg));
                    if ratio < min {
                        bad.push(format!("{fg} on {bg}: {ratio:.2} < {min}"));
                    }
                }
            }
            assert!(bad.is_empty(), "text contrast: {bad:#?}");
            // No text of c3-main is painted in `faint`: the token is for icons only (c3-main's one faint icon, the
            // stopped WSL · Arch on the rail, is an SVG asset, AC-RAIL-04), so no text glyph has it.
            let faint = spec.color("faint");
            let shot = Scenario::new("c3-main").render();
            let colours = &shot.text().glyph_colors;
            assert!(!colours.is_empty(), "no painted glyphs recorded");
            let faint_glyphs = colours.iter().filter(|c| **c == faint).count();
            assert_eq!(faint_glyphs, 0, "text glyphs painted in colors.faint");
        },
    );
}

#[test]
fn ac_a11y_02_status_glyphs_and_non_text_reach_their_minimums() {
    case(
        "ac_a11y_02_status_glyphs_and_non_text_reach_their_minimums",
        Some("AC-A11Y-02"),
        "c3-main",
        "a11y",
        || {
            let spec = Spec::get();
            let status_min = spec.raw["a11y"]["status_contrast_min"]
                .as_float()
                .expect("status_contrast_min");
            let non_text = spec.a11y.non_text_contrast_min;
            let bg = token("bg");
            let mut bad = Vec::new();
            for (name, color) in &spec.status {
                let ratio = contrast_ratio(*color, bg);
                if ratio < status_min {
                    bad.push(format!("status {name} on bg: {ratio:.2} < {status_min}"));
                }
            }
            // Faint icons on every text background; the focus outline (`muted`) and the focused input hairline
            // (`fg`) on the surfaces they sit on; swatches on `bg` and on a selected row.
            let surfaces = ["bg", "fill_hover", "fill_selected"];
            let mut pairs: Vec<(String, Rgb, &str)> = Vec::new();
            for name in ["faint", "muted", "fg"] {
                pairs.extend(surfaces.iter().map(|s| (name.to_owned(), token(name), *s)));
            }
            let swatches = spec.raw["swatches"].as_table().expect("[swatches]");
            for (name, hex) in swatches {
                let Some(color) = hex.as_str().and_then(Rgb::parse) else {
                    continue;
                };
                pairs.extend(
                    ["bg", "fill_selected"]
                        .iter()
                        .map(|s| (format!("swatch {name}"), color, *s)),
                );
            }
            assert!(pairs.len() > 9, "no swatches in the spec");
            for (name, color, surface) in pairs {
                let ratio = contrast_ratio(color, token(surface));
                if ratio < non_text {
                    bad.push(format!("{name} on {surface}: {ratio:.2} < {non_text}"));
                }
            }
            assert!(bad.is_empty(), "non-text contrast: {bad:#?}");
        },
    );
}
