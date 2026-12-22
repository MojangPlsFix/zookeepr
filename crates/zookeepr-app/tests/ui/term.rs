//! TERM area, M1.U6 sprites (TEST-PLAN §11 M1.U6–U9): Herdr-style cell probes. Sprites paint into cells at a
//! fractional origin with the terminal cell size, at every `a11y.scales` value; probe coordinates come from the
//! same cell geometry snapped to device pixels, as Herdr's `src/sprites.rs` tests do.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, canvas, div, point,
    px, size,
};
use zookeepr_app::ui::{sprites, theme};

use crate::harness::{
    Backend, Spec, case,
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    scenes::cell_width,
    spec::Rgb,
};

/// A fractional origin exercises snapping (Herdr uses the same offsets).
const ORIGIN: (f32, f32) = (7.3, 5.7);
const SIZE: (f32, f32) = (128.0, 88.0);

/// The sprite grid, one character per cell; blanks paint nothing.
const ROWS: [&str; 4] = ["██▀▄ ⣿⡇⠁ \u{E0B0}\u{E0B2}", "─── │ ░▒▓", "╭─╮ │", "╰─╯"];

struct SpriteScene {
    cell: (f32, f32),
}

impl Render for SpriteScene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (w, h) = self.cell;
        div().size_full().bg(theme::BG).child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    for (row, text) in ROWS.iter().enumerate() {
                        for (col, c) in text.chars().enumerate().filter(|(_, c)| *c != ' ') {
                            let origin = point(px(ORIGIN.0 + col as f32 * w), px(ORIGIN.1 + row as f32 * h));
                            sprites::paint(
                                &c.to_string(),
                                Bounds::new(origin, size(px(w), px(h))),
                                theme::FG.into(),
                                window,
                            );
                        }
                    }
                },
            )
            .size_full(),
        )
    }
}

/// Device-pixel geometry of the grid at one scale.
struct Grid<'a> {
    shot: &'a Shot,
    cell: (f32, f32),
}

impl Grid<'_> {
    fn snap(&self, v: f32) -> u32 {
        (v * self.shot.scale).round() as u32
    }

    /// Device rect `[x0, x1) × [y0, y1)` of the cells `col0..=col1` × `row0..=row1`.
    fn cells(&self, (col0, row0): (usize, usize), (col1, row1): (usize, usize)) -> (u32, u32, u32, u32) {
        let (w, h) = self.cell;
        (
            self.snap(ORIGIN.0 + col0 as f32 * w),
            self.snap(ORIGIN.1 + row0 as f32 * h),
            self.snap(ORIGIN.0 + (col1 + 1) as f32 * w),
            self.snap(ORIGIN.1 + (row1 + 1) as f32 * h),
        )
    }

    fn cell(&self, col: usize, row: usize) -> (u32, u32, u32, u32) {
        self.cells((col, row), (col, row))
    }

    fn px(&self, x: u32, y: u32) -> Rgb {
        self.shot.pixel(x, y)
    }

    fn is(&self, x: u32, y: u32, token: Rgb) -> bool {
        self.px(x, y).max_channel_delta(token) <= Spec::get().limits.probe_channel_tolerance
    }

    /// Exactly fg (true) or exactly bg (false); anything else (a soft edge) fails.
    fn on(&self, x: u32, y: u32) -> bool {
        match (self.is(x, y, fg()), self.is(x, y, bg())) {
            (true, _) => true,
            (_, true) => false,
            _ => panic!("@{} ({x}, {y}) = {}: neither fg nor bg", self.shot.scale, self.px(x, y)),
        }
    }
}

fn open(scale: f32) -> (Shot, (f32, f32)) {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let cell = (cell_width(&cx), Spec::get().terminal_line_px());
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, SIZE, notifies.clone(), |_, cx| {
        cx.new(|_| SpriteScene { cell })
    });
    let fixture = Fixture {
        id: "term-sprites".into(),
        available: "M1".into(),
        base: None,
        scene: "term-sprites".into(),
        size: Some([SIZE.0, SIZE.1]),
        scales: vec![scale],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, scale, SIZE, missing, notifies);
    (driver.capture(), cell)
}

fn every_scale(check: impl Fn(&Grid)) {
    for &scale in &Spec::get().a11y.scales {
        let (shot, cell) = open(scale);
        check(&Grid { shot: &shot, cell });
    }
}

fn fg() -> Rgb {
    Rgb(theme::FG.rgb())
}

fn bg() -> Rgb {
    Rgb(theme::BG.rgb())
}

#[test]
fn term_sprite_blocks_fill_their_cells_edge_to_edge() {
    case(
        "term_sprite_blocks_fill_their_cells_edge_to_edge",
        None,
        "term-sprites",
        "probe",
        || {
            every_scale(|g| {
                let s = g.shot.scale;
                // Two full blocks: every device pixel of both cells is fg (no seam), the pixels around are bg.
                let (x0, y0, x1, y1) = g.cells((0, 0), (1, 0));
                for y in y0..y1 {
                    for x in x0..x1 {
                        assert!(g.is(x, y, fg()), "@{s} █ ({x}, {y}) = {}", g.px(x, y));
                    }
                }
                for y in y0..y1 {
                    assert!(g.is(x0 - 1, y, bg()), "@{s} left of █ row {y}");
                }
                for x in x0..x1 {
                    assert!(g.is(x, y0 - 1, bg()) && g.is(x, y1, bg()), "@{s} above/below █ col {x}");
                }
                // Half blocks split at the snapped middle.
                for (col, top_lit) in [(2, true), (3, false)] {
                    let (x0, y0, x1, y1) = g.cell(col, 0);
                    let mid = g.snap(ORIGIN.1 + g.cell.1 / 2.0);
                    for y in y0..y1 {
                        let want = if (y < mid) == top_lit { fg() } else { bg() };
                        for x in x0..x1 {
                            assert!(
                                g.is(x, y, want),
                                "@{s} half block col {col} ({x}, {y}) = {}",
                                g.px(x, y)
                            );
                        }
                    }
                }
                // Shades: one flat value per cell, increasing with density, the full block above them all.
                let shade = |col: usize| {
                    let (x0, y0, x1, y1) = g.cell(col, 1);
                    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
                    for (x, y) in [(x0, y0), (x1 - 1, y1 - 1), (cx, cy)] {
                        assert_eq!(g.px(x, y), g.px(cx, cy), "@{s} shade col {col} is not flat");
                    }
                    g.px(cx, cy).0[0]
                };
                let shades = [shade(6), shade(7), shade(8)];
                assert!(
                    0 < shades[0] && shades[0] < shades[1] && shades[1] < shades[2] && shades[2] < fg().0[0],
                    "@{s} ░▒▓ = {shades:?}"
                );
            });
        },
    );
}

#[test]
fn term_sprite_braille_dots_match_the_device_pixel_layout() {
    case(
        "term_sprite_braille_dots_match_the_device_pixel_layout",
        None,
        "term-sprites",
        "probe",
        || {
            every_scale(|g| {
                for (col, c) in [(5, '⣿'), (6, '⡇'), (7, '⠁')] {
                    let (x0, y0, x1, y1) = g.cell(col, 0);
                    let (dw, dh) = ((x1 - x0) as i32, (y1 - y0) as i32);
                    let dots = sprites::braille(c, dw, dh).expect("braille");
                    for py in 0..dh {
                        for px in 0..dw {
                            let on = dots.iter().any(|&[a, b, c, d]| a <= px && px < c && b <= py && py < d);
                            let (x, y) = (x0 + px as u32, y0 + py as u32);
                            let want = if on { fg() } else { bg() };
                            assert!(g.is(x, y, want), "@{} {c} ({px}, {py}) = {}", g.shot.scale, g.px(x, y));
                        }
                    }
                }
            });
        },
    );
}

#[test]
fn term_sprite_lines_run_unbroken_across_cells() {
    case(
        "term_sprite_lines_run_unbroken_across_cells",
        None,
        "term-sprites",
        "probe",
        || {
            every_scale(|g| {
                let s = g.shot.scale;
                // `───`: every device row across the three cells is either all fg or all bg, and at least one
                // is fg: the line reaches both outer edges with no gap at the cell joins and no soft edge.
                let (x0, y0, x1, y1) = g.cells((0, 1), (2, 1));
                let mut lit = 0;
                for y in y0..y1 {
                    let on = g.on(x0, y);
                    assert!((x0..x1).all(|x| g.on(x, y) == on), "@{s} ─ row {y} is broken");
                    lit += usize::from(on);
                }
                assert!(lit >= 1, "@{s} ─ drew nothing");
                // `│` over two rows: every device column is all fg or all bg from the top cell to the bottom one.
                let (x0, y0, x1, y1) = g.cells((4, 1), (4, 2));
                let mut lit = 0;
                for x in x0..x1 {
                    let on = g.on(x, y0);
                    assert!((y0..y1).all(|y| g.on(x, y) == on), "@{s} │ column {x} is broken");
                    lit += usize::from(on);
                }
                assert!(lit >= 1, "@{s} │ drew nothing");
            });
        },
    );
}

#[test]
fn term_sprite_rounded_corners_join_straight_lines() {
    case(
        "term_sprite_rounded_corners_join_straight_lines",
        None,
        "term-sprites",
        "probe",
        || {
            every_scale(|g| {
                let s = g.shot.scale;
                let (w, h) = g.cell;
                // Compare each arc endpoint with the neighbouring straight arm, including the background on
                // either side of the stroke (Herdr's tolerance: 24 of 255 per channel).
                for row in [2usize, 3] {
                    let cy = g.snap(ORIGIN.1 + row as f32 * h + h / 2.0);
                    for boundary in [1usize, 2] {
                        let edge = g.snap(ORIGIN.0 + boundary as f32 * w);
                        for y in cy - 3..=cy + 3 {
                            let (a, b) = (g.px(edge - 1, y).0[0], g.px(edge, y).0[0]);
                            assert!(
                                a.abs_diff(b) <= 24,
                                "@{s} horizontal join row {row} edge {boundary} y {y}: {a} vs {b}"
                            );
                        }
                    }
                }
                // The corners' vertical arms meet between rows 2 and 3.
                let edge = g.snap(ORIGIN.1 + 3.0 * h);
                for col in [0usize, 2] {
                    let cx = g.snap(ORIGIN.0 + col as f32 * w + w / 2.0);
                    for x in cx - 3..=cx + 3 {
                        let (a, b) = (g.px(x, edge - 1).0[0], g.px(x, edge).0[0]);
                        assert!(a.abs_diff(b) <= 24, "@{s} vertical join col {col} x {x}: {a} vs {b}");
                    }
                }
            });
        },
    );
}

#[test]
fn term_sprite_powerline_fills_to_its_flat_edge() {
    case(
        "term_sprite_powerline_fills_to_its_flat_edge",
        None,
        "term-sprites",
        "probe",
        || {
            every_scale(|g| {
                let s = g.shot.scale;
                // U+E0B0 points right: its left edge is solid over the middle rows, its top-right corner is bg.
                // U+E0B2 mirrors it.
                for (col, flat_left) in [(9usize, true), (10, false)] {
                    let (x0, y0, x1, y1) = g.cell(col, 0);
                    let (flat, tip) = if flat_left { (x0, x1 - 1) } else { (x1 - 1, x0) };
                    let (q1, q3) = (y0 + (y1 - y0) / 4 + 1, y1 - (y1 - y0) / 4 - 1);
                    for y in q1..=q3 {
                        assert!(
                            g.is(flat, y, fg()),
                            "@{s} col {col} flat edge ({flat}, {y}) = {}",
                            g.px(flat, y)
                        );
                    }
                    assert!(
                        g.is(tip, y0, bg()),
                        "@{s} col {col} corner ({tip}, {y0}) = {}",
                        g.px(tip, y0)
                    );
                    assert!(
                        g.is(tip, y1 - 1, bg()),
                        "@{s} col {col} corner ({tip}, {}) = {}",
                        y1 - 1,
                        g.px(tip, y1 - 1)
                    );
                }
            });
        },
    );
}
