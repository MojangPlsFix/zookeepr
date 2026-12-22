//! Token contrast computed from the spec (AC-A11Y-01, AC-A11Y-02), and the painted check that no text uses
//! `colors.faint` (AC-A11Y-01, c3-main).

use std::collections::HashMap;

use crate::harness::{Scenario, Spec, case, contrast::contrast_ratio, ids::Rect, render::Shot, spec::Rgb};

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

/// Elements whose bounds hold text and nothing else drawn (no hairline, no icon), by id prefix.
const TEXT_IDS: &[&str] = &[
    "panel.head.name",
    "panel.tree.header.count",
    "panel.tree.row.name:",
    "panel.tree.row.branch:",
    "panel.tree.row.git:",
    "panel.attention.row.time:",
    "panel.agents.row.time:",
    "tabs.tab.title:",
    "rail.usage.value:",
    "rail.env.badge:",
    "palette.group:",
    "palette.row.chord:",
    "palette.row.end:",
    "modal.title",
    "modal.label:",
];

/// The run's background (the most frequent pixel of `region`) and its peak ink (the pixel of highest contrast
/// against it), `None` when nothing but the background is painted there.
fn ink_on_background(shot: &Shot, region: Rect) -> Option<(Rgb, Rgb)> {
    let (x0, y0, x1, y1) = shot.device_rect(region);
    let mut counts: HashMap<Rgb, usize> = HashMap::new();
    for y in y0..y1 {
        for x in x0..x1 {
            *counts.entry(shot.pixel(x, y)).or_default() += 1;
        }
    }
    let bg = *counts.iter().max_by_key(|(_, n)| **n)?.0;
    // The peak over the distinct colours painted: each colour's contrast is computed once.
    let ink = counts
        .into_keys()
        .map(|p| (contrast_ratio(p, bg), p))
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    (ink != bg).then_some((bg, ink))
}

/// AC-A11Y-03: in c3-main, f3-palette and c3-edit-project the peak ink of every painted text element against the
/// background sampled under it reaches `a11y.text_contrast_min`. Content dimmed by the palette's or the modal's
/// scrim is exempt: there only the overlay's own text is measured.
#[test]
fn ac_a11y_03_measured_text_contrast() {
    case(
        "ac_a11y_03_measured_text_contrast",
        Some("AC-A11Y-03"),
        "c3-main, f3-palette, c3-edit-project",
        "a11y",
        || {
            let min = Spec::get().a11y.text_contrast_min;
            for (scenario, overlay) in [
                ("c3-main", None),
                ("f3-palette", Some("palette.")),
                ("c3-edit-project", Some("modal.")),
            ] {
                let shot = Scenario::new(scenario).render();
                if !shot.backend.has_pixels() {
                    return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
                }
                let mut measured = 0;
                let mut bad = Vec::new();
                for b in shot
                    .ids
                    .iter()
                    .filter(|b| b.visible && b.bounds.w >= 1.0 && b.bounds.h >= 1.0)
                {
                    let text = TEXT_IDS.iter().any(|p| b.id.starts_with(p));
                    if !text || overlay.is_some_and(|o| !b.id.starts_with(o)) {
                        continue;
                    }
                    let Some((bg, ink)) = ink_on_background(&shot, b.bounds) else {
                        continue;
                    };
                    measured += 1;
                    let ratio = contrast_ratio(ink, bg);
                    if ratio < min {
                        bad.push(format!("{}: {ink} on {bg} = {ratio:.2}", b.id));
                    }
                }
                assert!(measured >= 3, "{scenario}: measured only {measured} text elements");
                assert!(bad.is_empty(), "{scenario}: text below {min}:1: {bad:#?}");
            }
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
