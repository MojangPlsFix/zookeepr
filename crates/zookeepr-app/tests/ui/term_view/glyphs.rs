//! Nerd Font icons in the terminal: every fixture glyph fits one or two cells at every scale (AC-TERM-06); glyphs
//! of the platform's fallback fonts stay inside the cells the VT gave them.

use std::path::PathBuf;

use zookeepr_app::ui::{sprites, theme};
use zookeepr_app::vm::keymap::Keymap;

use super::{SMALL, Term, cells, is, rgb};
use crate::harness::{Spec, case, render::GlyphSprite, spec::Rgb, text::with_system_fonts};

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

/// `[✔] ✓ ✳ 😀 a` on the second row, each glyph with the cells the VT gives it and its colour: `[✔]` as Claude
/// Code's question UI draws a ticked box, the brackets red and blue around the green check, so the check's ink is
/// told from theirs; the colour emoji keeps its own colours (`None`).
const FALLBACK_ROW: [(&str, usize, Option<[u8; 3]>); 7] = [
    ("[", 0, Some([255, 0, 0])),
    ("\u{2714}", 1, Some([0, 255, 0])),
    ("]", 2, Some([0, 0, 255])),
    ("\u{2713}", 4, Some([0, 255, 0])),
    ("\u{2733}", 6, Some([0, 255, 0])),
    ("\u{1F600}", 8, None),
    ("a", 11, Some([255, 0, 0])),
];

/// The cells the VT gives a [`FALLBACK_ROW`] glyph: the emoji is wide.
fn width(text: &str) -> usize {
    if text == "\u{1F600}" { 2 } else { 1 }
}

/// Whether `p` is the background or `color` over it: no channel `color` lacks is lit.
fn own_ink(p: Rgb, color: [u8; 3], bg: Rgb) -> bool {
    let tolerance = Spec::get().limits.probe_channel_tolerance;
    (0..3).all(|i| color[i] != 0 || p.0[i] <= bg.0[i].saturating_add(tolerance))
}

/// Claude Code's `[✔]` and its tab marks: graphemes JetBrains Mono lacks come from the platform's fallback fonts
/// (Segoe UI Symbol and Emoji on Windows, DejaVu or Noto on Linux). Each is shrunk and centred into the one or two
/// cells the VT gave it (U+2714 is one: East Asian Width neutral), never over its neighbours or out of its row.
/// Every backend checks the glyphs' raster bounds (`no-gpu` on Windows: DirectWrite still rasterises them); a
/// pixel backend checks their ink too.
#[test]
fn term_view_fallback_glyphs_stay_inside_their_cells() {
    case(
        "term_view_fallback_glyphs_stay_inside_their_cells",
        None,
        "term-view",
        "probe",
        || {
            for &scale in &Spec::get().a11y.scales {
                let mut t = with_system_fonts(|| Term::open(scale, SMALL, Keymap::defaults(), false));
                let mut stream = String::from("\x1b[?25l\x1b[2;1H");
                let mut col = 0;
                for (text, at, color) in FALLBACK_ROW {
                    stream += &" ".repeat(at - col);
                    let [r, g, b] = color.unwrap_or([255, 255, 255]);
                    stream += &format!("\x1b[38;2;{r};{g};{b}m{text}");
                    col = at + width(text);
                }
                t.feed(&stream);
                let shot = t.driver.capture();
                assert!(
                    shot.missing_glyphs.is_empty(),
                    "@{scale}: no system font has {:?}",
                    shot.missing_glyphs
                );
                let (x0, y0, x1, y1) = cells(&mut t, &shot, (0, 13), 1);
                let sprites = t.driver.glyph_sprites();
                // ✳ is not a font glyph: the app draws Claude Code's spinner marks (`ui/sprites.rs`).
                for (text, at, _) in FALLBACK_ROW.into_iter().filter(|g| !sprites::is_sprite(g.0)) {
                    let (gx0, _, gx1, _) = cells(&mut t, &shot, (at, at + width(text)), 1);
                    let (gx0, gx1, top, bottom) = (gx0 as f32, gx1 as f32, y0 as f32, y1 as f32);
                    // A sprite's device box: left, top, right, bottom.
                    let edges = |s: &GlyphSprite| {
                        let (o, d) = (s.bounds.origin, s.bounds.size);
                        (o.x.0, o.y.0, o.x.0 + d.width.0, o.y.0 + d.height.0)
                    };
                    let mine: Vec<_> = sprites
                        .iter()
                        .map(edges)
                        .filter(|(l, _, r, _)| (gx0..gx1).contains(&((l + r) / 2.0)))
                        .collect();
                    assert!(
                        !mine.is_empty(),
                        "@{scale}: no glyph centred in the cells of {text:?}: {sprites:?}"
                    );
                    for (l, t, r, b) in mine {
                        assert!(
                            gx0 <= l && r <= gx1 && top <= t && b <= bottom,
                            "@{scale}: {text:?} drawn at x {l}..{r}, y {t}..{b} outside its cells x {gx0}..{gx1}, \
                             y {top}..{bottom}"
                        );
                    }
                }
                if !shot.backend.has_pixels() {
                    continue;
                }
                let bg = rgb(theme::BG);
                // Nothing above or below the row.
                for y in [y0 - 1, y1] {
                    for x in x0..x1 {
                        assert!(is(&shot, x, y, bg), "@{scale}: ink at ({x}, {y}) beyond the row");
                    }
                }
                for col in 0..13 {
                    let glyph = FALLBACK_ROW
                        .iter()
                        .find(|(text, at, _)| (*at..at + width(text)).contains(&col));
                    let (cx0, _, cx1, _) = cells(&mut t, &shot, (col, col + 1), 1);
                    for y in y0..y1 {
                        for x in cx0..cx1 {
                            let p = shot.pixel(x, y);
                            let owned = match glyph {
                                None => is(&shot, x, y, bg),
                                Some((_, _, Some(color))) => own_ink(p, *color, bg),
                                Some((_, _, None)) => true,
                            };
                            assert!(
                                owned,
                                "@{scale}: cell {col} ({:?}) has foreign ink at ({x}, {y}) = {p}",
                                glyph.map(|g| g.0)
                            );
                        }
                    }
                }
                for (text, at, _) in FALLBACK_ROW {
                    let (gx0, _, gx1, _) = cells(&mut t, &shot, (at, at + width(text)), 1);
                    let lit = (y0..y1).any(|y| (gx0..gx1).any(|x| !is(&shot, x, y, bg)));
                    assert!(lit, "@{scale}: {text:?} drew no ink in its cells");
                }
            }
        },
    );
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
                    return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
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
