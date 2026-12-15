//! The font fixture and font embedding (M0.B9, M1.U1): no ligatures (AC-TYPE-11), the fixture against its approved
//! baselines at every scale (AC-TYPE-13), and a render that needs no system font (AC-TYPE-07).

use crate::harness::{Scenario, Spec, case, scenes::LIGATURE_ROW, text::with_system_fonts};

#[test]
fn ac_type_11_no_ligatures_one_glyph_per_cell() {
    case(
        "ac_type_11_no_ligatures_one_glyph_per_cell",
        Some("AC-TYPE-11"),
        "s-font-fixture",
        "unit",
        || {
            let shot = Scenario::new("s-font-fixture").render();
            let size = Spec::get().type_.terminal_size;
            // Row (9) is shaped in JetBrains Mono with no font features, as the terminal grid shapes its runs.
            let lines: Vec<_> = shot
                .text()
                .history
                .iter()
                .filter(|l| l.text == LIGATURE_ROW && l.size == size)
                .collect();
            assert!(!lines.is_empty(), "the ligature row was never shaped");
            for line in lines {
                assert_eq!(
                    line.glyphs,
                    line.text.chars().count(),
                    "{:?}: one glyph per character",
                    line.text
                );
                let merged: Vec<&str> = line
                    .substituted
                    .iter()
                    .filter_map(|&i| line.text.get(i..i + 1))
                    .collect();
                assert!(
                    merged.is_empty(),
                    "{:?}: substituted glyphs (a ligature) at {merged:?}",
                    line.text
                );
            }
        },
    );
}

fn font_fixture_golden(name: &str, scale: f32) {
    case(name, Some("AC-TYPE-13"), "s-font-fixture", "golden", || {
        let shot = Scenario::new("s-font-fixture").scale(scale).render();
        for n in 1..=9 {
            shot.assert_inside(&format!("font.row:{n}"), "window");
        }
        shot.golden();
    });
}

#[test]
fn ac_type_13_font_fixture_at_1() {
    font_fixture_golden("ac_type_13_font_fixture_at_1", 1.0);
}

#[test]
fn ac_type_13_font_fixture_at_1_25() {
    font_fixture_golden("ac_type_13_font_fixture_at_1_25", 1.25);
}

#[test]
fn ac_type_13_font_fixture_at_1_5() {
    font_fixture_golden("ac_type_13_font_fixture_at_1_5", 1.5);
}

#[test]
fn ac_type_13_font_fixture_at_2() {
    font_fixture_golden("ac_type_13_font_fixture_at_2", 2.0);
}

#[test]
fn ac_type_13_covers_every_scale() {
    assert_eq!(
        Spec::get().a11y.scales,
        [1.0, 1.25, 1.5, 2.0],
        "a test per a11y.scales value"
    );
}

#[test]
fn ac_type_07_fonts_are_embedded() {
    case(
        "ac_type_07_fonts_are_embedded",
        Some("AC-TYPE-07"),
        "s-no-system-fonts",
        "probe",
        || {
            // The harness default: system font discovery returns no families.
            let embedded = Scenario::new("s-no-system-fonts").render();
            // The production text system, system fonts discovered.
            let system = with_system_fonts(|| {
                Scenario::new("s-no-system-fonts")
                    .step("system fonts discovered", |_| {})
                    .render()
            });
            let (a, b) = (embedded.pixels(), system.pixels());
            assert_eq!(a.dimensions(), b.dimensions());
            let differing = a.pixels().zip(b.pixels()).filter(|(p, q)| p != q).count();
            assert_eq!(
                differing, 0,
                "{differing} pixels differ once system fonts are discovered"
            );
        },
    );
}
