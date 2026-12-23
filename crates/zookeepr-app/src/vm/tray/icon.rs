//! The tray icon's pixels: the Huddle mark in the white or black variant ([`variant_for`], AC-TRAY-10), a dev build's
//! cut out of a solid tile (AC-TRAY-27), and the dot of an agent that needs the user (AC-TRAY-29). 16 px is the
//! hand-drawn grid (AC-TRAY-05); larger sizes are the shipped rasters of the full mark (AC-TRAY-06).

use crate::vm::dev_mark::DevMark;

/// The hand-drawn 16 px Huddle tray mark (`metrics.logo.tray_16`, D28a).
pub const TRAY_16_SVG: &str = include_str!("../../../../../docs/mockups/logo/zookeepr-tray-16.svg");
/// `metrics.logo.hand_drawn_size`.
pub const ICON_SIZE: usize = 16;

/// The opaque cells of a 16 px mark, row-major.
pub type Grid = [[bool; ICON_SIZE]; ICON_SIZE];

/// `metrics.logo.tray_variants`: white for dark taskbars, black for light ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    White,
    Black,
}

impl Variant {
    fn rgb(self) -> u8 {
        match self {
            Variant::White => 0xff,
            Variant::Black => 0x00,
        }
    }
}

/// The Windows tray variant from `HKCU\…\Themes\Personalize\SystemUsesLightTheme` (AC-TRAY-10): black on a light
/// taskbar, white on a dark one; an absent value is the default dark taskbar.
pub fn variant_for(system_uses_light_theme: Option<u32>) -> Variant {
    match system_uses_light_theme {
        Some(v) if v != 0 => Variant::Black,
        _ => Variant::White,
    }
}

/// The opaque cells of a hand-drawn pixel SVG: every `<rect x y width height/>` in a 16×16 view box is a block of
/// opaque pixels (AC-TRAY-08). Anything that is not such a grid is an error, never a guess.
pub fn parse_grid(svg: &str) -> Result<Grid, String> {
    if !svg.contains("viewBox=\"0 0 16 16\"") {
        return Err("not a 16x16 view box".into());
    }
    let mut grid = [[false; ICON_SIZE]; ICON_SIZE];
    for rect in svg.split("<rect").skip(1) {
        let attr = |name: &str| -> Result<usize, String> {
            let key = format!(" {name}=\"");
            let start = rect.find(&key).ok_or_else(|| format!("rect without {name}"))? + key.len();
            let len = rect[start..].find('"').ok_or_else(|| format!("unterminated {name}"))?;
            rect[start..start + len]
                .parse()
                .map_err(|_| format!("{name} is not a whole pixel"))
        };
        let (x, y, w, h) = (attr("x")?, attr("y")?, attr("width")?, attr("height")?);
        let fits = |at: usize, len: usize| at.checked_add(len).is_some_and(|end| end <= ICON_SIZE);
        if !fits(x, w) || !fits(y, h) {
            return Err(format!("rect {x},{y} {w}x{h} leaves the 16 px grid"));
        }
        for row in &mut grid[y..y + h] {
            for cell in &mut row[x..x + w] {
                *cell = true;
            }
        }
    }
    Ok(grid)
}

/// The shipped rasters of the mark in white, one strip of [`SIZES`] left to right; only their alpha is read.
const STRIP: &[u8] = include_bytes!("../../../../../assets/icons/tray-dark.png");
/// `metrics.logo.tray_sizes`.
const SIZES: [usize; 4] = [ICON_SIZE, 20, 24, 32];
/// `metrics.tray.attention_dot` and `attention_dot_gap`: the dot's diameter and the clear ring around it, in 16ths of
/// the icon.
const DOT: f32 = 5.0;
const DOT_GAP: f32 = 1.0;

/// A square one-colour icon: the opacity of each pixel, row-major.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raster {
    pub side: usize,
    alpha: Vec<u8>,
}

/// The shipped size for an icon shown `wanted` px wide: that or the next larger one, which the system then shrinks; the
/// largest beyond it.
fn shipped(wanted: usize) -> usize {
    SIZES.into_iter().find(|&s| s >= wanted).unwrap_or(SIZES[3])
}

/// The mark alone, `side` (one of [`SIZES`]) px wide.
fn huddle(side: usize) -> Result<Vec<u8>, String> {
    if side == ICON_SIZE {
        let grid = parse_grid(TRAY_16_SVG)?;
        return Ok(grid.iter().flatten().map(|&on| if on { 0xff } else { 0 }).collect());
    }
    let left: usize = SIZES.into_iter().take_while(|&s| s < side).sum();
    let strip = image::load_from_memory_with_format(STRIP, image::ImageFormat::Png)
        .map_err(|e| format!("the tray icon strip: {e}"))?
        .into_rgba8();
    Ok(strip
        .rows()
        .take(side)
        .flat_map(|row| row.skip(left).take(side).map(|pixel| pixel.0[3]))
        .collect())
}

/// The tray icon for a place `wanted` px wide. A dev build's is the mark's negative: a solid tile with cut corners and
/// the mark cut out, told apart at 16 px in either variant. While an agent needs the user (`attention`) a dot stands in
/// the top left corner, the one the mark leaves free, set off by a clear ring.
pub fn raster(mark: DevMark, attention: bool, wanted: usize) -> Result<Raster, String> {
    let side = shipped(wanted);
    let mut alpha = huddle(side)?;
    let cell = side as f32 / ICON_SIZE as f32;
    // A whole number of pixels, so that it is round.
    let radius = (DOT * cell).round() / 2.0;
    for (at, a) in alpha.iter_mut().enumerate() {
        let (x, y) = ((at % side) as f32 + 0.5, (at / side) as f32 + 0.5);
        if mark.0 {
            let edge = |v: f32| v < cell || v > side as f32 - cell;
            *a = if edge(x) && edge(y) { 0 } else { 0xff - *a };
        }
        if attention {
            let from_dot = (x - radius).hypot(y - radius);
            if from_dot <= radius {
                *a = 0xff;
            } else if from_dot <= radius + DOT_GAP * cell {
                *a = 0;
            }
        }
    }
    Ok(Raster { side, alpha })
}

impl Raster {
    fn pixels(&self, pixel: impl Fn(u8) -> [u8; 4]) -> Vec<u8> {
        let shown = |&a: &u8| if a == 0 { [0; 4] } else { pixel(a) };
        self.alpha.iter().flat_map(shown).collect()
    }

    /// ARGB32 in network byte order (`A R G B` per pixel), the StatusNotifierItem `IconPixmap`.
    pub fn argb(&self, variant: Variant) -> Vec<u8> {
        let c = variant.rgb();
        self.pixels(|a| [a, c, c, c])
    }

    /// BGRA rows top to bottom, not premultiplied: the 32-bit colour bitmap `CreateIconIndirect` takes.
    pub fn bgra(&self, variant: Variant) -> Vec<u8> {
        let c = variant.rgb();
        self.pixels(|a| [c, c, c, a])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> toml::Table {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        toml::from_str(&std::fs::read_to_string(path).expect("ui-spec")).expect("toml")
    }

    /// `#` opaque, `.` clear, `+` in between.
    fn drawn(raster: &Raster) -> Vec<String> {
        let pixel = |a: &u8| match a {
            0 => '.',
            0xff => '#',
            _ => '+',
        };
        raster
            .alpha
            .chunks(raster.side)
            .map(|row| row.iter().map(pixel).collect())
            .collect()
    }

    /// AC-TRAY-06: the shipped sizes are taken as they are, one in between as the next larger; 16 px from the grid.
    #[test]
    fn ac_tray_06_every_size_has_its_raster() {
        let logo = spec()["metrics"]["logo"].clone();
        let sizes: Vec<usize> = logo["tray_sizes"]
            .as_array()
            .expect("tray_sizes")
            .iter()
            .map(|s| s.as_integer().expect("size") as usize)
            .collect();
        assert_eq!(SIZES.to_vec(), sizes);
        let taken = [0, 16, 17, 20, 21, 24, 28, 32, 33, 48].map(|wanted| {
            let raster = raster(DevMark(false), false, wanted).expect("raster");
            assert_eq!(raster.alpha.len(), raster.side * raster.side);
            raster.side
        });
        assert_eq!(taken, [16, 16, 20, 20, 24, 24, 32, 32, 32, 32]);
        // Each larger one is its own slice of the strip.
        let strip = image::load_from_memory(STRIP).expect("strip").into_rgba8();
        for (side, left) in [(20, 16), (24, 36), (32, 60)] {
            let slice = image::imageops::crop_imm(&strip, left, 0, side, side).to_image();
            let want: Vec<u8> = slice.pixels().map(|p| p.0[3]).collect();
            let icon = raster(DevMark(false), false, side as usize).expect("raster");
            assert!(icon.alpha == want, "{side}");
        }
    }

    /// AC-TRAY-29: the dot of `metrics.tray` in the corner the mark leaves free, with a clear ring, on both icons.
    #[test]
    fn ac_tray_29_attention_adds_a_dot_in_the_free_corner() {
        let tray = spec()["metrics"]["tray"].clone();
        assert_eq!(tray["attention_dot"].as_integer(), Some(DOT as i64));
        assert_eq!(tray["attention_dot_gap"].as_integer(), Some(DOT_GAP as i64));
        let icon = drawn(&raster(DevMark(false), true, 16).expect("icon"));
        assert_eq!(
            icon[..7],
            [
                ".###.......#.#..",
                "#####......#.#..",
                "#####....#######",
                "#####.....#####.",
                ".###.......###..",
                "....####...###..",
                ".##.###.##.###..",
            ]
        );
        assert_eq!(icon[7..], drawn(&raster(DevMark(false), false, 16).expect("icon"))[7..]);
        let dev = drawn(&raster(DevMark(true), true, 16).expect("icon"));
        assert_eq!(
            dev[..7],
            [
                ".###.######.#.#.",
                "#####.#####.#.##",
                "#####.###.......",
                "#####.####.....#",
                ".###.######...##",
                "#.......###...##",
                "#..#...#..#...##",
            ]
        );
        // The dot and its ring grow with the icon.
        for (side, dot, ring) in [(20, 6, 1), (24, 8, 1), (32, 10, 2)] {
            let icon = raster(DevMark(true), true, side).expect("icon");
            let row = &drawn(&icon)[dot / 2];
            let want = format!("{}{}#", "#".repeat(dot), ".".repeat(ring));
            assert!(row.starts_with(&want), "{side}: {row}");
        }
    }

    /// AC-TRAY-10.
    #[test]
    fn ac_tray_10_variant_follows_the_taskbar() {
        assert_eq!(variant_for(Some(1)), Variant::Black);
        assert_eq!(variant_for(Some(7)), Variant::Black);
        assert_eq!(variant_for(Some(0)), Variant::White);
        assert_eq!(variant_for(None), Variant::White);
    }

    /// AC-TRAY-05: the tray icon is the hand-drawn 16 px Huddle grid, every `rect` cell opaque, everything else
    /// transparent, in the variant's single colour.
    #[test]
    fn ac_tray_05_icon_from_the_hand_drawn_svg() {
        let grid = parse_grid(TRAY_16_SVG).expect("tray_16 parses");
        let spec_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(spec_path).expect("spec")).expect("toml");
        let tray_16 = spec["metrics"]["logo"]["tray_16"].as_str().expect("tray_16");
        let from_disk = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(tray_16),
        )
        .expect("svg");
        assert_eq!(TRAY_16_SVG, from_disk);
        // Spot cells of the first rows: `x=11 y=0`, `x=13 y=0`, `x=9..16 y=2`.
        assert!(grid[0][11] && grid[0][13] && !grid[0][12] && !grid[0][0]);
        assert!((9..16).all(|x| grid[2][x]) && !grid[2][8]);
        let opaque = grid.iter().flatten().filter(|&&on| on).count();
        assert!(opaque > 0 && opaque < 256);
        let icon = raster(DevMark(false), false, 16).expect("icon");
        let white = icon.argb(Variant::White);
        assert_eq!(white.len(), 16 * 16 * 4);
        assert_eq!(&white[11 * 4..12 * 4], [0xff, 0xff, 0xff, 0xff]);
        assert_eq!(&white[12 * 4..13 * 4], [0, 0, 0, 0]);
        let black = icon.argb(Variant::Black);
        assert_eq!(&black[11 * 4..12 * 4], [0xff, 0, 0, 0]);
        let bgra_white = icon.bgra(Variant::White);
        assert_eq!(&bgra_white[11 * 4..12 * 4], [0xff, 0xff, 0xff, 0xff]);
        assert_eq!(&bgra_white[12 * 4..13 * 4], [0, 0, 0, 0]);
        assert_eq!(&icon.bgra(Variant::Black)[11 * 4..12 * 4], [0, 0, 0, 0xff]);
        // Opaque counts match the grid, per pixel.
        let alpha_on = white.chunks(4).filter(|p| p[0] == 0xff).count();
        assert_eq!(alpha_on, opaque);
    }

    /// AC-TRAY-27: the dev icon is the mark cut out of a solid tile with cut corners, in either variant.
    #[test]
    fn ac_tray_27_dev_icon_is_the_negative_of_the_mark() {
        let grid = parse_grid(TRAY_16_SVG).expect("tray_16");
        for (side, cell) in [(16, 1), (24, 1), (32, 2)] {
            let normal = raster(DevMark(false), false, side).expect("icon");
            let dev = raster(DevMark(true), false, side).expect("icon");
            for y in 0..side {
                for x in 0..side {
                    let edge = |v: usize| v < cell || v >= side - cell;
                    let want = if edge(x) && edge(y) {
                        0
                    } else {
                        255 - normal.alpha[y * side + x]
                    };
                    assert_eq!(dev.alpha[y * side + x], want, "{side}: {x},{y}");
                    if side == 16 {
                        assert_eq!(normal.alpha[y * side + x] == 255, grid[y][x], "{x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn parse_grid_rejects_what_is_not_a_pixel_grid() {
        let svg = |body: &str| format!("<svg viewBox=\"0 0 16 16\">{body}</svg>");
        let one = parse_grid(&svg("<rect x=\"15\" y=\"15\" width=\"1\" height=\"1\"/>")).expect("corner");
        assert!(one[15][15]);
        assert_eq!(one.iter().flatten().filter(|&&c| c).count(), 1);
        let block = parse_grid(&svg("<rect x=\"1\" y=\"2\" width=\"2\" height=\"3\"/>")).expect("block");
        let cells: Vec<(usize, usize)> = (0..16)
            .flat_map(|y| (0..16).map(move |x| (y, x)))
            .filter(|&(y, x)| block[y][x])
            .collect();
        assert_eq!(cells, [(2, 1), (2, 2), (3, 1), (3, 2), (4, 1), (4, 2)]);
        assert!(parse_grid("<svg viewBox=\"0 0 24 24\"></svg>").is_err());
        assert!(parse_grid(&svg("<rect x=\"15\" y=\"0\" width=\"2\" height=\"1\"/>")).is_err());
        assert!(parse_grid(&svg("<rect x=\"0\" y=\"15\" width=\"1\" height=\"2\"/>")).is_err());
        assert!(parse_grid(&svg("<rect x=\"0.5\" y=\"0\" width=\"1\" height=\"1\"/>")).is_err());
        let huge = format!("<rect x=\"1\" y=\"0\" width=\"{}\" height=\"1\"/>", usize::MAX);
        assert!(parse_grid(&svg(&huge)).is_err());
        assert!(parse_grid(&svg("<rect y=\"0\" width=\"1\" height=\"1\"/>")).is_err());
        assert!(parse_grid(&svg("<rect x=\"0 y=0 width=1 height=1/>")).is_err());
        assert_eq!(parse_grid(&svg("")).expect("empty"), [[false; 16]; 16]);
    }
}

#[cfg(test)]
#[path = "assets_tests.rs"]
mod assets_tests;
