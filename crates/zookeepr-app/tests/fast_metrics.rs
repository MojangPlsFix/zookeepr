//! `vm/metrics.rs` (M1.U8): cell metrics from the bundled JetBrains Mono tables at 100/125/150/200 %, device-pixel
//! rounding, zoom steps, clamping, reset and the wheel accumulator. AC-TYPE-10, AC-TERM-07, AC-A11Y-09.

use zookeepr_app::font_files::{FontFile, Metrics};
use zookeepr_app::vm::metrics::{
    CellMetrics, LINE_HEIGHT_DEFAULT, LINE_HEIGHT_MAX, LINE_HEIGHT_MIN, LineMetrics, TERMINAL_FONT_PX, TerminalFont,
    WheelZoom, ZoomAction, ZoomPick, ZoomState, ZoomStep, ZoomTarget, clamp_line_height, device_px, hairline,
    hairline_px, line_metrics, snap,
};

fn spec() -> toml::Table {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml")
}

fn scales() -> Vec<f32> {
    spec()["a11y"]["scales"]
        .as_array()
        .expect("a11y.scales")
        .iter()
        .map(|v| v.as_float().expect("scale") as f32)
        .collect()
}

fn terminal(scale: f32) -> CellMetrics {
    CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, scale).expect("metrics")
}

fn font(size_px: f32, line_height: f32) -> TerminalFont {
    TerminalFont { size_px, line_height }
}

/// The font tables the expectations are computed from: (upem, ascender, descender, advance of M, underline
/// position, underline thickness).
fn tables() -> (f64, f64, f64, f64, f64, f64) {
    let m = FontFile::MonoRegular.metrics().expect("hhea");
    let ul = FontFile::MonoRegular.underline().expect("post");
    let advance = FontFile::MonoRegular.advance('M').expect("advance");
    (
        f64::from(m.units_per_em),
        f64::from(m.ascender),
        f64::from(m.descender),
        f64::from(advance),
        f64::from(ul.position),
        f64::from(ul.thickness),
    )
}

// ---- constants vs ui-spec ------------------------------------------------------------------------------------

#[test]
fn constants_match_the_spec() {
    let spec = spec();
    let ty = &spec["type"];
    assert_eq!(
        TERMINAL_FONT_PX,
        ty["terminal_size"].as_integer().expect("terminal_size") as f32
    );
    // `metrics.terminal`: the line-height range and the default cell the app computes (AC-TYPE-10).
    let term = &spec["metrics"]["terminal"];
    let float = |key: &str| term[key].as_float().unwrap_or_else(|| panic!("metrics.terminal.{key}")) as f32;
    let int = |key: &str| {
        term[key]
            .as_integer()
            .unwrap_or_else(|| panic!("metrics.terminal.{key}")) as u32
    };
    assert_eq!(
        (LINE_HEIGHT_DEFAULT, LINE_HEIGHT_MIN, LINE_HEIGHT_MAX),
        (float("line_height"), float("line_height_min"), float("line_height_max"))
    );
    assert_eq!(TerminalFont::DEFAULT, font(TERMINAL_FONT_PX, LINE_HEIGHT_DEFAULT));
    let m = terminal(1.0);
    assert_eq!(
        (m.advance, m.height, m.baseline),
        (int("cell_width"), int("cell_height"), int("baseline"))
    );
    let fixture = CellMetrics::terminal(
        font(TERMINAL_FONT_PX, float("cell_height_fixture_line_height")),
        ZoomStep::DEFAULT,
        1.0,
    )
    .expect("metrics");
    assert_eq!(fixture.height, int("cell_height_fixture"));
    let (upem, ascender, descender, advance, _, _) = tables();
    assert_eq!(
        (upem, ascender, descender, advance),
        (
            f64::from(int("font_units_per_em")),
            f64::from(term["font_ascender"].as_integer().expect("ascender") as i32),
            f64::from(term["font_descender"].as_integer().expect("descender") as i32),
            f64::from(int("font_advance")),
        )
    );
    assert_eq!(
        FontFile::MonoRegular.metrics().expect("hhea").line_gap,
        int("font_line_gap") as i16
    );
    // The zoom actions are the keymap's `zoom.*` entries (their chords: fast_keymap).
    let keys = spec["keys"].as_table().expect("[keys]");
    for action in ZoomAction::ALL {
        assert!(keys.contains_key(action.id()), "{}", action.id());
    }
    assert_eq!(
        keys.keys().filter(|k| k.starts_with("zoom.")).count(),
        ZoomAction::ALL.len()
    );
    // The step table is `type.zoom.steps`, 100 % the default.
    let steps: Vec<u16> = ty["zoom"]["steps"]
        .as_array()
        .expect("type.zoom.steps")
        .iter()
        .map(|v| v.as_integer().expect("step") as u16)
        .collect();
    assert_eq!(ZoomStep::all().map(ZoomStep::percent).collect::<Vec<_>>(), steps);
    assert_eq!(
        ty["zoom"]["default"].as_integer(),
        Some(i64::from(ZoomStep::DEFAULT.percent()))
    );
    // The palette rows' titles are `copy.palette_zoom_row` and `copy.palette_ui_zoom_row`.
    let copy = &spec["copy"];
    for (target, key) in [
        (ZoomTarget::Terminal, "palette_zoom_row"),
        (ZoomTarget::Ui, "palette_ui_zoom_row"),
    ] {
        let template = copy[key].as_str().expect(key);
        for step in ZoomStep::all() {
            let pick = ZoomPick { target, step };
            assert_eq!(pick.title(), template.replace("{percent}", &step.percent().to_string()));
        }
    }
}

// ---- cell metrics at 100/125/150/200 % -----------------------------------------------------------------------

/// JetBrains Mono (1000 upm: advance 600, ascender 1020, descender −300, underline −155 / 50) at 13 px.
#[test]
fn metrics_at_every_scale_are_pinned() {
    // (scale, advance, height, ascent, descent, baseline, underline top, underline thickness), device px.
    let want = [
        (1.0, 8, 17, 13, 4, 13, 15, 1),
        (1.25, 10, 21, 17, 5, 16, 19, 1),
        (1.5, 12, 26, 20, 6, 20, 23, 1),
        (2.0, 16, 34, 27, 8, 26, 30, 2),
    ];
    assert_eq!(scales(), want.map(|w| w.0));
    for (scale, advance, height, ascent, descent, baseline, top, thickness) in want {
        let m = terminal(scale);
        assert_eq!(
            (
                m.advance,
                m.height,
                m.ascent,
                m.descent,
                m.baseline,
                m.underline_top,
                m.underline_thickness
            ),
            (advance, height, ascent, descent, baseline, top, thickness),
            "scale {scale}"
        );
        assert_eq!((m.scale, m.size_px), (scale, 13.0));
    }
}

/// The same numbers recomputed from the raw tables with Ghostty's rule (`Metrics.zig`: cell height
/// round(ascent − descent + line gap), baseline shifted by half the rounding, the multiplier's extra pixels split
/// around the face), over sizes, scales and line heights, so a rule change shows up as a difference rather than as
/// a stale constant.
#[test]
fn metrics_follow_the_font_tables() {
    let (upem, ascender, descender, advance, ul_pos, ul_thick) = tables();
    assert_eq!((upem, advance, ascender, descender), (1000.0, 600.0, 1020.0, -300.0));
    assert_eq!(FontFile::MonoRegular.metrics().expect("hhea").line_gap, 0);
    for size in [8.0f32, 9.5, 11.0, 12.0, 13.0, 14.3, 16.0, 20.0, 24.0, 32.0] {
        for scale in scales() {
            for line_height in [0.8f32, 1.0, 1.15, 1.2, 1.5, 2.0] {
                let m =
                    CellMetrics::with_line_height(FontFile::MonoRegular, size, line_height, scale).expect("metrics");
                let at = format!("{size}@{scale}×{line_height}");
                let em = f64::from(size) * f64::from(scale);
                let units = |u: f64| u * em / upem;
                assert_eq!(m.advance, units(advance).round() as u32, "advance {at}");
                assert_eq!(m.ascent, units(ascender).round() as u32, "ascent {at}");
                assert_eq!(m.descent, units(-descender).round() as u32, "descent {at}");
                let face = units(ascender - descender);
                let natural = face.round();
                let bottom = (units(-descender) - (natural - face) / 2.0).round();
                let height = (natural * f64::from(line_height)).round();
                assert_eq!(f64::from(m.height), height, "height {at}");
                let half = (height - natural) / 2.0;
                let above = if bottom - units(-descender) - (natural - face) / 2.0 > 0.0 {
                    half.ceil()
                } else {
                    half.floor()
                };
                assert_eq!(f64::from(m.baseline), natural - bottom + above, "baseline {at}");
                assert_eq!(
                    m.underline_thickness,
                    units(ul_thick).ceil().max(1.0) as u32,
                    "thickness {at}"
                );
                let top = f64::from(m.baseline) + units(-ul_pos).round();
                let top = top.min(f64::from(m.height - m.underline_thickness));
                assert_eq!(f64::from(m.underline_top), top, "underline {at}");
            }
        }
    }
}

/// AC-TYPE-10: at 100 % the cell height is the font's natural line height, round(size × (1020 + 300) / 1000), and
/// the width the 0.6 em advance of JetBrains Mono rounded; the italic face has the same cell.
#[test]
fn ac_type_10_cell_height_is_the_natural_line_height() {
    for size in 6..=48u32 {
        let m = CellMetrics::new(FontFile::MonoRegular, size as f32, 1.0).expect("metrics");
        assert_eq!(m.height, (size * 132 + 50) / 100, "{size} px");
        assert_eq!(m.advance, (size * 6 + 5) / 10, "{size} px");
        let italic = CellMetrics::new(FontFile::MonoItalic, size as f32, 1.0).expect("italic");
        assert_eq!(
            (italic.advance, italic.height, italic.baseline),
            (m.advance, m.height, m.baseline),
            "{size} px"
        );
    }
    // The 13 px terminal is the 8 × 17 cell of `metrics.terminal`, its baseline 13 px down.
    let m = terminal(1.0);
    assert_eq!((m.advance, m.height, m.baseline), (8, 17, 13));
}

/// AC-TYPE-10 with `[terminal] line_height`: the natural 17 px times the multiplier, rounded; the extra pixels go
/// above and below the face (the odd one above for JetBrains Mono at 13 px), the width never changes, and the
/// multiplier is clamped to 0.8–2.0.
#[test]
fn ac_type_10_line_height_multiplies_the_natural_height() {
    let at = |line_height: f32| {
        let m = CellMetrics::terminal(font(13.0, line_height), ZoomStep::DEFAULT, 1.0).expect("metrics");
        (m.advance, m.height, m.baseline)
    };
    assert_eq!(at(1.0), (8, 17, 13));
    // 17 × 1.2 = 20.4: 3 extra px, 2 above the face and 1 below.
    assert_eq!(at(1.2), (8, 20, 15));
    // 17 × 1.15 = 19.55: 3 extra px as well.
    assert_eq!(at(1.15), (8, 20, 15));
    // 17 × 1.5 = 25.5: half rounds up to 26, 9 extra px, 5 above.
    assert_eq!(at(1.5), (8, 26, 18));
    // 17 × 2 = 34: 17 extra px, 9 above.
    assert_eq!(at(2.0), (8, 34, 22));
    // 17 × 0.8 = 13.6: 3 px fewer, 1 taken above and 2 below.
    assert_eq!(at(0.8), (8, 14, 12));
    // Clamped at both ends; a non-finite value is the default.
    assert_eq!(at(0.5), at(LINE_HEIGHT_MIN));
    assert_eq!(at(3.0), at(LINE_HEIGHT_MAX));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(at(bad), at(LINE_HEIGHT_DEFAULT), "{bad}");
    }
    assert_eq!(clamp_line_height(0.79), 0.8);
    assert_eq!(clamp_line_height(0.8), 0.8);
    assert_eq!(clamp_line_height(1.3), 1.3);
    assert_eq!(clamp_line_height(2.0), 2.0);
    assert_eq!(clamp_line_height(2.01), 2.0);
    assert_eq!(clamp_line_height(f32::NAN), 1.0);
    // The font size scales the natural height: 16 px is 21.12 → 21 px.
    let m = CellMetrics::terminal(font(16.0, 1.0), ZoomStep::DEFAULT, 1.0).expect("metrics");
    assert_eq!((m.advance, m.height), (10, 21));
    assert_eq!(TerminalFont::default(), TerminalFont::DEFAULT);
}

/// Ghostty's rule on faces the embedded fonts don't cover: a line gap (all four embedded files have none) adds to the
/// height and puts half of itself under the descent; a face whose baseline lands exactly on a pixel gives the odd
/// extra pixel to the bottom (`face_offset > 0` is false).
#[test]
fn line_metrics_with_a_line_gap_and_an_exact_baseline() {
    let face = |ascender, descender, line_gap| Metrics {
        units_per_em: 1000,
        ascender,
        descender,
        line_gap,
        cap_height: None,
        x_height: None,
    };
    // 800/−200/100 at 20 px: 16 + 4 + 2 = 22 px; the baseline 4 + 1 px up from the bottom, so 17 down.
    let gapped = face(800, -200, 100);
    assert_eq!(
        line_metrics(&gapped, 20.0, 1.0),
        LineMetrics {
            height: 22,
            baseline: 17
        }
    );
    // × 1.2: 26 px, 2 px above and 2 below.
    assert_eq!(
        line_metrics(&gapped, 20.0, 1.2),
        LineMetrics {
            height: 26,
            baseline: 19
        }
    );
    // JetBrains Mono at 50 px: 66 px exactly, baseline 15 px up, no rounding offset; × 1.5 adds 33 px, 16 above.
    let mono = face(1020, -300, 0);
    assert_eq!(
        line_metrics(&mono, 50.0, 1.0),
        LineMetrics {
            height: 66,
            baseline: 51
        }
    );
    assert_eq!(
        line_metrics(&mono, 50.0, 1.5),
        LineMetrics {
            height: 99,
            baseline: 67
        }
    );
    // At 13 px the face sits 0.18 px high after rounding, so the odd pixel goes above.
    assert_eq!(
        line_metrics(&mono, 13.0, 1.2),
        LineMetrics {
            height: 20,
            baseline: 15
        }
    );
}

#[test]
fn the_file_decides_the_advance() {
    let mono = CellMetrics::new(FontFile::MonoRegular, 13.0, 1.0).expect("mono");
    let geist = CellMetrics::new(FontFile::GeistRegular, 13.0, 1.0).expect("geist");
    // Geist's M is wider than 0.6 em; each file's height is its own natural line height.
    assert!(geist.advance > mono.advance, "{geist:?} {mono:?}");
    let g = FontFile::GeistRegular.metrics().expect("hhea");
    let face = f64::from(i32::from(g.ascender) - i32::from(g.descender) + i32::from(g.line_gap)) * 13.0
        / f64::from(g.units_per_em);
    assert_eq!(f64::from(geist.height), face.round());
}

/// AC-TERM-07: cell edges land on device pixels at every scale, so a full-screen block fill has no seams: the
/// logical edge of column n snaps to exactly n × advance device px, and cells tile with no gap or overlap.
#[test]
fn ac_term_07_cell_edges_land_on_device_pixels() {
    for scale in scales() {
        let m = terminal(scale);
        assert!((m.cell_width() * scale - m.advance as f32).abs() < 1e-3, "{scale}");
        assert!((m.cell_height() * scale - m.height as f32).abs() < 1e-3, "{scale}");
        for col in 0..=240u32 {
            let edge = device_px(col as f32 * m.cell_width(), scale);
            assert_eq!(edge as u32, col * m.advance, "col {col} at {scale}");
        }
        for row in 0..=100u32 {
            assert_eq!(
                device_px(row as f32 * m.cell_height(), scale) as u32,
                row * m.height,
                "row {row} at {scale}"
            );
        }
    }
}

/// Every vertical position stays inside the cell at every size, including sizes where the underline would fall
/// below the line.
#[test]
fn metrics_stay_inside_the_cell() {
    for half in 8..=200u32 {
        let size = half as f32 / 2.0;
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            for line_height in [LINE_HEIGHT_MIN, 1.0, 1.3, LINE_HEIGHT_MAX] {
                let m =
                    CellMetrics::with_line_height(FontFile::MonoRegular, size, line_height, scale).expect("metrics");
                let at = format!("{size}@{scale}×{line_height}: {m:?}");
                assert!(m.advance >= 1 && m.height >= 1, "{at}");
                assert!(m.baseline <= m.height, "{at}");
                assert!(m.underline_thickness >= 1, "{at}");
                assert!(m.underline_top + m.underline_thickness <= m.height, "{at}");
                assert!(
                    m.underline_top >= m.baseline.min(m.height - m.underline_thickness),
                    "{at}"
                );
            }
        }
    }
}

/// At line height 0.8 the 13 px cell is 14 px with the baseline at 12, and the table's underline (2 px below the
/// baseline) would end at 15: it is pulled back to the last row of the cell.
#[test]
fn the_underline_is_pulled_back_into_a_short_cell() {
    let m = CellMetrics::terminal(font(TERMINAL_FONT_PX, LINE_HEIGHT_MIN), ZoomStep::DEFAULT, 1.0).expect("metrics");
    assert_eq!((m.advance, m.height, m.baseline), (8, 14, 12));
    assert_eq!((m.underline_top, m.underline_thickness), (13, 1));
    // At 50 % the natural cell still holds the underline: 9 px, baseline 7, underline at 8.
    let m = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::MIN, 1.0).expect("metrics");
    assert_eq!((m.advance, m.height, m.baseline, m.underline_top), (4, 9, 7, 8));
}

/// A line of one pixel keeps a pixel-high underline inside it (thickness never exceeds the cell).
#[test]
fn a_tiny_font_still_gets_a_one_pixel_cell() {
    let m = CellMetrics::new(FontFile::MonoRegular, 0.4, 1.0).expect("metrics");
    assert_eq!(
        (m.advance, m.height, m.underline_top, m.underline_thickness),
        (1, 1, 0, 1)
    );
}

#[test]
fn zoom_scales_the_terminal_cell() {
    // 110 % of 13 px = 14.3 px.
    let m = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::new(1), 1.0).expect("metrics");
    assert_eq!(m.size_px, 14.3);
    assert_eq!((m.advance, m.height), (9, 19));
    // 200 % at 125 %: 26 × 1.25 = 32.5 device px.
    let m = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::new(5), 1.25).expect("metrics");
    assert_eq!((m.size_px, m.advance, m.height), (26.0, 20, 43));
    // Zoom never touches the scale it is measured at.
    assert_eq!(m.scale, 1.25);
    // Default zoom is the unzoomed grid.
    assert_eq!(
        CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, 1.5),
        CellMetrics::new(FontFile::MonoRegular, 13.0, 1.5)
    );
}

#[test]
fn bad_sizes_and_scales_give_no_metrics() {
    let bad = [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    for b in bad {
        assert_eq!(CellMetrics::new(FontFile::MonoRegular, b, 1.0), None, "size {b}");
        assert_eq!(CellMetrics::new(FontFile::MonoRegular, 13.0, b), None, "scale {b}");
        assert_eq!(
            CellMetrics::terminal(font(b, 1.0), ZoomStep::DEFAULT, 1.0),
            None,
            "base {b}"
        );
        assert_eq!(
            CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, b),
            None,
            "scale {b}"
        );
    }
}

// ---- device-pixel rounding -----------------------------------------------------------------------------------

#[test]
fn device_px_rounds_half_away_and_snap_returns_logical_px() {
    assert_eq!(device_px(7.8, 1.0), 8);
    assert_eq!(device_px(7.4, 1.0), 7);
    assert_eq!(device_px(0.5, 1.0), 1);
    assert_eq!(device_px(7.8, 1.25), 10); // 9.75
    assert_eq!(device_px(3.0, 1.5), 5); // 4.5
    assert_eq!(device_px(-0.5, 1.0), -1);
    assert_eq!(snap(7.8, 1.25), 8.0);
    assert_eq!(snap(3.0, 1.5), 5.0 / 1.5);
    assert_eq!(snap(10.0, 2.0), 10.0);
}

/// AC-TOK-07's rule shared with `metrics.hairline_snap = "round"`: round(scale) device px, at least one.
#[test]
fn hairlines_are_round_scale_device_pixels() {
    let spec = spec();
    assert_eq!(spec["metrics"]["hairline_snap"].as_str(), Some("round"));
    let got: Vec<u32> = scales().into_iter().map(hairline_px).collect();
    assert_eq!(got, [1, 1, 2, 2]);
    assert_eq!(hairline_px(0.4), 1);
    assert_eq!(hairline_px(0.0), 1);
    assert_eq!(hairline_px(2.5), 3);
}

/// The logical width the chrome draws a stroke at: exactly [`hairline_px`] device px once scaled, so GPUI's stroke
/// snapping (half toward zero) keeps it whole: 2 px at 150 %, not 1.
#[test]
fn a_stroke_scales_to_whole_hairline_pixels() {
    for scale in scales().into_iter().chain([1.75, 2.5, 3.0]) {
        let device = hairline(scale) * scale;
        assert!(
            (device - hairline_px(scale) as f32).abs() < 1e-4,
            "{scale}: {device} device px"
        );
    }
    assert_eq!(hairline(1.0), 1.0);
    assert_eq!(hairline(1.25), 0.8);
    assert_eq!(hairline(2.0), 1.0);
    assert!((hairline(1.5) - 4.0 / 3.0).abs() < 1e-6);
}

// ---- zoom ----------------------------------------------------------------------------------------------------

#[test]
fn zoom_steps_walk_the_table_and_clamp() {
    let percents: Vec<u16> = (ZoomStep::MIN.step()..=ZoomStep::MAX.step())
        .map(|s| ZoomStep::new(s).percent())
        .collect();
    assert_eq!(percents, [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300]);
    let all: Vec<ZoomStep> = ZoomStep::all().collect();
    assert_eq!(all.len(), 13);
    assert_eq!(
        (all[0], all[5], all[12]),
        (ZoomStep::MIN, ZoomStep::DEFAULT, ZoomStep::MAX)
    );
    assert!(all.windows(2).all(|w| w[1].step() == w[0].step() + 1));
    assert_eq!(
        (ZoomStep::MIN.step(), ZoomStep::DEFAULT.step(), ZoomStep::MAX.step()),
        (-5, 0, 7)
    );
    assert_eq!(ZoomStep::default(), ZoomStep::DEFAULT);
    assert_eq!(ZoomStep::DEFAULT.percent(), 100);
    assert_eq!(ZoomStep::MIN.percent(), 50);
    assert_eq!(ZoomStep::MAX.percent(), 300);

    // Clamped at both ends, whatever the input.
    assert_eq!(ZoomStep::new(8), ZoomStep::MAX);
    assert_eq!(ZoomStep::new(-6), ZoomStep::MIN);
    assert_eq!(ZoomStep::new(i32::MAX), ZoomStep::MAX);
    assert_eq!(ZoomStep::new(i32::MIN), ZoomStep::MIN);
    assert_eq!(ZoomStep::MAX.zoom_in(), ZoomStep::MAX);
    assert_eq!(ZoomStep::MIN.zoom_out(), ZoomStep::MIN);
    assert_eq!(ZoomStep::new(7).zoom_out().step(), 6);
    assert_eq!(ZoomStep::new(-5).zoom_in().step(), -4);
    assert_eq!(ZoomStep::DEFAULT.zoom_in().step(), 1);
    assert_eq!(ZoomStep::DEFAULT.zoom_out().step(), -1);
    assert_eq!(ZoomStep::DEFAULT.offset(3).step(), 3);
    assert_eq!(ZoomStep::DEFAULT.offset(-2).step(), -2);
    assert_eq!(ZoomStep::MAX.offset(i32::MAX), ZoomStep::MAX);
    assert_eq!(ZoomStep::MIN.offset(i32::MIN), ZoomStep::MIN);

    assert!(ZoomStep::DEFAULT.can_zoom_in() && ZoomStep::DEFAULT.can_zoom_out());
    assert!(!ZoomStep::MAX.can_zoom_in() && ZoomStep::MAX.can_zoom_out());
    assert!(ZoomStep::MIN.can_zoom_in() && !ZoomStep::MIN.can_zoom_out());
    assert!(ZoomStep::new(6).can_zoom_in() && ZoomStep::new(-4).can_zoom_out());
}

#[test]
fn zoom_factor_and_scaling() {
    assert_eq!(ZoomStep::DEFAULT.factor(), 1.0);
    assert_eq!(ZoomStep::new(5).factor(), 2.0);
    assert_eq!(ZoomStep::MIN.factor(), 0.5);
    assert_eq!(ZoomStep::new(1).scaled(13.0), 14.3);
    assert_eq!(ZoomStep::new(2).scaled(12.0), 15.0);
    assert_eq!(ZoomStep::DEFAULT.scaled(13.0), 13.0);
    // 100 % leaves every chrome length bit-for-bit as it was (UI zoom at its default changes no pixel).
    for v in [
        0.5,
        1.0,
        11.0,
        12.0,
        13.0,
        15.0,
        24.0,
        28.0,
        32.0,
        44.0,
        0.1,
        1.0 / 3.0,
        17.3,
    ] {
        assert_eq!(ZoomStep::DEFAULT.scaled(v).to_bits(), v.to_bits(), "{v}");
    }
    assert_eq!(ZoomStep::new(3).scaled(24.0), 36.0);
}

/// The fixture's `ui_zoom = 2.0` (s-ui-zoom) is the +5 step; other factors land on the nearest step.
#[test]
fn from_factor_picks_the_nearest_step() {
    assert_eq!(ZoomStep::from_factor(2.0).step(), 5);
    assert_eq!(ZoomStep::from_factor(1.0), ZoomStep::DEFAULT);
    assert_eq!(ZoomStep::from_factor(0.5), ZoomStep::MIN);
    assert_eq!(ZoomStep::from_factor(1.3).percent(), 125);
    assert_eq!(ZoomStep::from_factor(1.4).percent(), 150);
    assert_eq!(ZoomStep::from_factor(0.0), ZoomStep::MIN);
    assert_eq!(ZoomStep::from_factor(-3.0), ZoomStep::MIN);
    assert_eq!(ZoomStep::from_factor(9.0), ZoomStep::MAX);
    assert_eq!(ZoomStep::from_factor(f32::NAN), ZoomStep::DEFAULT);
    assert_eq!(ZoomStep::from_factor(f32::INFINITY), ZoomStep::DEFAULT);
    for step in ZoomStep::MIN.step()..=ZoomStep::MAX.step() {
        let step = ZoomStep::new(step);
        assert_eq!(ZoomStep::from_factor(step.factor()), step);
    }
}

#[test]
fn zoom_actions_apply_in_out_and_reset() {
    let z = ZoomStep::new(3);
    assert_eq!(ZoomAction::In.apply(z).step(), 4);
    assert_eq!(ZoomAction::Out.apply(z).step(), 2);
    assert_eq!(ZoomAction::Reset.apply(z), ZoomStep::DEFAULT);
    assert_eq!(ZoomAction::Reset.apply(ZoomStep::MIN), ZoomStep::DEFAULT);
    assert_eq!(ZoomAction::In.apply(ZoomStep::MAX), ZoomStep::MAX);
    assert_eq!(ZoomAction::Out.apply(ZoomStep::MIN), ZoomStep::MIN);
    let ids: Vec<&str> = ZoomAction::ALL.iter().map(|a| a.id()).collect();
    assert_eq!(ids, ["zoom.in", "zoom.out", "zoom.reset"]);
    for action in ZoomAction::ALL {
        assert_eq!(ZoomAction::from_id(action.id()), Some(action));
    }
    assert_eq!(ZoomAction::from_id("zoom.sideways"), None);
    assert_eq!(ZoomAction::from_id(""), None);
}

/// AC-A11Y-09: palette Zoom in and Ctrl+wheel each raise the factor; the terminal's zoom changes the cell size
/// without touching the UI factor, and the UI factor leaves the cell alone.
#[test]
fn ac_a11y_09_ui_and_terminal_zoom_are_independent() {
    let mut zoom = ZoomState::default();
    assert_eq!(
        (zoom.get(ZoomTarget::Ui), zoom.get(ZoomTarget::Terminal)),
        (ZoomStep::DEFAULT, ZoomStep::DEFAULT)
    );
    let before = zoom.get(ZoomTarget::Ui).factor();

    // Palette "Zoom in" on the chrome.
    assert!(zoom.apply(ZoomTarget::Ui, ZoomAction::from_id("zoom.in").expect("zoom.in")));
    let after_palette = zoom.ui.factor();
    assert!(after_palette > before);
    // Ctrl+wheel up on the chrome.
    let mut wheel = WheelZoom::default();
    assert!(zoom.step(ZoomTarget::Ui, wheel.push(1.0)));
    assert!(zoom.ui.factor() > after_palette);
    assert_eq!(zoom.terminal, ZoomStep::DEFAULT);

    let cell_before = CellMetrics::terminal(TerminalFont::DEFAULT, zoom.terminal, 1.0).expect("metrics");
    assert_eq!(
        CellMetrics::terminal(TerminalFont::DEFAULT, zoom.get(ZoomTarget::Terminal), 1.0),
        Some(cell_before)
    );
    assert!(zoom.apply(ZoomTarget::Terminal, ZoomAction::In));
    assert!(zoom.apply(ZoomTarget::Terminal, ZoomAction::In));
    let cell_after = CellMetrics::terminal(TerminalFont::DEFAULT, zoom.terminal, 1.0).expect("metrics");
    assert!(cell_after.advance > cell_before.advance && cell_after.height > cell_before.height);
    assert_eq!(zoom.ui.step(), 2);
    assert_eq!(zoom.terminal.step(), 2);

    // Reset touches only its target.
    assert!(zoom.apply(ZoomTarget::Ui, ZoomAction::Reset));
    assert_eq!((zoom.ui.step(), zoom.terminal.step()), (0, 2));
    assert!(!zoom.apply(ZoomTarget::Ui, ZoomAction::Reset));
}

#[test]
fn zoom_state_reports_whether_the_level_changed() {
    for target in [ZoomTarget::Ui, ZoomTarget::Terminal] {
        let mut zoom = ZoomState::default();
        assert!(!zoom.apply(target, ZoomAction::Reset));
        assert!(!zoom.step(target, 0));
        assert!(zoom.step(target, 100));
        assert_eq!(zoom.get(target), ZoomStep::MAX);
        assert!(!zoom.apply(target, ZoomAction::In), "already at the maximum");
        assert!(!zoom.step(target, 3));
        assert!(zoom.apply(target, ZoomAction::Out));
        assert_eq!(zoom.get(target).step(), 6);
        assert!(zoom.step(target, -100));
        assert_eq!(zoom.get(target), ZoomStep::MIN);
        assert!(!zoom.apply(target, ZoomAction::Out), "already at the minimum");
        assert!(!zoom.step(target, -1));
        assert!(zoom.apply(target, ZoomAction::Reset));
        assert_eq!(zoom.get(target), ZoomStep::DEFAULT);
        // The other target never moved.
        let other = if target == ZoomTarget::Ui {
            ZoomTarget::Terminal
        } else {
            ZoomTarget::Ui
        };
        assert_eq!(zoom.get(other), ZoomStep::DEFAULT);
    }
}

/// The chords' clamping at both ends and their reset, on the terminal level only (`Ctrl+=` at 300 %, `Ctrl+-` at
/// 50 %, `Ctrl+0`).
#[test]
fn chords_clamp_at_50_and_300_and_reset() {
    let mut zoom = ZoomState::default();
    let ins = (0..20)
        .filter(|_| zoom.apply(ZoomTarget::Terminal, ZoomAction::In))
        .count();
    assert_eq!((ins, zoom.terminal.percent()), (7, 300));
    assert!(!zoom.apply(ZoomTarget::Terminal, ZoomAction::In));
    assert_eq!(zoom.terminal.percent(), 300);
    assert!(zoom.apply(ZoomTarget::Terminal, ZoomAction::Reset));
    assert_eq!(zoom.terminal.percent(), 100);
    let outs = (0..20)
        .filter(|_| zoom.apply(ZoomTarget::Terminal, ZoomAction::Out))
        .count();
    assert_eq!((outs, zoom.terminal.percent()), (5, 50));
    assert!(!zoom.apply(ZoomTarget::Terminal, ZoomAction::Out));
    assert!(zoom.apply(ZoomTarget::Terminal, ZoomAction::Reset));
    assert_eq!(zoom, ZoomState::default());
}

/// The palette's zoom lists: `Zoom: N %` sets the terminal, `UI zoom: N %` the chrome, one row per step.
#[test]
fn palette_picks_set_one_target() {
    let picks: Vec<ZoomPick> = ZoomPick::all().collect();
    assert_eq!(picks.len(), 26);
    let titles: Vec<String> = picks.iter().map(|p| p.title()).collect();
    assert_eq!(titles[0], "Zoom: 50 %");
    assert_eq!(titles[4], "Zoom: 90 %");
    assert_eq!(titles[12], "Zoom: 300 %");
    assert_eq!(titles[13], "UI zoom: 50 %");
    assert_eq!(titles[25], "UI zoom: 300 %");
    for (i, pick) in picks.iter().enumerate() {
        assert_eq!(ZoomPick::from_id(pick.id()), Some(*pick), "{}", pick.id());
        assert!(picks[i + 1..].iter().all(|p| p.id() != pick.id()), "{}", pick.id());
        let prefix = match pick.target {
            ZoomTarget::Terminal => "zoom.terminal.",
            ZoomTarget::Ui => "zoom.ui.",
        };
        assert_eq!(pick.id(), format!("{prefix}{}", pick.step.percent()));
    }
    assert_eq!(ZoomPick::from_id("zoom.in"), None);
    assert_eq!(ZoomPick::from_id("zoom.terminal.95"), None);

    let mut zoom = ZoomState::default();
    let pick = ZoomPick::from_id("zoom.terminal.90").expect("row");
    assert!(zoom.set(pick.target, pick.step));
    assert_eq!((zoom.terminal.percent(), zoom.ui), (90, ZoomStep::DEFAULT));
    assert!(!zoom.set(pick.target, pick.step), "already 90 %");
    let pick = ZoomPick::from_id("zoom.ui.150").expect("row");
    assert!(zoom.set(pick.target, pick.step));
    assert_eq!((zoom.terminal.percent(), zoom.ui.percent()), (90, 150));
}

// ---- Ctrl+wheel ----------------------------------------------------------------------------------------------

#[test]
fn wheel_notches_become_steps() {
    let mut wheel = WheelZoom::default();
    assert_eq!(wheel.push(1.0), 1);
    assert_eq!(wheel.push(-1.0), -1);
    assert_eq!(wheel.push(3.0), 3);
    assert_eq!(wheel.push(-2.0), -2);
    assert_eq!(wheel.push(0.0), 0);
}

#[test]
fn small_wheel_deltas_accumulate_to_a_notch() {
    let mut wheel = WheelZoom::default();
    assert_eq!(wheel.push(0.4), 0);
    assert_eq!(wheel.push(0.4), 0);
    assert_eq!(wheel.push(0.4), 1); // 1.2 → one step, 0.2 left
    assert_eq!(wheel.push(0.7), 0);
    assert_eq!(wheel.push(0.2), 1);
    // Downwards too, with a fractional remainder.
    assert_eq!(wheel.push(-2.5), -2);
    assert_eq!(wheel.push(-0.5), -1);
    assert_eq!(wheel.push(-0.25), 0);
}

#[test]
fn a_direction_change_drops_the_leftover() {
    let mut wheel = WheelZoom::default();
    assert_eq!(wheel.push(0.75), 0);
    assert_eq!(wheel.push(-0.5), 0); // not -0.25 + ... : the 0.75 is gone
    assert_eq!(wheel.push(-0.5), -1);
    assert_eq!(wheel.push(-0.5), 0);
    assert_eq!(wheel.push(0.75), 0);
    assert_eq!(wheel.push(0.5), 1);
    // A zero delta in between keeps the leftover.
    assert_eq!(wheel.push(0.25), 0);
    assert_eq!(wheel.push(0.0), 0);
    assert_eq!(wheel.push(0.75), 1);
    assert_eq!(wheel.push(-0.25), 0);
    assert_eq!(wheel.push(0.0), 0);
    assert_eq!(wheel.push(-0.75), -1);
}

#[test]
fn bad_wheel_deltas_are_ignored() {
    let mut wheel = WheelZoom::default();
    assert_eq!(wheel.push(0.5), 0);
    assert_eq!(wheel.push(f32::NAN), 0);
    assert_eq!(wheel.push(f32::INFINITY), 0);
    assert_eq!(wheel.push(f32::NEG_INFINITY), 0);
    assert_eq!(wheel.push(0.5), 1, "the pending half notch survived");
    // Huge but finite deltas saturate instead of wrapping.
    assert_eq!(WheelZoom::default().push(1e30), i32::MAX);
    assert_eq!(WheelZoom::default().push(-1e30), i32::MIN);
}
