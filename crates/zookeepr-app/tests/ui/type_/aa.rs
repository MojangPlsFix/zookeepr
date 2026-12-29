//! Grayscale anti-aliasing (M5.U1, AC-TYPE-12): light-on-black text draws without subpixel colour fringes.
//!
//! The harness window never draws subpixel text (GPUI's test window does not support it), so its frames cannot show
//! the decision a real window makes. `ac_type_12_app_glyphs_are_grayscale` therefore rasterizes with the platform
//! rasterizer (DirectWrite on Windows) as a window of the app asks for its glyphs; `ac_type_12_neutral_text_has_no_hue`
//! scans the rendered frames.

use gpui::{Font, FontRun, PlatformTextSystem, Point, RenderGlyphParams, TextRenderingMode, px};
use zookeepr_app::ui::{fonts, grid_paint, theme};

use crate::{
    harness::{
        Scenario, Spec, case, fonts as harness_fonts,
        ids::Rect,
        render::{Shot, platform_text_system},
        scan::{DeviceRect, hued},
        spec::Rgb,
        ui_dir,
    },
    stat::glyphs::glyph_ids,
};

/// Stems, bowls and diagonals in both faces.
const SAMPLE: &str = "Update docs/PLAN.md 0123456789 {}[]()<>|\\/~$#@&%* AVWXkxyz";

/// Whether a window of the app draws glyphs subpixel: GPUI's `Window::should_use_subpixel_rendering` for the app's
/// opaque window (`ui::window`) on a platform window that supports subpixel text, as every Windows window does.
fn window_subpixel(mode: TextRenderingMode, recommended: TextRenderingMode) -> bool {
    match mode {
        TextRenderingMode::PlatformDefault => recommended == TextRenderingMode::Subpixel,
        mode => mode == TextRenderingMode::Subpixel,
    }
}

/// The device pixels of [`SAMPLE`]'s glyphs in `font` at `size` × `scale`, each glyph's coverage drawn in `ink` on
/// black: one coverage for every channel (a monochrome sprite), or one per channel (a subpixel sprite).
fn drawn(text: &dyn PlatformTextSystem, font: &Font, size: f32, scale: f32, subpixel: bool, ink: Rgb) -> Vec<Rgb> {
    let font_id = text.font_id(font).unwrap_or_else(|e| panic!("{}: {e}", font.family));
    let layout = text.layout_line(
        SAMPLE,
        px(size),
        &[FontRun {
            len: SAMPLE.len(),
            font_id,
        }],
    );
    let mut pixels = Vec::new();
    for run in &layout.runs {
        for glyph in run.glyphs.iter() {
            let params = RenderGlyphParams {
                font_id: run.font_id,
                glyph_id: glyph.id,
                font_size: px(size),
                subpixel_variant: Point::default(),
                scale_factor: scale,
                is_emoji: glyph.is_emoji,
                subpixel_rendering: subpixel,
                dilation: 0,
            };
            let bounds = text.glyph_raster_bounds(&params).expect("raster bounds");
            if bounds.size.width.0 <= 0 || bounds.size.height.0 <= 0 {
                continue;
            }
            let (size, bytes) = text.rasterize_glyph(&params, bounds).expect("rasterize");
            let channels = bytes.len() / (size.width.0 * size.height.0) as usize;
            pixels.extend(bytes.chunks_exact(channels).map(|c| {
                let coverage = if channels == 1 { [c[0]; 3] } else { [c[0], c[1], c[2]] };
                Rgb(std::array::from_fn(|i| {
                    (u16::from(ink.0[i]) * u16::from(coverage[i]) / 255) as u8
                }))
            }));
        }
    }
    pixels
}

fn fringes(pixels: &[Rgb]) -> usize {
    let chroma = Spec::get().limits.chroma_neutral_max;
    pixels
        .iter()
        .filter(|p| p.0.iter().max().unwrap_or(&0) - p.0.iter().min().unwrap_or(&0) > chroma)
        .count()
}

/// The terminal font and the chrome's Geist weights, at every scale, in the strongest text colour on black.
#[test]
fn ac_type_12_app_glyphs_are_grayscale() {
    case(
        "ac_type_12_app_glyphs_are_grayscale",
        Some("AC-TYPE-12"),
        "type-fonts",
        "probe",
        || {
            let text = platform_text_system();
            text.add_fonts(harness_fonts::embedded())
                .unwrap_or_else(|e| panic!("embedded fonts: {e}"));
            let spec = Spec::get();
            let ink = Rgb(theme::FG_STRONG.rgb());
            let faces = [
                (fonts::mono_font(false), spec.type_.terminal_size),
                (fonts::ui_font(400), 13.0),
                (fonts::ui_font(500), 12.0),
                (fonts::ui_font(600), 13.0),
            ];
            for (font, size) in &faces {
                let id = text.font_id(font).expect("font id");
                let subpixel = window_subpixel(fonts::TEXT_RENDERING, text.recommended_rendering_mode(id, px(*size)));
                for &scale in &spec.a11y.scales {
                    let what = format!("{} {} {size} px @{scale}", font.family, font.weight.0);
                    let app = drawn(text.as_ref(), font, *size, scale, subpixel, ink);
                    assert!(app.iter().any(|p| p.0[1] > 128), "{what}: no ink");
                    assert_eq!(fringes(&app), 0, "{what}: colour fringes");
                    // The check sees fringes: the same glyphs rasterized subpixel (ClearType on Windows).
                    assert!(
                        fringes(&drawn(text.as_ref(), font, *size, scale, true, ink)) > 0,
                        "{what}: subpixel glyphs drew no fringe"
                    );
                }
            }
        },
    );
}

/// The active tab of `base-c3` (`t_update_ui_plan`).
const C3_SCREEN: &str = "c3-claude";

/// Whether a VT line sets a hued colour: an ANSI colour other than black and grey, a 256-colour index or an RGB
/// colour whose channels differ.
fn sets_hue(line: &str) -> bool {
    line.split("\x1b[")
        .skip(1)
        .filter_map(|s| s.split_once('m').map(|(params, _)| params))
        .filter(|params| params.bytes().all(|b| b.is_ascii_digit() || b == b';'))
        .any(|params| {
            let v: Vec<u16> = params.split(';').filter_map(|n| n.parse().ok()).collect();
            let mut i = 0;
            while i < v.len() {
                match (v[i], v.get(i + 1)) {
                    (31..=37 | 41..=47 | 91..=97 | 101..=107, _) | (38 | 48, Some(5)) => return true,
                    (38 | 48, Some(2)) => {
                        if !(v.get(i + 2) == v.get(i + 3) && v.get(i + 3) == v.get(i + 4)) {
                            return true;
                        }
                        i += 4;
                    }
                    _ => {}
                }
                i += 1;
            }
            false
        })
}

/// The device rects of the terminal rows of `screen` that set a hued colour (a row per screen line, from the top
/// of the grid), widened by 2 px for glyphs that overhang their cell.
fn hued_rows(shot: &Shot, screen: &str) -> Vec<DeviceRect> {
    let path = ui_dir().join("fixtures/screens").join(format!("{screen}.vt"));
    let vt = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let term = shot.bounds_of("term");
    let cell = Spec::get().terminal_line_px();
    vt.split('\n')
        .enumerate()
        .filter(|(_, line)| sets_hue(line))
        .map(|(row, _)| {
            shot.device_rect(Rect {
                x: term.x,
                y: term.y + grid_paint::PADDING_Y + row as f32 * cell - 2.0,
                w: term.w,
                h: cell + 4.0,
            })
        })
        .collect()
}

/// The chrome's text and the terminal's neutral rows (c3-main), and the palette (f3-palette).
#[test]
fn ac_type_12_neutral_text_has_no_hue() {
    case(
        "ac_type_12_neutral_text_has_no_hue",
        Some("AC-TYPE-12"),
        "c3-main, f3-palette",
        "scan",
        || {
            for (scenario, regions) in [
                ("c3-main", &["panel", "tabs", "term"][..]),
                ("f3-palette", &["palette"][..]),
            ] {
                let shot = Scenario::new(scenario).render();
                // Hued by design (AC-STAT-03): the status glyphs, swatch-tinted project and group icons (their glyph
                // overhangs the box by a pixel), a collapsed project's blocked count, the changed lines in the strip
                // and git's counters.
                let mut exempt: Vec<_> = glyph_ids(&shot)
                    .iter()
                    .map(|id| shot.device_rect(shot.bounds_of(id)))
                    .collect();
                for prefix in [
                    "panel.tree.row.icon:",
                    "panel.tree.row.count:",
                    "panel.tree.row.git:",
                    "tabs.files",
                ] {
                    exempt.extend(
                        shot.ids_matching(prefix)
                            .iter()
                            .map(|b| shot.device_rect(b.bounds.inset(-2.0))),
                    );
                }
                if regions.contains(&"term") {
                    exempt.extend(hued_rows(&shot, C3_SCREEN));
                }
                let chroma = Spec::get().limits.chroma_neutral_max;
                for region in regions {
                    let hits = hued(shot.pixels(), shot.device_rect(shot.bounds_of(region)), &exempt, chroma);
                    assert!(
                        hits.is_empty(),
                        "{scenario}: {region} has {} hued text pixels: {:?}",
                        hits.len(),
                        &hits[..hits.len().min(20)]
                    );
                }
            }
        },
    );
}
