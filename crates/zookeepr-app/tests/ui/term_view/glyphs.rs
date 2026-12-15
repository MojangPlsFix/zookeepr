//! Nerd Font icons in the terminal: every fixture glyph fits one or two cells at every scale (AC-TERM-06).

use std::path::PathBuf;

use zookeepr_app::ui::theme;
use zookeepr_app::vm::keymap::Keymap;

use super::{SMALL, Term, cells, is, rgb};
use crate::harness::{Spec, case};

#[derive(serde::Deserialize)]
struct Manifest {
    glyph: Vec<Glyph>,
}

#[derive(serde::Deserialize)]
struct Glyph {
    id: String,
    cp: u32,
    render: String,
    row: usize,
    col: usize,
    cells: usize,
}

fn fixture_glyphs() -> Vec<Glyph> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../zookeepr-testkit/fixtures/fonts/manifest.toml");
    let text = std::fs::read_to_string(&path).expect("font fixture manifest");
    let m: Manifest = toml::from_str(&text).expect("parse manifest");
    m.glyph.into_iter().filter(|g| g.render == "icon-fit").collect()
}

/// The fixture's icons at their manifest cells; whatever follows a box (the fixture's `|`) is drawn in `#000`, so
/// every lit pixel on a row belongs to an icon.
fn icon_stream(glyphs: &[Glyph]) -> String {
    let mut s = String::from("\x1b[?25l");
    for g in glyphs {
        let c = char::from_u32(g.cp).expect("codepoint");
        s += &format!("\x1b[{};{}H{c}", g.row, g.col);
        if g.cells == 1 {
            s += "\x1b[38;2;0;0;0m|\x1b[0m";
        }
    }
    s
}

#[test]
fn ac_term_06_nerd_font_icons_fit_one_or_two_cells_at_every_scale() {
    case(
        "ac_term_06_nerd_font_icons_fit_one_or_two_cells_at_every_scale",
        Some("AC-TERM-06"),
        "s-font-fixture",
        "probe",
        || {
            let glyphs = fixture_glyphs();
            assert!(glyphs.iter().any(|g| g.cells == 1) && glyphs.iter().any(|g| g.cells == 2));
            for &scale in &Spec::get().a11y.scales {
                let mut t = Term::open(scale, SMALL, Keymap::defaults(), false);
                t.feed(&icon_stream(&glyphs));
                let shot = t.driver.capture();
                if !shot.backend.has_pixels() {
                    return;
                }
                assert!(shot.missing_glyphs.is_empty(), "@{scale}: {:?}", shot.missing_glyphs);
                let bg = rgb(theme::BG);
                let width = shot.pixels().width();
                let mut mass = std::collections::HashMap::new();
                for g in &glyphs {
                    let (x0, y0, x1, y1) = cells(&mut t, &shot, (g.col - 1, g.col - 1 + g.cells), g.row - 1);
                    let ink = (y0..y1)
                        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                        .filter(|&(x, y)| !is(&shot, x, y, bg))
                        .count();
                    assert!(ink > 0, "@{scale} {}: no ink in its box", g.id);
                    mass.insert(g.id.clone(), ink);
                    // Nothing lit on the row outside the boxes of its icons.
                    let boxes: Vec<(u32, u32)> = glyphs
                        .iter()
                        .filter(|o| o.row == g.row)
                        .map(|o| {
                            let (a, _, b, _) = cells(&mut t, &shot, (o.col - 1, o.col - 1 + o.cells), o.row - 1);
                            (a, b)
                        })
                        .collect();
                    for y in y0..y1 {
                        for x in 0..width {
                            if boxes.iter().any(|(a, b)| (*a..*b).contains(&x)) {
                                continue;
                            }
                            assert!(
                                is(&shot, x, y, bg),
                                "@{scale} {}: ink outside the icon boxes at ({x}, {y}) = {}",
                                g.id,
                                shot.pixel(x, y)
                            );
                        }
                    }
                    // And none above or below the row: the icon stays inside its line.
                    for x in x0..x1 {
                        for y in [y0.saturating_sub(1), y1] {
                            assert!(
                                is(&shot, x, y, bg),
                                "@{scale} {}: ink at ({x}, {y}) beyond the row",
                                g.id
                            );
                        }
                    }
                }
                // Two cells hold a larger icon than one.
                for g in glyphs.iter().filter(|g| g.cells == 2) {
                    let tight = glyphs.iter().find(|o| o.cp == g.cp && o.cells == 1);
                    if let Some(tight) = tight {
                        assert!(
                            mass[&g.id] > mass[&tight.id],
                            "@{scale} {}: {} <= {}",
                            g.id,
                            mass[&g.id],
                            mass[&tight.id]
                        );
                    }
                }
            }
        },
    );
}
