//! Text runs, icon and fallback glyph cells: how the terminal view splits runs and fits glyphs into cells.

use super::*;
use zookeepr_app::vm::grid_ops::Style;

fn cell(text: &str) -> Cell {
    Cell {
        text: text.into(),
        width: CellWidth::Narrow,
        fg: Rgb::hex(0xd0d0d0),
        bg: None,
        attrs: Attrs::default(),
        underline: Underline::None,
        underline_color: None,
    }
}

fn row(texts: &[&str]) -> Vec<Cell> {
    texts.iter().map(|t| cell(t)).collect()
}

/// Box drawing, blocks, braille and powerline (`ui::sprites::is_sprite`'s ranges).
fn sprite(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| matches!(c as u32, 0x2500..=0x259F | 0x2800..=0x28FF | 0xE0B0..=0xE0BF))
}

const CLAUDE: &str = "\u{EC82}";

#[test]
fn icon_cells_one_when_followed_two_when_spaced() {
    assert_eq!(icon_cells(&row(&[CLAUDE, "|"]), 0, sprite), Some(1));
    assert_eq!(icon_cells(&row(&[CLAUDE, " "]), 0, sprite), Some(2));
    assert_eq!(icon_cells(&row(&[CLAUDE, ""]), 0, sprite), Some(2));
    assert_eq!(icon_cells(&row(&["a", CLAUDE]), 1, sprite), Some(2));
    let mut wide = row(&[CLAUDE, "|"]);
    wide[0].width = CellWidth::Wide;
    assert_eq!(icon_cells(&wide, 0, sprite), Some(2));
    // Powerline is a sprite, `a` and a cluster are text, U+10FFFD is not in the symbols font.
    assert_eq!(icon_cells(&row(&["\u{E0B0}", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&["a", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&["\u{EC82}\u{EC81}", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&["\u{10FFFD}", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&[]), 0, sprite), None);
}

#[test]
fn text_runs_split_around_icons() {
    let plain = row(&["a", "b"]);
    assert_eq!(
        split_run(&plain, 0, "ab", Style::default(), sprite),
        vec![RunPiece::Text { x: 0, range: 0..2 }]
    );
    let r = row(&["x", "a", CLAUDE, "|", "b"]);
    let text = format!("a{CLAUDE}|b");
    assert_eq!(
        split_run(&r, 1, &text, Style::default(), sprite),
        vec![
            RunPiece::Text { x: 1, range: 0..1 },
            RunPiece::Icon {
                x: 2,
                c: '\u{EC82}',
                cells: 1
            },
            RunPiece::Text { x: 3, range: 4..6 },
        ]
    );
    // An icon at the end of a run, before a blank, gets two cells.
    let r = row(&["a", CLAUDE, " "]);
    assert_eq!(
        split_run(&r, 0, &format!("a{CLAUDE}"), Style::default(), sprite),
        vec![
            RunPiece::Text { x: 0, range: 0..1 },
            RunPiece::Icon {
                x: 1,
                c: '\u{EC82}',
                cells: 2
            },
        ]
    );
    // An icon first, then text; and text the cells do not hold stays one text piece from where they differ.
    let r = row(&[CLAUDE, "|"]);
    assert_eq!(
        split_run(&r, 0, &format!("{CLAUDE}|z"), Style::default(), sprite),
        vec![
            RunPiece::Icon {
                x: 0,
                c: '\u{EC82}',
                cells: 1
            },
            RunPiece::Text { x: 1, range: 3..5 },
        ]
    );
    let r = row(&[CLAUDE]);
    assert_eq!(
        split_run(&r, 0, &format!("{CLAUDE}z"), Style::default(), sprite),
        vec![
            RunPiece::Icon {
                x: 0,
                c: '\u{EC82}',
                cells: 2
            },
            RunPiece::Text { x: 1, range: 3..4 },
        ]
    );
}

/// Claude Code's `[✔]`: the heavy check mark JetBrains Mono lacks is its own piece, one cell wide as the VT says;
/// the brackets around it stay text.
#[test]
fn text_runs_split_around_graphemes_the_mono_font_lacks() {
    let r = row(&["[", "\u{2714}", "]", "a"]);
    let text = "[\u{2714}]a";
    let fallback = RunPiece::Fallback {
        x: 1,
        range: 1..4,
        cells: 1,
    };
    assert_eq!(
        split_run(&r, 0, text, Style::default(), sprite),
        vec![
            RunPiece::Text { x: 0, range: 0..1 },
            fallback.clone(),
            RunPiece::Text { x: 2, range: 4..6 },
        ]
    );
    assert_eq!(
        split_run(
            &r,
            0,
            text,
            Style {
                bold: false,
                italic: true
            },
            sprite
        )[1],
        fallback,
        "the italic face lacks it too"
    );
    // A wide emoji fits its two cells; VS16 asks for emoji presentation even of a character the font has.
    let mut wide = row(&["\u{1F600}", ""]);
    wide[0].width = CellWidth::Wide;
    assert_eq!(fallback_cells(&wide, 0, Style::default(), sprite), Some(2));
    assert_eq!(
        fallback_cells(&row(&["#\u{FE0F}"]), 0, Style::default(), sprite),
        Some(1)
    );
    // Letters, sprites, icons and empty cells are not fallback glyphs.
    for text in ["a", "é", "\u{2500}", CLAUDE, ""] {
        assert_eq!(
            fallback_cells(&row(&[text]), 0, Style::default(), sprite),
            None,
            "{text:?}"
        );
    }
}

#[test]
fn variation_selectors_override_the_cells_default_presentation() {
    // Narrow U+2714 defaults to text, wide U+1F600 to emoji.
    assert!(text_presentation("\u{2714}", 1));
    assert!(!text_presentation("\u{1F600}", 2));
    // VS16 asks for emoji in a narrow cell, VS15 for text in a wide one.
    assert!(!text_presentation("\u{2714}\u{FE0F}", 1));
    assert!(text_presentation("\u{231A}\u{FE0E}", 2));
}

#[test]
fn fallback_glyphs_shrink_to_their_cells_never_grow() {
    // An 8×17 cell with its baseline 13 px down (JetBrains Mono at 13 px).
    let cell = (8, 17);
    // Fits as is.
    assert_eq!(fallback_shrink(8.0, 12.0, 3.0, 1, cell, 13), 1.0);
    // An advance of 16 px into one cell, or two.
    assert_eq!(fallback_shrink(16.0, 12.0, 3.0, 1, cell, 13), 0.5);
    assert_eq!(fallback_shrink(16.0, 12.0, 3.0, 2, cell, 13), 1.0);
    // A tall ascent or a deep descent shrinks it under the baseline.
    assert_eq!(fallback_shrink(6.0, 26.0, 3.0, 1, cell, 13), 0.5);
    assert_eq!(fallback_shrink(6.0, 12.0, 8.0, 1, cell, 13), 0.5);
}

/// The device-px box `fit` puts the outline of `c` in, from the first cell's left edge and top.
fn ink_box(c: char, fit: IconFit, scale: f32) -> (f32, f32, f32, f32) {
    let face = FontFile::Icons.face().expect("icons");
    let b = face
        .glyph_bounding_box(face.glyph_index(c).expect("glyph"))
        .expect("outline");
    let s = fit.size * scale / f32::from(face.units_per_em());
    let (x, y) = (fit.x * scale, fit.baseline * scale);
    (
        x + f32::from(b.x_min) * s,
        y - f32::from(b.y_max) * s,
        x + f32::from(b.x_max) * s,
        y - f32::from(b.y_min) * s,
    )
}

#[derive(serde::Deserialize)]
struct Manifest {
    grid: Grid,
    scale: Vec<ScaleRow>,
    glyph: Vec<Glyph>,
}

#[derive(serde::Deserialize)]
struct Grid {
    cols: u16,
    rows: u16,
}

#[derive(serde::Deserialize)]
struct ScaleRow {
    scale: f32,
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

fn fixture_dir() -> PathBuf {
    repo().join("crates/zookeepr-testkit/fixtures/fonts")
}

fn manifest() -> Manifest {
    let text = std::fs::read_to_string(fixture_dir().join("manifest.toml")).expect("manifest");
    toml::from_str(&text).expect("parse manifest")
}

#[test]
fn ac_term_06_font_fixture_icons_fit_their_cells_at_every_scale() {
    let m = manifest();
    let mut term = Terminal::new(m.grid.cols, m.grid.rows, Hooks::new()).expect("terminal");
    term.write(&std::fs::read(fixture_dir().join("font-fixture.vt")).expect("fixture vt"));
    let frame = RenderState::new()
        .expect("render state")
        .render(&mut term, Instant::now())
        .expect("frame");
    let mut icons = 0;
    for g in &m.glyph {
        let cells = &frame.rows[g.row - 1].cells;
        let c = char::from_u32(g.cp).expect("codepoint");
        assert_eq!(cells[g.col - 1].text, c.to_string(), "{}: replayed cell", g.id);
        let fitted = icon_cells(cells, g.col - 1, sprite);
        if g.render != "icon-fit" {
            assert_eq!(fitted, None, "{}: sprites are not fitted", g.id);
            continue;
        }
        icons += 1;
        assert_eq!(fitted, Some(g.cells), "{}: cells", g.id);
        for s in &m.scale {
            let cm = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, s.scale).expect("metrics");
            let fit = fit_icon(c, g.cells, (cm.advance, cm.height), s.scale).expect("fit");
            let (x0, y0, x1, y1) = ink_box(c, fit, s.scale);
            let (w, h) = ((cm.advance as usize * g.cells) as f32, cm.height as f32);
            let eps = 1e-3;
            assert!(
                x0 >= ICON_INSET - eps
                    && y0 >= ICON_INSET - eps
                    && x1 <= w - ICON_INSET + eps
                    && y1 <= h - ICON_INSET + eps,
                "{} @{}: ink {:?} outside {w}x{h}",
                g.id,
                s.scale,
                (x0, y0, x1, y1)
            );
            // Centred in its box, and as large as the box allows on at least one axis share.
            assert!(
                ((x0 - 0.0) - (w - x1)).abs() < 0.01,
                "{} @{}: not centred across",
                g.id,
                s.scale
            );
            assert!(
                ((y0 - 0.0) - (h - y1)).abs() < 0.01,
                "{} @{}: not centred down",
                g.id,
                s.scale
            );
            let filled = ((x1 - x0) / (w * if g.cells > 1 { 0.75 } else { 0.9 }).min(w - 2.0))
                .max((y1 - y0) / (h * 0.72).min(h - 2.0));
            assert!((filled - 1.0).abs() < 0.01, "{} @{}: fills {filled}", g.id, s.scale);
        }
    }
    assert_eq!(icons, 22);
}

#[test]
fn two_cells_fit_a_larger_icon_than_one() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let cm = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, scale).expect("metrics");
        let one = fit_icon('\u{EC82}', 1, (cm.advance, cm.height), scale).expect("fit");
        let two = fit_icon('\u{EC82}', 2, (cm.advance, cm.height), scale).expect("fit");
        assert!(two.size > one.size, "@{scale}: {} <= {}", two.size, one.size);
    }
    assert_eq!(fit_icon('a', 1, (8, 15), 1.0), None);
}

/// Ink width and height of `c` fitted into `cells` cells of `cell` device px at scale 1.
fn ink_size(c: char, cells: usize, cell: (u32, u32)) -> (f32, f32) {
    let fit = fit_icon(c, cells, cell, 1.0).expect("fit");
    let (x0, y0, x1, y1) = ink_box(c, fit, 1.0);
    (x1 - x0, y1 - y0)
}

#[test]
fn icon_fit_shares_and_inset_bind_where_they_are_smallest() {
    let c = '\u{EC82}';
    let near = |got: f32, want: f32, what: &str| assert!((got - want).abs() < 0.01, "{what}: {got} != {want}");
    // Narrow tall cells: the width share binds, 3/4 of two cells and 9/10 of one.
    near(ink_size(c, 2, (10, 60)).0, 15.0, "two cells, width share");
    near(ink_size(c, 1, (30, 90)).0, 27.0, "one cell, width share");
    // …unless the 1 px inset on each side is tighter.
    near(ink_size(c, 1, (10, 60)).0, 8.0, "one cell, inset");
    // Wide short cells: the height share binds, then the inset.
    near(ink_size(c, 1, (60, 15)).1, 10.8, "height share");
    near(ink_size(c, 1, (60, 6)).1, 4.0, "height inset");
}
