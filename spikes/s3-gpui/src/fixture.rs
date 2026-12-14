//! The real M0.B9 font fixture (`crates/zookeepr-testkit/fixtures/fonts/`, `s-font-fixture`) with the
//! fonts in `assets/fonts/`, both read at runtime and never modified.
//!
//! - `font-fixture.vt` is replayed into an 80x25 cell grid by a tiny VT subset (CUP, ED 2, SGR
//!   0/1/3/30-37/40-47/38;2/48;2, DECTCEM), the only sequences the stream uses.
//! - The grid is painted terminal-style: every cell is shaped on its own at its cell origin (so no
//!   ligature can form, D23), icons (`icon-fit`) are scaled into 1 cell when tight and 2 when spaced,
//!   and box/block/braille/powerline (`sprite`) are drawn by the app from quads and paths (D28).
//! - Cell width and line height are snapped to whole device pixels: `round(advance x scale)` and
//!   `round(13 px x 1.15 x scale)`.
//! - The manifest's `[[glyph]]`/`[[text]]` cell positions, render kinds and widths are checked
//!   against the replayed grid.

use std::{borrow::Cow, cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use gpui::{
    App, Bounds, Context, Corners, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, IntoElement, ParentElement as _,
    PathBuilder, Pixels, Render, SharedString, Styled as _, TextAlign, TextRun, Window, canvas, div, fill,
    point, px, rgb, size,
};
use serde::Deserialize;

pub const FONT_PX: f32 = 13.0;
pub const LINE_HEIGHT: f32 = 1.15;
pub const MONO: &str = "JetBrains Mono";
pub const ICONS: &str = "Symbols Nerd Font Mono";
pub const UI: &str = "Geist";
const DEFAULT_FG: u32 = 0xd4d4d4;
/// xterm-style ANSI 0-7.
const ANSI: [u32; 8] = [0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5];

pub fn repo_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(relative)
}

pub fn fixture_dir() -> PathBuf {
    repo_path("crates/zookeepr-testkit/fixtures/fonts")
}

#[derive(Deserialize)]
pub struct Manifest {
    pub vt: String,
    pub grid: GridSpec,
    pub scale: Vec<ScaleSpec>,
    pub font: Vec<FontSpec>,
    pub surface: Vec<Surface>,
    pub glyph: Vec<GlyphSpec>,
    pub text: Vec<TextSpec>,
}

#[derive(Deserialize)]
pub struct GridSpec {
    pub cols: usize,
    pub rows: usize,
    pub window_px: [f32; 2],
}

#[derive(Deserialize, Clone, Copy)]
pub struct ScaleSpec {
    pub percent: u32,
    pub scale: f32,
    pub mono_cell_w_px: f32,
    pub line_h_px: f32,
}

#[derive(Deserialize)]
pub struct FontSpec {
    pub file: String,
}

#[derive(Deserialize, Clone)]
pub struct Surface {
    pub id: String,
    pub size_px: Option<f32>,
    #[serde(default)]
    pub sizes_px: Vec<f32>,
    #[serde(default)]
    pub weights: Vec<f32>,
    #[serde(default)]
    pub codepoints: Vec<u32>,
    pub text: Option<String>,
    #[serde(default)]
    pub styles: Vec<String>,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Deserialize)]
pub struct GlyphSpec {
    pub id: String,
    pub cp: u32,
    pub render: String,
    pub row: usize,
    pub col: usize,
    pub cells: usize,
}

#[derive(Deserialize)]
pub struct TextSpec {
    pub id: String,
    pub row: usize,
    pub col: usize,
    pub text: String,
    pub cells: usize,
}

pub fn load_manifest() -> Manifest {
    let text = std::fs::read_to_string(fixture_dir().join("manifest.toml")).expect("read manifest.toml");
    toml::from_str(&text).expect("parse manifest.toml")
}

/// The manifest's embedded fonts (`assets/fonts/`).
pub fn asset_fonts(manifest: &Manifest) -> Vec<Cow<'static, [u8]>> {
    manifest
        .font
        .iter()
        .map(|font| Cow::Owned(std::fs::read(repo_path(&font.file)).expect("read asset font")))
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', fg: None, bg: None, bold: false, italic: false }
    }
}

pub type Grid = Vec<Vec<Cell>>;

pub fn load_grid(manifest: &Manifest) -> Grid {
    let stream = std::fs::read_to_string(fixture_dir().join(&manifest.vt)).expect("read fixture vt");
    parse_vt(&stream, manifest.grid.cols, manifest.grid.rows)
}

/// Replays the VT subset the fixture stream uses. Every codepoint advances one column (the
/// fixture's `vt_width` is 1 for all of them).
pub fn parse_vt(stream: &str, cols: usize, rows: usize) -> Grid {
    let mut grid = vec![vec![Cell::default(); cols]; rows];
    let (mut row, mut col) = (0usize, 0usize);
    let mut pen = Cell::default();
    let mut chars = stream.chars();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.next() != Some('[') {
                continue;
            }
            let mut params = String::new();
            let mut action = '\0';
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    action = c;
                    break;
                }
                params.push(c);
            }
            let nums: Vec<u32> = params
                .trim_start_matches('?')
                .split(';')
                .map(|p| p.parse().unwrap_or(0))
                .collect();
            match action {
                'H' => {
                    row = nums.first().copied().unwrap_or(1).max(1) as usize - 1;
                    col = nums.get(1).copied().unwrap_or(1).max(1) as usize - 1;
                }
                'J' if nums.first() == Some(&2) => grid = vec![vec![Cell::default(); cols]; rows],
                'm' => sgr(&mut pen, &nums),
                _ => {}
            }
            continue;
        }
        if ch < ' ' {
            continue;
        }
        if row < rows && col < cols {
            grid[row][col] = Cell { ch, ..pen };
        }
        col += 1;
    }
    grid
}

fn sgr(pen: &mut Cell, nums: &[u32]) {
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => *pen = Cell::default(),
            1 => pen.bold = true,
            3 => pen.italic = true,
            n @ 30..=37 => pen.fg = Some(ANSI[(n - 30) as usize]),
            n @ 40..=47 => pen.bg = Some(ANSI[(n - 40) as usize]),
            39 => pen.fg = None,
            49 => pen.bg = None,
            n @ (38 | 48) if nums.get(i + 1) == Some(&2) && i + 4 < nums.len() => {
                let color = (nums[i + 2] << 16) | (nums[i + 3] << 8) | nums[i + 4];
                if n == 38 {
                    pen.fg = Some(color);
                } else {
                    pen.bg = Some(color);
                }
                i += 4;
            }
            _ => {}
        }
        i += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Icon,
    Sprite,
}

pub fn kind(ch: char) -> Kind {
    match ch as u32 {
        0x2500..=0x259F | 0x2800..=0x28FF | 0xE0B0..=0xE0B3 => Kind::Sprite,
        0xE000..=0xF8FF | 0xF0000..=0xFFFFD => Kind::Icon,
        _ => Kind::Text,
    }
}

/// Cells a glyph occupies: icons take 2 when the next cell is blank (spaced), else 1 (tight);
/// sprites and text take 1.
pub fn cells(row: &[Cell], col: usize) -> usize {
    match kind(row[col].ch) {
        Kind::Icon if row.get(col + 1).is_some_and(|next| next.ch == ' ') => 2,
        _ => 1,
    }
}

/// Mismatches between the manifest's `[[glyph]]`/`[[text]]` tables and the replayed grid.
pub fn check_manifest(manifest: &Manifest, grid: &Grid) -> Vec<String> {
    let mut errors = Vec::new();
    for glyph in &manifest.glyph {
        let row = &grid[glyph.row - 1];
        let cell = row[glyph.col - 1];
        let expected_kind = match glyph.render.as_str() {
            "icon-fit" => Kind::Icon,
            "sprite" => Kind::Sprite,
            other => {
                errors.push(format!("{}: unknown render {other}", glyph.id));
                continue;
            }
        };
        if cell.ch as u32 != glyph.cp {
            errors.push(format!("{}: cell holds U+{:04X}, want U+{:04X}", glyph.id, cell.ch as u32, glyph.cp));
        } else if kind(cell.ch) != expected_kind {
            errors.push(format!("{}: drawn as {:?}, manifest says {}", glyph.id, kind(cell.ch), glyph.render));
        } else if cells(row, glyph.col - 1) != glyph.cells {
            errors.push(format!("{}: {} cells, want {}", glyph.id, cells(row, glyph.col - 1), glyph.cells));
        }
    }
    for text in &manifest.text {
        let row = &grid[text.row - 1];
        let got: String = row[text.col - 1..text.col - 1 + text.cells].iter().map(|c| c.ch).collect();
        if got != text.text || got.chars().any(|c| kind(c) != Kind::Text) {
            errors.push(format!("{}: grid has {got:?}, want {:?}", text.id, text.text));
        }
    }
    errors
}

fn mono_font(bold: bool, italic: bool) -> Font {
    Font {
        weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
        ..gpui::font(MONO)
    }
}

/// GPUI's `CosmicTextSystem` refuses a face without an `m` glyph as a primary font
/// (`load_family`), so the symbols font can only be reached as a fallback of JetBrains Mono.
fn icon_font() -> Font {
    Font { fallbacks: Some(FontFallbacks::from_fonts(vec![ICONS.to_string()])), ..gpui::font(MONO) }
}

fn run(text: &str, font: Font, color: Hsla) -> TextRun {
    TextRun { len: text.len(), font, color, background_color: None, underline: None, strikethrough: None }
}

/// Grid geometry as painted, in logical px (device px = logical x scale).
#[derive(Clone, Copy, Debug, Default)]
pub struct GridMetrics {
    pub scale: f32,
    /// JetBrains Mono advance at 13 px as shaped (manifest: 0.6 em = 7.8 px).
    pub advance: f32,
    pub cell_w_dev: f32,
    pub line_h_dev: f32,
    /// Whether shaping `->` as one run substitutes glyphs (JetBrains Mono's `calt` ligature)
    /// compared with shaping `-` and `>` alone. The per-cell painter never shapes runs.
    pub arrow_run_ligated: bool,
}

/// One painted chrome text line: surface id, label, and its logical y band.
#[derive(Clone, Debug)]
pub struct ChromeBand {
    pub id: String,
    pub label: String,
    pub y0: f32,
    pub y1: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    Grid,
    Chrome,
    /// Grid on top, chrome surfaces below it (windowed runs at 100 %).
    Both,
}

pub struct FixtureView {
    pub grid: Rc<Grid>,
    pub surfaces: Rc<Vec<Surface>>,
    pub part: Part,
    /// Paint only icons (ink-containment check).
    pub icons_only: bool,
    pub metrics: Rc<RefCell<GridMetrics>>,
    pub bands: Rc<RefCell<Vec<ChromeBand>>>,
    pub paints: Rc<RefCell<u32>>,
}

impl FixtureView {
    pub fn new(manifest: &Manifest, grid: Grid, part: Part) -> Self {
        Self {
            grid: Rc::new(grid),
            surfaces: Rc::new(manifest.surface.clone()),
            part,
            icons_only: false,
            metrics: Rc::default(),
            bands: Rc::default(),
            paints: Rc::default(),
        }
    }
}

impl Render for FixtureView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (grid, surfaces, part, icons_only) =
            (self.grid.clone(), self.surfaces.clone(), self.part, self.icons_only);
        let (metrics, bands, paints) = (self.metrics.clone(), self.bands.clone(), self.paints.clone());
        div().size_full().bg(rgb(0x000000)).child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    let mut chrome_y = 0.0;
                    if part != Part::Chrome {
                        let m = paint_grid(&grid, bounds, icons_only, window, cx);
                        chrome_y = (m.line_h_dev / m.scale) * grid.len() as f32 + 24.0;
                        *metrics.borrow_mut() = m;
                    }
                    if part != Part::Grid {
                        *bands.borrow_mut() = paint_chrome(&surfaces, bounds, chrome_y, window, cx);
                    }
                    *paints.borrow_mut() += 1;
                },
            )
            .size_full(),
        )
    }
}

fn paint_grid(grid: &Grid, bounds: Bounds<Pixels>, icons_only: bool, window: &mut Window, cx: &mut App) -> GridMetrics {
    let s = window.scale_factor();
    let white: Hsla = rgb(0xffffff).into();
    let probe = window.text_system().shape_line("M".into(), px(FONT_PX), &[run("M", mono_font(false, false), white)], None);
    let advance = f32::from(probe.width);
    let glyph_ids = |text: &str, window: &mut Window| -> Vec<u32> {
        let line = window.text_system().shape_line(text.to_string().into(), px(FONT_PX), &[run(text, mono_font(false, false), white)], None);
        line.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.id.0)).collect()
    };
    let arrow_run = glyph_ids("->", window);
    let arrow_cells = [glyph_ids("-", window), glyph_ids(">", window)].concat();
    let metrics = GridMetrics {
        scale: s,
        advance,
        cell_w_dev: (advance * s).round(),
        line_h_dev: (FONT_PX * LINE_HEIGHT * s).round(),
        arrow_run_ligated: arrow_run != arrow_cells,
    };
    let (cw, lh) = (metrics.cell_w_dev / s, metrics.line_h_dev / s);
    for (r, row) in grid.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let origin = point(bounds.origin.x + px(c as f32 * cw), bounds.origin.y + px(r as f32 * lh));
            if let (Some(bg), false) = (cell.bg, icons_only) {
                window.paint_quad(fill(Bounds::new(origin, size(px(cw), px(lh))), Hsla::from(rgb(bg))));
            }
            if cell.ch == ' ' {
                continue;
            }
            let fg: Hsla = rgb(cell.fg.unwrap_or(DEFAULT_FG)).into();
            let text: SharedString = cell.ch.to_string().into();
            match kind(cell.ch) {
                Kind::Sprite if !icons_only => paint_sprite(cell.ch, origin, cw, lh, s, fg, window),
                Kind::Icon => {
                    // 1 em advance = font size; inset by one device px so antialiased ink stays
                    // inside the box, and start on a whole device pixel.
                    let box_w = cells(row, c) as f32 * cw;
                    let font_px = box_w.min(lh) - 1.0 / s;
                    let line = window.text_system().shape_line(text.clone(), px(font_px), &[run(&text, icon_font(), fg)], None);
                    let dx = ((box_w - f32::from(line.width)) / 2.0 * s).round() / s;
                    let _ = line.paint(point(origin.x + px(dx), origin.y), px(lh), TextAlign::Left, None, window, cx);
                }
                Kind::Text if !icons_only => {
                    let line = window.text_system().shape_line(text.clone(), px(FONT_PX), &[run(&text, mono_font(cell.bold, cell.italic), fg)], None);
                    let _ = line.paint(origin, px(lh), TextAlign::Left, None, window, cx);
                }
                _ => {}
            }
        }
    }
    metrics
}

/// Box, block, braille and powerline sprites, edge to edge in their cell. Positions and stroke
/// widths are snapped to device pixels.
fn paint_sprite(ch: char, origin: gpui::Point<Pixels>, cw: f32, lh: f32, s: f32, fg: Hsla, window: &mut Window) {
    let (x0, y0) = (f32::from(origin.x), f32::from(origin.y));
    let snap = |v: f32| (v * s).round() / s;
    let rect = |window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: Hsla| {
        window.paint_quad(fill(Bounds::new(point(px(x0 + x), px(y0 + y)), size(px(w), px(h))), color));
    };
    let t = s.round().max(1.0) / s; // light stroke: 1 logical px, whole device px
    let (cx, cy) = (snap(cw / 2.0 - t / 2.0), snap(lh / 2.0 - t / 2.0)); // stroke's top-left at the centre
    let code = ch as u32;
    match code {
        // Blocks.
        0x2580 => rect(window, 0.0, 0.0, cw, snap(lh / 2.0), fg),
        0x2584 => rect(window, 0.0, snap(lh / 2.0), cw, lh - snap(lh / 2.0), fg),
        0x2588 => rect(window, 0.0, 0.0, cw, lh, fg),
        0x258C => rect(window, 0.0, 0.0, snap(cw / 2.0), lh, fg),
        0x2590 => rect(window, snap(cw / 2.0), 0.0, cw - snap(cw / 2.0), lh, fg),
        0x2591..=0x2593 => rect(window, 0.0, 0.0, cw, lh, fg.opacity(0.25 * (code - 0x2590) as f32)),
        // Braille: 2 x 4 dots; bits 0-2 left column rows 0-2, 3-5 right column rows 0-2, 6/7 row 3.
        0x2800..=0x28FF => {
            let bits = code - 0x2800;
            let d = snap((cw / 2.0).min(lh / 4.0) * 0.5).max(1.0 / s);
            for (bit, (col, row)) in [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)].into_iter().enumerate() {
                if bits & (1 << bit) != 0 {
                    let x = snap(cw * (col as f32 * 2.0 + 1.0) / 4.0 - d / 2.0);
                    let y = snap(lh * (row as f32 * 2.0 + 1.0) / 8.0 - d / 2.0);
                    window.paint_quad(
                        fill(Bounds::new(point(px(x0 + x), px(y0 + y)), size(px(d), px(d))), fg)
                            .corner_radii(Corners::all(px(d / 2.0))),
                    );
                }
            }
        }
        // Powerline: triangles (hard) and chevrons (soft).
        0xE0B0..=0xE0B3 => {
            let right = code <= 0xE0B1;
            let (tip, base) = if right { (x0 + cw, x0) } else { (x0, x0 + cw) };
            let points = [point(px(base), px(y0)), point(px(tip), px(y0 + lh / 2.0)), point(px(base), px(y0 + lh))];
            let mut path = if code % 2 == 0 { PathBuilder::fill() } else { PathBuilder::stroke(px(t)) };
            path.add_polygon(&points, code % 2 == 0);
            if let Ok(path) = path.build() {
                window.paint_path(path, fg);
            }
        }
        // Rounded corners: a quarter curve joining the centre lines.
        0x256D..=0x2570 => {
            let (dx, dy): (f32, f32) = match code {
                0x256D => (1.0, 1.0),   // down and right
                0x256E => (-1.0, 1.0),  // down and left
                0x256F => (-1.0, -1.0), // up and left
                _ => (1.0, -1.0),       // up and right
            };
            let (mx, my) = (x0 + cx + t / 2.0, y0 + cy + t / 2.0);
            let r = (cw / 2.0).min(lh / 2.0);
            let hx = if dx > 0.0 { x0 + cw } else { x0 };
            let vy = if dy > 0.0 { y0 + lh } else { y0 };
            let mut path = PathBuilder::stroke(px(t));
            path.move_to(point(px(hx), px(my)));
            path.line_to(point(px(mx + dx * r), px(my)));
            path.curve_to(point(px(mx), px(my + dy * r)), point(px(mx), px(my)));
            path.line_to(point(px(mx), px(vy)));
            if let Ok(path) = path.build() {
                window.paint_path(path, fg);
            }
        }
        // Light lines: arms from the centre to the edges (up, down, left, right).
        0x2500..=0x253C if light_arms(code).is_some() => {
            let [up, down, left, right] = light_arms(code).unwrap();
            if left {
                rect(window, 0.0, cy, cx + t, t, fg);
            }
            if right {
                rect(window, cx, cy, cw - cx, t, fg);
            }
            if up {
                rect(window, cx, 0.0, t, cy + t, fg);
            }
            if down {
                rect(window, cx, cy, t, lh - cy, fg);
            }
        }
        // Double lines and corners: two strokes with a 1-stroke gap around the centre stroke.
        0x2550..=0x255D => {
            let (hx0, hx1, vy0, vy1) = (cx - t, cx + t, cy - t, cy + t);
            match code {
                0x2550 => {
                    rect(window, 0.0, vy0, cw, t, fg);
                    rect(window, 0.0, vy1, cw, t, fg);
                }
                0x2551 => {
                    rect(window, hx0, 0.0, t, lh, fg);
                    rect(window, hx1, 0.0, t, lh, fg);
                }
                _ => {
                    // ╔ down+right, ╗ down+left, ╚ up+right, ╝ up+left: outer and inner L.
                    let right = matches!(code, 0x2554 | 0x255A);
                    let down = matches!(code, 0x2554 | 0x2557);
                    let (outer_x, inner_x) = if right { (hx0, hx1) } else { (hx1, hx0) };
                    let (outer_y, inner_y) = if down { (vy0, vy1) } else { (vy1, vy0) };
                    for (x, y) in [(outer_x, outer_y), (inner_x, inner_y)] {
                        let (hx, hw) = if right { (x, cw - x) } else { (0.0, x + t) };
                        let (vy, vh) = if down { (y, lh - y) } else { (0.0, y + t) };
                        rect(window, hx, y, hw, t, fg);
                        rect(window, x, vy, t, vh, fg);
                    }
                }
            }
        }
        _ => {}
    }
}

/// `[up, down, left, right]` for the light box-drawing characters the fixture uses.
fn light_arms(code: u32) -> Option<[bool; 4]> {
    Some(match code {
        0x2500 => [false, false, true, true],
        0x2502 => [true, true, false, false],
        0x250C => [false, true, false, true],
        0x2510 => [false, true, true, false],
        0x2514 => [true, false, false, true],
        0x2518 => [true, false, true, false],
        0x251C => [true, true, false, true],
        0x2524 => [true, true, true, false],
        0x252C => [false, true, true, true],
        0x2534 => [true, false, true, true],
        0x253C => [true, true, true, true],
        _ => return None,
    })
}

/// Chrome surfaces (fixture rows 1, 7, 8) outside the grid, one line each.
fn paint_chrome(surfaces: &[Surface], bounds: Bounds<Pixels>, top: f32, window: &mut Window, cx: &mut App) -> Vec<ChromeBand> {
    let color: Hsla = rgb(0xe6e6e6).into();
    let (x0, mut y) = (f32::from(bounds.origin.x) + 8.0, f32::from(bounds.origin.y) + top);
    let mut bands = Vec::new();
    let mut paint_line = |window: &mut Window, id: &str, label: String, text: &str, font: Font, font_px: f32, y: &mut f32| {
        let line_h = (font_px * 1.5).ceil();
        let line = window.text_system().shape_line(text.to_string().into(), px(font_px), &[run(text, font, color)], None);
        let _ = line.paint(point(px(x0), px(*y)), px(line_h), TextAlign::Left, None, window, cx);
        bands.push(ChromeBand { id: id.into(), label, y0: *y, y1: *y + line_h });
        *y += line_h + 4.0;
    };
    for surface in surfaces {
        let features = FontFeatures(Arc::new(surface.features.iter().map(|f| (f.clone(), 1)).collect()));
        match surface.id.as_str() {
            "chrome-harness-icons" => {
                // Each icon in a chrome_icon_box_px box (1 em advance = the box).
                let font_px = surface.size_px.unwrap_or(14.0);
                let text: String = surface.codepoints.iter().filter_map(|&cp| char::from_u32(cp)).flat_map(|c| [c, ' ']).collect();
                paint_line(window, &surface.id, format!("{font_px}px"), text.trim_end(), icon_font(), font_px, &mut y);
            }
            "chrome-geist" => {
                for &font_px in &surface.sizes_px {
                    for &weight in &surface.weights {
                        let font = Font { weight: FontWeight(weight), features: features.clone(), ..gpui::font(UI) };
                        let text = surface.text.as_deref().unwrap_or_default();
                        paint_line(window, &surface.id, format!("{font_px}px/{weight}"), text, font, font_px, &mut y);
                    }
                }
            }
            "chrome-mono" => {
                for style in &surface.styles {
                    let font = mono_font(false, style == "italic");
                    let text = surface.text.as_deref().unwrap_or_default();
                    paint_line(window, &surface.id, style.clone(), text, font, surface.size_px.unwrap_or(12.0), &mut y);
                }
            }
            _ => {}
        }
    }
    bands
}
