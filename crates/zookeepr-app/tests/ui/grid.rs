//! TERM area, M1.U7 grid painting (TEST-PLAN §11 M1.U6–U9): a `Frame` from a real `zookeepr-vt` terminal fed SGR,
//! wide-character, cursor and box-drawing sequences is painted by `ui::grid_paint`, then its cells are probed at every
//! `a11y.scales` value. Probe coordinates come from the same cell geometry snapped to device pixels.

use std::{cell::Cell as Counter, cell::RefCell, rc::Rc, time::Duration, time::Instant};

use gpui::{
    AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, canvas, div, point,
    px, size,
};
use zookeepr_app::{
    font_files::FontFile,
    ui::{
        grid_paint::{self, GridMetrics, GridPainter, GridView},
        theme,
    },
    vm::grid_ops::Scrollback,
};
use zookeepr_vt::{
    Hooks, Terminal,
    render::{Frame, RenderState},
};

use crate::harness::{
    Backend, Spec, case,
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    scenes::cell_width,
    spec::Rgb,
};

/// A `cols`×`rows` terminal fed `bytes`, rendered once.
fn frame(cols: u16, rows: u16, bytes: &str) -> Frame {
    let mut term = Terminal::new(cols, rows, Hooks::default()).expect("terminal");
    term.write(bytes.as_bytes());
    RenderState::new()
        .expect("render state")
        .render(&mut term, Instant::now())
        .expect("frame")
}

/// Cell metrics for the scenes: the harness cell and baseline/decoration lines from JetBrains Mono's tables.
fn metrics(cell: (f32, f32)) -> GridMetrics {
    let fs = Spec::get().type_.terminal_size;
    let m = FontFile::MonoRegular.metrics().expect("mono metrics");
    let (ascent, descent) = (m.scale(i32::from(m.ascender), fs), m.scale(i32::from(m.descender), fs));
    let baseline = ((cell.1 - (ascent - descent)) / 2.0 + ascent).round();
    GridMetrics {
        cell: size(px(cell.0), px(cell.1)),
        font_size: px(fs),
        glyph_x: px(0.0),
        baseline: px(baseline),
        underline: px(baseline + 1.0),
        underline_thickness: px(1.0),
        strike: px(baseline - (fs * 0.3).round()),
        strike_thickness: px(1.0),
    }
}

/// One terminal of a scene: its frame, view and painter.
struct Pane {
    frame: Frame,
    view: GridView,
    painter: GridPainter,
}

/// Panes stacked top to bottom, each `pane` logical px.
struct GridScene {
    panes: Rc<RefCell<Vec<Pane>>>,
    metrics: GridMetrics,
    pane: (f32, f32),
}

impl Render for GridScene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (panes, metrics, (w, h)) = (self.panes.clone(), self.metrics, self.pane);
        div().size_full().bg(theme::BG).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    for (i, pane) in panes.borrow_mut().iter_mut().enumerate() {
                        let at = Bounds::new(bounds.origin + point(px(0.0), px(h * i as f32)), size(px(w), px(h)));
                        pane.painter
                            .paint_grid(at, &pane.frame, &[], &metrics, pane.view, window, cx);
                    }
                },
            )
            .size_full(),
        )
    }
}

/// Rounds `v` up to a multiple of 4 logical px: whole device pixels at every `a11y.scales` value.
fn device_whole(v: f32) -> f32 {
    (v / 4.0).ceil() * 4.0
}

/// A scene painting `cols`×`rows` terminals, one per pane, at one scale.
struct Grid {
    driver: Driver,
    cell: (f32, f32),
    pane: (f32, f32),
    scale: f32,
}

impl Grid {
    fn open(scale: f32, cols: u16, rows: u16, panes: &[(&str, GridView)]) -> Grid {
        let backend = Backend::selected();
        let (mut cx, missing) = new_context(backend);
        let cell = (cell_width(&cx), Spec::get().terminal_line_px());
        let pane = (
            device_whole(cell.0 * f32::from(cols) + 2.0 * grid_paint::PADDING_X),
            device_whole(cell.1 * f32::from(rows) + 2.0 * grid_paint::PADDING_Y),
        );
        let logical = (pane.0, pane.1 * panes.len() as f32);
        let panes = panes
            .iter()
            .map(|(bytes, view)| Pane {
                frame: frame(cols, rows, bytes),
                view: *view,
                painter: GridPainter::default(),
            })
            .collect();
        let notifies = Rc::new(Counter::new(0));
        let window = Driver::open_view(&mut cx, logical, notifies.clone(), |_, cx| {
            cx.new(|_| GridScene {
                panes: Rc::new(RefCell::new(panes)),
                metrics: metrics(cell),
                pane,
            })
        });
        let fixture = Fixture {
            id: "term-grid".into(),
            available: "M1".into(),
            base: None,
            scene: "term-grid".into(),
            size: Some([logical.0, logical.1]),
            scales: vec![scale],
            clock: String::new(),
            config: String::new(),
            step: Vec::new(),
        };
        let driver = Driver::from_parts(cx, window, backend, &fixture, scale, logical, missing, notifies);
        Grid {
            driver,
            cell,
            pane,
            scale,
        }
    }

    fn snap(&self, v: f32) -> u32 {
        (v * self.scale).round() as u32
    }

    /// The logical x of column `col` plus `dx`.
    fn x(&self, col: usize, dx: f32) -> u32 {
        self.snap(grid_paint::PADDING_X + col as f32 * self.cell.0 + dx)
    }

    /// The logical y of row `row` of pane `pane` plus `dy`.
    fn y(&self, pane: usize, row: usize, dy: f32) -> u32 {
        self.snap(pane as f32 * self.pane.1 + grid_paint::PADDING_Y + row as f32 * self.cell.1 + dy)
    }

    /// Device rect `[x0, x1) × [y0, y1)` of cells `col0..col1` × `row0..row1` (exclusive ends) of pane `pane`.
    fn cells(&self, pane: usize, (col0, row0): (usize, usize), (col1, row1): (usize, usize)) -> (u32, u32, u32, u32) {
        (
            self.x(col0, 0.0),
            self.y(pane, row0, 0.0),
            self.x(col1, 0.0),
            self.y(pane, row1, 0.0),
        )
    }

    fn cell(&self, pane: usize, col: usize, row: usize) -> (u32, u32, u32, u32) {
        self.cells(pane, (col, row), (col + 1, row + 1))
    }
}

fn every_scale(check: impl Fn(f32)) {
    for &scale in &Spec::get().a11y.scales {
        check(scale);
    }
}

fn rgb(c: theme::Color) -> Rgb {
    Rgb(c.rgb())
}

fn ansi(i: usize) -> Rgb {
    rgb(theme::ZOOKEEPR_OLED.ansi[i])
}

fn is(shot: &Shot, x: u32, y: u32, want: Rgb) -> bool {
    shot.pixel(x, y).max_channel_delta(want) <= Spec::get().limits.probe_channel_tolerance
}

/// Every device pixel of `rect` is `want`.
fn assert_fill(shot: &Shot, (x0, y0, x1, y1): (u32, u32, u32, u32), want: Rgb, what: &str) {
    assert!(x1 > x0 && y1 > y0, "@{} {what}: empty rect", shot.scale);
    for y in y0..y1 {
        for x in x0..x1 {
            assert!(
                is(shot, x, y, want),
                "@{} {what} ({x}, {y}) = {} != {want}",
                shot.scale,
                shot.pixel(x, y)
            );
        }
    }
}

/// Pixels of `rect` that are not `bg`.
fn inked(shot: &Shot, (x0, y0, x1, y1): (u32, u32, u32, u32), bg: Rgb) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| !is(shot, x, y, bg))
        .count()
}

const FOCUSED: GridView = GridView {
    focused: true,
    scroll: None,
    held: false,
    cut: gpui::px(0.0),
};

/// Rows: SGR backgrounds (green, red); full blocks in red, bright black, black and the default foreground; a wide
/// character on blue then two narrow letters; red text. `ESC[?25l` hides the cursor so it covers no probe.
const SGR: &str = "\x1b[?25l\x1b[42m  \x1b[41m \x1b[0m\r\n\
    \x1b[31m█\x1b[90m█\x1b[30m█\x1b[0m█\r\n\
    \x1b[44m中\x1b[0mab\r\n\
    \x1b[31mHHHH\x1b[0m";

#[test]
fn ac_term_02_sgr_colours_and_wide_characters_paint_from_the_frame() {
    case(
        "ac_term_02_sgr_colours_and_wide_characters_paint_from_the_frame",
        Some("AC-TERM-02"),
        "term-grid",
        "probe",
        || {
            every_scale(|scale| {
                let mut g = Grid::open(scale, 8, 4, &[(SGR, FOCUSED)]);
                let shot = g.driver.capture();
                let bg = rgb(theme::BG);
                // Background runs fill their cells edge to edge; the default background paints colors.bg.
                assert_fill(&shot, g.cells(0, (0, 0), (2, 1)), ansi(2), "SGR 42");
                assert_fill(&shot, g.cell(0, 2, 0), ansi(1), "SGR 41");
                assert_fill(&shot, g.cells(0, (3, 0), (8, 1)), bg, "default bg");
                // Blocks show the resolved foreground exactly: colour 0 is ansi.black, not #000.
                for (col, want, what) in [
                    (0, ansi(1), "SGR 31"),
                    (1, ansi(8), "SGR 90 bright black"),
                    (2, ansi(0), "SGR 30 black"),
                    (3, rgb(theme::ZOOKEEPR_OLED.fg), "default fg"),
                ] {
                    assert_fill(&shot, g.cell(0, col, 1), want, what);
                }
                // A wide character: the background covers both cells and the glyph starts in the first. The embedded
                // fonts have no CJK, so the glyph itself is the fallback box and its width proves nothing.
                let blue = ansi(4);
                let (x0, y0, x1, y1) = g.cells(0, (0, 2), (2, 3));
                for (x, y) in [(x0, y0), (x1 - 1, y0), (x0, y1 - 1), (x1 - 1, y1 - 1)] {
                    assert!(
                        is(&shot, x, y, blue),
                        "@{scale} 中 bg corner ({x}, {y}) = {}",
                        shot.pixel(x, y)
                    );
                }
                assert!(inked(&shot, g.cell(0, 0, 2), blue) > 0, "@{scale} 中 is not drawn");
                // The narrow letters after it start at column 2, one per cell.
                for col in [2, 3] {
                    assert!(
                        inked(&shot, g.cell(0, col, 2), bg) > 0,
                        "@{scale} letter in col {col} missing"
                    );
                }
                assert_eq!(inked(&shot, g.cell(0, 4, 2), bg), 0, "@{scale} col 4 should be blank");
                // Red text: its strongest pixel has the red's hue.
                let (x0, y0, x1, y1) = g.cells(0, (0, 3), (4, 4));
                let brightest = (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .map(|(x, y)| shot.pixel(x, y))
                    .max_by_key(|p| p.0[0])
                    .expect("pixels");
                let [r, gg, b] = brightest.0.map(f32::from);
                let [wr, wg, wb] = ansi(1).0.map(f32::from);
                assert!(r >= wr * 0.75, "@{scale} red text too dim: {brightest}");
                assert!(
                    (gg / r - wg / wr).abs() < 0.12 && (b / r - wb / wr).abs() < 0.12,
                    "@{scale} red text hue: {brightest}"
                );
            });
        },
    );
}

#[test]
fn ac_term_05_box_drawing_frames_join_across_rows_and_cells() {
    case(
        "ac_term_05_box_drawing_frames_join_across_rows_and_cells",
        Some("AC-TERM-05"),
        "term-grid",
        "probe",
        || {
            every_scale(|scale| {
                let mut g = Grid::open(scale, 6, 3, &[("\x1b[?25l┌──┐\r\n│  │\r\n└──┘", FOCUSED)]);
                let shot = g.driver.capture();
                let fg = rgb(theme::ZOOKEEPR_OLED.fg);
                let (w, h) = g.cell;
                // The left border: every device column lit in the middle row stays lit from the top corner's centre
                // to the bottom corner's centre, with no gap at the row joins.
                let (x0, _, x1, _) = g.cell(0, 0, 1);
                let mid = g.y(0, 1, h / 2.0);
                let lit: Vec<u32> = (x0..x1).filter(|&x| is(&shot, x, mid, fg)).collect();
                assert!(!lit.is_empty(), "@{scale} │ drew nothing");
                for &x in &lit {
                    for y in g.y(0, 0, h / 2.0 + 2.0)..g.y(0, 2, h / 2.0 - 2.0) {
                        assert!(
                            is(&shot, x, y, fg),
                            "@{scale} left border gap at ({x}, {y}) = {}",
                            shot.pixel(x, y)
                        );
                    }
                }
                // The top border: every device row lit mid-way stays lit between the corners' centres.
                let (_, y0, _, y1) = g.cell(0, 1, 0);
                let centre = g.x(2, 0.0);
                let rows: Vec<u32> = (y0..y1).filter(|&y| is(&shot, centre, y, fg)).collect();
                assert!(!rows.is_empty(), "@{scale} ─ drew nothing");
                for &y in &rows {
                    for x in g.x(0, w / 2.0 + 2.0)..g.x(3, w / 2.0 - 2.0) {
                        assert!(
                            is(&shot, x, y, fg),
                            "@{scale} top border gap at ({x}, {y}) = {}",
                            shot.pixel(x, y)
                        );
                    }
                }
            });
        },
    );
}

/// Ink bounding box `(x0, y0, x1, y1)` (exclusive ends) of `rect`; `None` without ink.
fn ink_box(shot: &Shot, (x0, y0, x1, y1): (u32, u32, u32, u32), bg: Rgb) -> Option<(u32, u32, u32, u32)> {
    let inked: Vec<(u32, u32)> = (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| !is(shot, x, y, bg))
        .collect();
    Some((
        inked.iter().map(|p| p.0).min()?,
        inked.iter().map(|p| p.1).min()?,
        inked.iter().map(|p| p.0).max()? + 1,
        inked.iter().map(|p| p.1).max()? + 1,
    ))
}

/// Claude Code's spinner frames and marks, which no embedded font has (D28 sprites): each is a mark centred in
/// its cell, about as tall as the cell is wide and inked at its centre. The missing-glyph box it replaces is a
/// tall hollow outline.
#[test]
fn term_agent_marks_are_sprites_not_missing_glyph_boxes() {
    case(
        "term_agent_marks_are_sprites_not_missing_glyph_boxes",
        None,
        "term-grid",
        "probe",
        || {
            every_scale(|scale| {
                let marks = "✢✳✶✻✽⏵";
                let mut g = Grid::open(scale, 8, 1, &[(&format!("\x1b[?25l{marks}⎿"), FOCUSED)]);
                let shot = g.driver.capture();
                let bg = rgb(theme::BG);
                let (w, h) = g.cell;
                let (wd, cy) = (w * scale, g.y(0, 0, h / 2.0));
                for (col, c) in marks.chars().enumerate() {
                    let cell = g.cell(0, col, 0);
                    let (x0, y0, x1, y1) =
                        ink_box(&shot, cell, bg).unwrap_or_else(|| panic!("@{scale} {c} drew nothing"));
                    let cx = g.x(col, w / 2.0);
                    assert!(
                        (x0 + x1).abs_diff(2 * cx) <= 3 && (y0 + y1).abs_diff(2 * cy) <= 3,
                        "@{scale} {c} ink {:?} is not centred on ({cx}, {cy})",
                        (x0, y0, x1, y1)
                    );
                    assert!(
                        (y1 - y0) as f32 <= wd + 2.0,
                        "@{scale} {c} is {} px tall in a {wd} px cell",
                        y1 - y0
                    );
                    assert!(
                        inked(&shot, (cx - 1, cy - 1, cx + 2, cy + 2), bg) > 0,
                        "@{scale} {c} has no ink at its centre"
                    );
                }
                // ⎿ is a └ joining the row above and the next cell: ink at its top centre and right middle edge.
                let col = marks.chars().count();
                let (_, y0, x1, _) = g.cell(0, col, 0);
                let cx = g.x(col, w / 2.0);
                assert!(
                    inked(&shot, (cx - 1, y0, cx + 2, y0 + 1), bg) > 0,
                    "@{scale} ⎿ has no top arm"
                );
                assert!(
                    inked(&shot, (x1 - 1, cy - 1, x1, cy + 2), bg) > 0,
                    "@{scale} ⎿ has no right arm"
                );
            });
        },
    );
}

#[test]
fn ac_term_07_full_block_fill_has_no_seams_at_fractional_scales() {
    case(
        "ac_term_07_full_block_fill_has_no_seams_at_fractional_scales",
        Some("AC-TERM-07"),
        "term-grid",
        "probe",
        || {
            let (cols, rows) = (10usize, 4usize);
            let blocks = format!("\x1b[?25l{}", vec!["█".repeat(cols); rows].join("\r\n"));
            let blues = format!(
                "\x1b[?25l{}",
                vec![format!("\x1b[44m{}\x1b[0m", " ".repeat(cols)); rows].join("\r\n")
            );
            for scale in [1.25, 1.5] {
                let mut g = Grid::open(
                    scale,
                    cols as u16,
                    rows as u16,
                    &[(&blocks, FOCUSED), (&blues, FOCUSED)],
                );
                let shot = g.driver.capture();
                assert_fill(
                    &shot,
                    g.cells(0, (0, 0), (cols, rows)),
                    rgb(theme::ZOOKEEPR_OLED.fg),
                    "█ fill",
                );
                assert_fill(&shot, g.cells(1, (0, 0), (cols, rows)), ansi(4), "SGR 44 fill");
            }
        },
    );
}

const UNFOCUSED: GridView = GridView {
    focused: false,
    scroll: None,
    held: false,
    cut: gpui::px(0.0),
};

#[test]
fn term_grid_cursor_styles_block_bar_underline_and_hollow() {
    case(
        "term_grid_cursor_styles_block_bar_underline_and_hollow",
        None,
        "term-grid",
        "probe",
        || {
            // DECSCUSR 2 steady block, 6 bar, 4 underline; the cursor ends after the text unless the text moves it.
            let panes = [
                ("\x1b[2 qab", FOCUSED),
                ("\x1b[2 qab\x1b[D", FOCUSED),
                ("\x1b[6 qab", FOCUSED),
                ("\x1b[4 qab", FOCUSED),
                ("\x1b[2 qab", UNFOCUSED),
                ("\x1b[2 q中\x1b[2D", FOCUSED),
            ];
            every_scale(|scale| {
                let mut g = Grid::open(scale, 6, 1, &panes);
                let shot = g.driver.capture();
                let (fg, bg) = (rgb(theme::ZOOKEEPR_OLED.cursor), rgb(theme::BG));
                let (w, h) = g.cell;
                let thick = grid_paint::CURSOR_THICKNESS;

                // Steady block on a blank cell: the whole cell, nothing past it.
                assert_fill(&shot, g.cell(0, 2, 0), fg, "block");
                assert_fill(&shot, g.cell(0, 3, 0), bg, "after block");

                // Block over a letter: the cell is filled and the letter shows in the background colour.
                let (x0, y0, x1, y1) = g.cell(1, 1, 0);
                assert!(
                    is(&shot, x0, y0, fg) && is(&shot, x1 - 1, y1 - 1, fg),
                    "@{scale} block over b corners"
                );
                assert!(
                    inked(&shot, (x0, y0, x1, y1), fg) > 0,
                    "@{scale} the letter under the block is not drawn"
                );

                // Bar: the left edge only.
                let (x0, y0, x1, y1) = g.cell(2, 2, 0);
                let edge = g.x(2, thick);
                assert_fill(&shot, (x0, y0, edge, y1), fg, "bar");
                assert_fill(&shot, (edge, y0, x1, y1), bg, "right of bar");

                // Underline: the bottom edge only.
                let (x0, y0, x1, y1) = g.cell(3, 2, 0);
                let edge = g.y(3, 0, h - thick);
                assert_fill(&shot, (x0, edge, x1, y1), fg, "underline");
                assert_fill(&shot, (x0, y0, x1, edge), bg, "above underline");

                // Unfocused: a hollow outline.
                let (x0, y0, x1, y1) = g.cell(4, 2, 0);
                let (cx, cy) = (g.x(2, w / 2.0), g.y(4, 0, h / 2.0));
                assert!(
                    is(&shot, cx, y0, fg),
                    "@{scale} hollow top edge = {}",
                    shot.pixel(cx, y0)
                );
                assert!(
                    is(&shot, x0, cy, fg) && is(&shot, x1 - 1, cy, fg),
                    "@{scale} hollow side edges"
                );
                assert!(is(&shot, cx, y1 - 1, fg), "@{scale} hollow bottom edge");
                assert!(is(&shot, cx, cy, bg), "@{scale} hollow centre is filled");

                // On a wide character the block spans both cells.
                let (x0, y0, x1, y1) = g.cells(5, (0, 0), (2, 1));
                for (x, y) in [(x0, y0), (x1 - 1, y0), (x0, y1 - 1), (x1 - 1, y1 - 1)] {
                    assert!(
                        is(&shot, x, y, fg),
                        "@{scale} wide block corner ({x}, {y}) = {}",
                        shot.pixel(x, y)
                    );
                }
            });
        },
    );
}

#[test]
fn ac_term_03_the_cursor_does_not_blink() {
    case(
        "ac_term_03_the_cursor_does_not_blink",
        Some("AC-TERM-03"),
        "term-grid",
        "interact",
        || {
            // The program asks for a blinking block (DECSCUSR 1).
            let mut g = Grid::open(1.0, 6, 1, &[("\x1b[1 qab", FOCUSED)]);
            let first = g.driver.capture();
            assert!(!g.driver.advance_to_next_timer(), "a timer is armed");
            g.driver.advance(Duration::from_secs(1));
            let second = g.driver.capture();
            assert_fill(
                &second,
                g.cell(0, 2, 0),
                rgb(theme::ZOOKEEPR_OLED.cursor),
                "cursor after 1 s",
            );
            assert!(first.pixels() == second.pixels(), "renders 1 s apart differ");
        },
    );
}

#[test]
fn ac_term_04_the_scroll_thumb_shows_only_while_scrolled_back() {
    case(
        "ac_term_04_the_scroll_thumb_shows_only_while_scrolled_back",
        Some("AC-TERM-04"),
        "term-grid",
        "probe",
        || {
            let rows = 6usize;
            let back = Scrollback {
                total: 60,
                offset: 0,
                len: rows as u64,
            };
            let live = Scrollback {
                offset: 60 - rows as u64,
                ..back
            };
            let panes = [
                (
                    "\x1b[?25l",
                    GridView {
                        scroll: Some(back),
                        ..FOCUSED
                    },
                ),
                (
                    "\x1b[?25l",
                    GridView {
                        scroll: Some(live),
                        ..FOCUSED
                    },
                ),
            ];
            every_scale(|scale| {
                let mut g = Grid::open(scale, 8, rows as u16, &panes);
                let shot = g.driver.capture();
                let (thumb, bg) = (rgb(theme::SCROLL_THUMB), rgb(theme::BG));
                let right = g.snap(g.pane.0);
                let left = g.snap(g.pane.0 - grid_paint::SCROLL_THUMB_WIDTH);
                // At the top of the scrollback: `scroll_thumb_width` wide, flush with the right edge, from the grid's
                // top; 6 of 60 rows is under the one-cell minimum, so it is one cell tall.
                let (top, cell_bottom) = (g.y(0, 0, 0.0), g.y(0, 1, 0.0));
                assert_fill(&shot, (left, top, right, cell_bottom), thumb, "thumb");
                assert!(is(&shot, left - 1, top + 1, bg), "@{scale} thumb wider than the spec");
                assert!(
                    is(&shot, right - 1, cell_bottom + 1, bg),
                    "@{scale} thumb longer than a cell"
                );
                assert!(
                    is(&shot, right - 1, top - 1, bg),
                    "@{scale} thumb starts above the grid"
                );
                // At the bottom (the live screen): no thumb.
                let lane = (left, g.y(1, 0, 0.0), right, g.y(1, rows, 0.0));
                assert_eq!(inked(&shot, lane, bg), 0, "@{scale} thumb on the live screen");
            });
        },
    );
}
