//! Box-drawing, block, braille and powerline sprites (M1.U6, D28).
//!
//! Derived from herdr-app src/sprites.rs, Apache-2.0; modified (public geometry for the UI pixel tests, the
//! record glyph and the tests reorganised).
//!
//! These characters are drawn as shapes that fit their cell exactly, as Ghostty does. Font glyphs for them rarely
//! span the whole cell, so tables get gaps between rows and block art gets seams; the embedded fonts also lack
//! braille entirely (docs/spikes/fonts.md). Every edge snaps to device pixels.
//!
//! The marks agent UIs draw that no embedded font has (Claude Code's `✢ ✳ ✶ ✻ ✽` spinner and its `⎿` and `⏵`)
//! are sprites too, so they never fall back to the missing-glyph box.

use std::f32::consts::TAU;

use gpui::{Bounds, Hsla, PathBuilder, Pixels, Window, fill, point, px, size};

/// Per direction (up, right, down, left): 0 none, 1 light, 2 heavy, 3 double. `⎿` (Claude Code's result
/// connector) is drawn as `└`.
pub fn lines(c: char) -> Option<[u8; 4]> {
    const LIGHT_HEAVY: &str = "\
        0101 0202 1010 2020 0101 0202 1010 2020 0101 0202 1010 2020 \
        0110 0210 0120 0220 0011 0012 0021 0022 1100 1200 2100 2200 \
        1001 1002 2001 2002 1110 1210 2110 1120 2120 2210 1220 2220 \
        1011 1012 2011 1021 2021 2012 1022 2022 0111 0112 0211 0212 \
        0121 0122 0221 0222 1101 1102 1201 1202 2101 2102 2201 2202 \
        1111 1112 1211 1212 2111 1121 2121 2112 2211 1122 1221 2212 \
        1222 2122 2221 2222 0101 0202 1010 2020";
    const DOUBLE: &str = "\
        0303 3030 0310 0130 0330 0013 0031 0033 1300 3100 3300 1003 \
        3001 3003 1310 3130 3330 1013 3031 3033 0313 0131 0333 1303 \
        3101 3303 1313 3131 3333 0110 0011 1001 1100";
    const SINGLES: &str = "0001 1000 0100 0010 0002 2000 0200 0020 0201 1020 0102 2010";
    let code = c as u32;
    let (table, base) = match code {
        0x2500..=0x254F => (LIGHT_HEAVY, 0x2500),
        0x2550..=0x2570 => (DOUBLE, 0x2550),
        0x2574..=0x257F => (SINGLES, 0x2574),
        0x23BF => return Some([1, 1, 0, 0]),
        _ => return None,
    };
    let word = table.split_whitespace().nth((code - base) as usize)?;
    let mut out = [0u8; 4];
    for (o, b) in out.iter_mut().zip(word.bytes()) {
        *o = b - b'0';
    }
    Some(out)
}

/// Rounded corners (╭╮╯╰): which way their two arms leave the center, (right or left, down or up). Drawn as arcs,
/// as Ghostty does.
fn arc(c: char) -> Option<(f32, f32)> {
    match c {
        '╭' => Some((1.0, 1.0)),
        '╮' => Some((-1.0, 1.0)),
        '╯' => Some((-1.0, -1.0)),
        '╰' => Some((1.0, -1.0)),
        _ => None,
    }
}

/// Dashed lines: (dashes per cell, heavy, horizontal), as Ghostty draws them.
fn dashes(c: char) -> Option<(u8, bool, bool)> {
    Some(match c {
        '┄' => (3, false, true),
        '┅' => (3, true, true),
        '┆' => (3, false, false),
        '┇' => (3, true, false),
        '┈' => (4, false, true),
        '┉' => (4, true, true),
        '┊' => (4, false, false),
        '┋' => (4, true, false),
        '╌' => (2, false, true),
        '╍' => (2, true, true),
        '╎' => (2, false, false),
        '╏' => (2, true, false),
        _ => return None,
    })
}

/// Rectangles in cell fractions (x0, y0, x1, y1) and an alpha, for block elements (U+2580–259F).
pub fn blocks(c: char) -> Option<(Vec<[f32; 4]>, f32)> {
    let e = 1.0 / 8.0;
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| [x0, y0, x1, y1];
    let quads = |ul: bool, ur: bool, ll: bool, lr: bool| {
        [
            (ul, r(0.0, 0.0, 0.5, 0.5)),
            (ur, r(0.5, 0.0, 1.0, 0.5)),
            (ll, r(0.0, 0.5, 0.5, 1.0)),
            (lr, r(0.5, 0.5, 1.0, 1.0)),
        ]
        .into_iter()
        .filter_map(|(on, rect)| on.then_some(rect))
        .collect::<Vec<_>>()
    };
    Some(match c {
        '▀' => (vec![r(0.0, 0.0, 1.0, 0.5)], 1.0),
        '▁'..='█' => {
            let n = (c as u32 - '▁' as u32 + 1) as f32;
            (vec![r(0.0, 1.0 - n * e, 1.0, 1.0)], 1.0)
        }
        '▉'..='▏' => {
            let n = (8 - (c as u32 - '▉' as u32 + 1)) as f32;
            (vec![r(0.0, 0.0, n * e, 1.0)], 1.0)
        }
        '▐' => (vec![r(0.5, 0.0, 1.0, 1.0)], 1.0),
        '░' => (vec![r(0.0, 0.0, 1.0, 1.0)], 0.25),
        '▒' => (vec![r(0.0, 0.0, 1.0, 1.0)], 0.5),
        '▓' => (vec![r(0.0, 0.0, 1.0, 1.0)], 0.75),
        '▔' => (vec![r(0.0, 0.0, 1.0, e)], 1.0),
        '▕' => (vec![r(1.0 - e, 0.0, 1.0, 1.0)], 1.0),
        '▖' => (quads(false, false, true, false), 1.0),
        '▗' => (quads(false, false, false, true), 1.0),
        '▘' => (quads(true, false, false, false), 1.0),
        '▙' => (quads(true, false, true, true), 1.0),
        '▚' => (quads(true, false, false, true), 1.0),
        '▛' => (quads(true, true, true, false), 1.0),
        '▜' => (quads(true, true, false, true), 1.0),
        '▝' => (quads(false, true, false, false), 1.0),
        '▞' => (quads(false, true, true, false), 1.0),
        '▟' => (quads(false, true, true, true), 1.0),
        _ => return None,
    })
}

/// Braille dots as device-pixel rects `[x0, y0, x1, y1]` inside a `width`×`height` device-pixel cell. Ghostty's dot
/// sizing, with vertical spacing even across adjacent cells. Bit order is 1,2,3,7 down the left, 4,5,6,8 down the
/// right.
pub fn braille(c: char, width: i32, height: i32) -> Option<Vec<[i32; 4]>> {
    if !('\u{2800}'..='\u{28FF}').contains(&c) {
        return None;
    }
    let mut dot = (width / 4).min(height / 8);
    let (mut xs, ys) = (width / 4, height / 8);
    let (mut xm, ym) = (xs / 2, ys / 2);
    let mut xr = width - 2 * xm - xs - 2 * dot;
    let mut yr = height - 2 * ym - 3 * ys - 4 * dot;
    if xr >= 2 && yr >= 4 && dot == 0 {
        dot += 1;
        xr -= 2;
        yr -= 4;
    }
    if xr >= 2 && xm == 0 {
        xm = 1;
        xr -= 2;
    }
    if yr >= 2 && ym == 0 {
        yr -= 2;
    }
    if xr >= 1 {
        xs += 1;
        xr -= 1;
    }
    if yr >= 3 {
        yr -= 3;
    }
    if xr >= 2 {
        xm += 1;
        xr -= 2;
    }
    if yr >= 2 {
        yr -= 2;
    }
    if xr >= 2 && yr >= 4 {
        dot += 1;
    }
    let mut rects = Vec::new();
    for (bit, col, row) in [
        (0, 0, 0),
        (1, 0, 1),
        (2, 0, 2),
        (3, 1, 0),
        (4, 1, 1),
        (5, 1, 2),
        (6, 0, 3),
        (7, 1, 3),
    ] {
        if (c as u32) & (1 << bit) != 0 {
            let x = xm + col * (dot + xs);
            let y = ((2 * row + 1) * height - 4 * dot + 4) / 8;
            rects.push([x, y, x + dot, y + dot]);
        }
    }
    Some(rects)
}

/// ⏺ (Claude Code marks every step with it): few terminal fonts have it, and the fallback may draw nothing.
const RECORD: char = '\u{23FA}';

/// An agent-UI mark drawn centred in its cell, the first spoke or point straight up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `n` spokes, each a light stem ending in a round drop; heavy drops are larger.
    Teardrops { n: u8, heavy: bool },
    /// `n` light spokes from the centre.
    Spokes(u8),
    /// A filled `n`-pointed star.
    Star(u8),
    /// A filled triangle pointing right.
    Play,
}

/// The mark `c` is drawn as: Claude Code's spinner frames and its mode arrow.
pub fn mark(c: char) -> Option<Mark> {
    Some(match c {
        '\u{2722}' => Mark::Teardrops { n: 4, heavy: false }, // ✢
        '\u{2733}' => Mark::Spokes(8),                        // ✳
        '\u{2736}' => Mark::Star(6),                          // ✶
        '\u{273B}' => Mark::Teardrops { n: 6, heavy: false }, // ✻
        '\u{273D}' => Mark::Teardrops { n: 6, heavy: true },  // ✽
        '\u{23F5}' => Mark::Play,                             // ⏵
        _ => return None,
    })
}

/// Nerd Font powerline separators U+E0B0–E0BF.
fn is_powerline(c: char) -> bool {
    ('\u{E0B0}'..='\u{E0BF}').contains(&c)
}

/// True when `text` is one character that [`paint`] draws.
pub fn is_sprite(text: &str) -> bool {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => {
            lines(c).is_some()
                || blocks(c).is_some()
                || ('\u{2800}'..='\u{28FF}').contains(&c)
                || is_powerline(c)
                || c == RECORD
                || mark(c).is_some()
        }
        _ => false,
    }
}

/// Paints `text` (one sprite character, see [`is_sprite`]) into `cell`, snapped to device pixels.
pub fn paint(text: &str, cell: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let Some(c) = text.chars().next() else { return };
    let scale = window.scale_factor();
    let snap = |v: f32| (v * scale).round() / scale;
    let (x, y, w, h) = (
        f32::from(cell.origin.x),
        f32::from(cell.origin.y),
        f32::from(cell.size.width),
        f32::from(cell.size.height),
    );
    let mut rect = |x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla| {
        let (x0, y0, x1, y1) = (snap(x0), snap(y0), snap(x1), snap(y1));
        if x1 > x0 && y1 > y0 {
            window.paint_quad(fill(
                Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                color,
            ));
        }
    };

    let (dx, dy) = ((x * scale).round(), (y * scale).round());
    let (dw, dh) = (((x + w) * scale).round() - dx, ((y + h) * scale).round() - dy);
    if let Some(dots) = braille(c, dw as i32, dh as i32) {
        for [x0, y0, x1, y1] in dots {
            rect(
                (dx + x0 as f32) / scale,
                (dy + y0 as f32) / scale,
                (dx + x1 as f32) / scale,
                (dy + y1 as f32) / scale,
                color,
            );
        }
        return;
    }
    if c == RECORD {
        let d = snap((w * 0.62).min(h * 0.5));
        let (x0, y0) = (snap(x + (w - d) / 2.0), snap(y + (h - d) / 2.0));
        window
            .paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(d), px(d))), color).corner_radii(px(d / 2.0)));
        return;
    }
    if is_powerline(c) {
        let line = (w / 8.0).round().max(1.0 / scale);
        powerline(c, (x, y, w, h), line, color, window);
        return;
    }
    if let Some(mark) = mark(c) {
        let line = (w / 8.0).round().max(1.0 / scale);
        paint_mark(mark, (x, y, w, h), line, color, window);
        return;
    }
    if let Some((rects, alpha)) = blocks(c) {
        let mut color = color;
        color.a *= alpha;
        for [x0, y0, x1, y1] in rects {
            rect(x + x0 * w, y + y0 * h, x + x1 * w, y + y1 * h, color);
        }
        return;
    }
    let light = (w / 8.0).round().max(1.0 / scale);
    let (cx, cy) = (snap(x + w / 2.0), snap(y + h / 2.0));
    if let Some((sx, sy)) = arc(c) {
        // Like Ghostty, center the stroke between its pixel-aligned edges. The solid arms snap both edges, not
        // the path center.
        let (x0, x1) = (snap(cx - light / 2.0), snap(cx + light / 2.0));
        let (y0, y1) = (snap(cy - light / 2.0), snap(cy + light / 2.0));
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let ex = snap(if sx > 0.0 { x + w } else { x });
        let ey = snap(if sy > 0.0 { y + h } else { y });
        // Keep the turn inside the snapped cell, without doubling back.
        let (r, k) = ((ex - cx).abs().min((ey - cy).abs()), 0.25);
        let mut path = PathBuilder::stroke(px(x1 - x0));
        path.move_to(point(px(cx), px(ey)));
        path.line_to(point(px(cx), px(cy + sy * r)));
        path.cubic_bezier_to(
            point(px(cx + sx * r), px(cy)),
            point(px(cx), px(cy + sy * k * r)),
            point(px(cx + sx * k * r), px(cy)),
        );
        path.line_to(point(px(ex), px(cy)));
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        return;
    }
    if let Some((n, heavy, horizontal)) = dashes(c) {
        // Gaps are at most half the cell. A horizontal line keeps half a gap at each end and a vertical one its
        // gap below, so neighbours tile evenly.
        let t = if heavy { light * 2.0 } else { light };
        let (len, from) = if horizontal { (w, x) } else { (h, y) };
        let gap = (len / (2.0 * f32::from(n))).min(light.max(4.0 / scale));
        let dash = (len - gap * f32::from(n)) / f32::from(n);
        let mut at = from + if horizontal { gap / 2.0 } else { 0.0 };
        for _ in 0..n {
            if horizontal {
                rect(at, cy - t / 2.0, at + dash, cy + t / 2.0, color);
            } else {
                rect(cx - t / 2.0, at, cx + t / 2.0, at + dash, color);
            }
            at += dash + gap;
        }
        return;
    }
    let Some(dirs) = lines(c) else { return };
    let thick = |k: u8| if k == 2 { light * 2.0 } else { light };
    // Where a line along an arm starts, measured from the center toward the arm: `before` and `after` are the
    // crossing arms on this line's side and the other side. Negative reaches past the center so joins close.
    let cover = |k: u8| if k == 3 { light * 1.5 } else { thick(k) / 2.0 };
    let start = |before: u8, after: u8, double: bool| -> f32 {
        match (before, after) {
            // A double line stops at a double crossing on its side (inner corner).
            (3, _) if double => light / 2.0,
            (0, 0) => 0.0,
            (0, k) | (k, _) => -cover(k),
        }
    };
    // Arms: (direction, sign along the axis, horizontal?).
    for (i, sign, horizontal) in [
        (0usize, -1.0f32, false),
        (1, 1.0, true),
        (2, 1.0, false),
        (3, -1.0, true),
    ] {
        let k = dirs[i];
        if k == 0 {
            continue;
        }
        // The crossing arms on each side of this arm (up/down for a horizontal arm).
        let (side_a, side_b) = if horizontal {
            (dirs[0], dirs[2])
        } else {
            (dirs[3], dirs[1])
        };
        let strokes: Vec<(f32, f32, u8, u8)> = if k == 3 {
            vec![(-light, light, side_a, side_b), (light, light, side_b, side_a)]
        } else {
            let (a, b) = if side_a >= side_b {
                (side_a, side_b)
            } else {
                (side_b, side_a)
            };
            vec![(0.0, thick(k), a, b)]
        };
        for (off, t, before, after) in strokes {
            let near = start(before, after, k == 3);
            let (center, edge) = if horizontal {
                (cx, if sign > 0.0 { x + w } else { x })
            } else {
                (cy, if sign > 0.0 { y + h } else { y })
            };
            let from = center + sign * near;
            let (a0, a1) = if sign > 0.0 { (from, edge) } else { (edge, from) };
            if horizontal {
                rect(a0, cy + off - t / 2.0, a1, cy + off + t / 2.0, color);
            } else {
                rect(cx + off - t / 2.0, a0, cx + off + t / 2.0, a1, color);
            }
        }
    }
}

/// Nerd Font powerline separators (U+E0B0..E0BF): arrows, half circles and slants, drawn to fill the cell exactly
/// as Ghostty does. Fonts that have them rarely match the cell.
fn powerline(c: char, (x, y, w, h): (f32, f32, f32, f32), line: f32, color: Hsla, window: &mut Window) {
    let solid = (c as u32).is_multiple_of(2);
    // A solid shape reaches a device pixel past its cell's sides, so its flat edge meets the neighbour's colour
    // without an anti-aliased seam.
    let ext = if solid { 1.0 / window.scale_factor() } else { 0.0 };
    let p = |fx: f32, fy: f32| point(px(x + fx * w + (fx - 0.5) * 2.0 * ext), px(y + fy * h));
    let mut path = if solid {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(line))
    };
    // Half an ellipse filling the cell: four quarter arcs as cubics.
    const K: f32 = 0.552_284_8;
    match c {
        '\u{E0B0}' | '\u{E0B1}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 0.5), p(0.0, 1.0)], solid),
        '\u{E0B2}' | '\u{E0B3}' => path.add_polygon(&[p(1.0, 0.0), p(0.0, 0.5), p(1.0, 1.0)], solid),
        '\u{E0B4}' | '\u{E0B5}' => {
            path.move_to(p(0.0, 0.0));
            path.cubic_bezier_to(p(1.0, 0.5), p(K, 0.0), p(1.0, 0.5 - K / 2.0));
            path.cubic_bezier_to(p(0.0, 1.0), p(1.0, 0.5 + K / 2.0), p(K, 1.0));
            if solid {
                path.close();
            }
        }
        '\u{E0B6}' | '\u{E0B7}' => {
            path.move_to(p(1.0, 0.0));
            path.cubic_bezier_to(p(0.0, 0.5), p(1.0 - K, 0.0), p(0.0, 0.5 - K / 2.0));
            path.cubic_bezier_to(p(1.0, 1.0), p(0.0, 0.5 + K / 2.0), p(1.0 - K, 1.0));
            if solid {
                path.close();
            }
        }
        '\u{E0B8}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)], true),
        '\u{E0BA}' => path.add_polygon(&[p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)], true),
        '\u{E0BC}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 0.0), p(0.0, 1.0)], true),
        '\u{E0BE}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0)], true),
        '\u{E0B9}' | '\u{E0BF}' => path.add_polygon(&[p(0.0, 0.0), p(1.0, 1.0)], false),
        _ => path.add_polygon(&[p(0.0, 1.0), p(1.0, 0.0)], false), // E0BB, E0BD
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Paints `mark` centred in the cell `(x, y, w, h)` with `line` thick strokes; its radius is just under half the
/// cell width, so a spinner frame stays inside its cell.
fn paint_mark(mark: Mark, (x, y, w, h): (f32, f32, f32, f32), line: f32, color: Hsla, window: &mut Window) {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let r = (w * 0.48).min(h * 0.35);
    // Spoke `i` of `n` at distance `d` from the centre, the first straight up.
    let at = |i: u8, n: u8, d: f32| {
        let a = TAU * f32::from(i) / f32::from(n);
        point(px(cx + d * a.sin()), px(cy - d * a.cos()))
    };
    let mut path = match mark {
        Mark::Teardrops { .. } | Mark::Spokes(_) => PathBuilder::stroke(px(line)),
        Mark::Star(_) | Mark::Play => PathBuilder::fill(),
    };
    match mark {
        Mark::Teardrops { n, heavy } => {
            let drop = r * if heavy { 0.4 } else { 0.3 };
            for i in 0..n {
                path.move_to(point(px(cx), px(cy)));
                path.line_to(at(i, n, r - drop));
                let centre = at(i, n, r - drop);
                let corner = point(centre.x - px(drop), centre.y - px(drop));
                window.paint_quad(
                    fill(Bounds::new(corner, size(px(2.0 * drop), px(2.0 * drop))), color).corner_radii(px(drop)),
                );
            }
        }
        Mark::Spokes(n) => {
            for i in 0..n {
                path.move_to(point(px(cx), px(cy)));
                path.line_to(at(i, n, r));
            }
        }
        Mark::Star(n) => {
            let points: Vec<_> = (0..2 * n)
                .map(|i| at(i, 2 * n, if i % 2 == 0 { r } else { r * 0.45 }))
                .collect();
            path.add_polygon(&points, true);
        }
        Mark::Play => {
            let (dx, dy) = (r * 0.7, r * 0.8);
            let p = |fx: f32, fy: f32| point(px(cx + fx), px(cy + fy));
            path.add_polygon(&[p(-dx * 0.8, -dy), p(dx, 0.0), p(-dx * 0.8, dy)], true);
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_marks_are_sprites() {
        for c in ['✢', '✳', '✶', '✻', '✽', '⏵', '⎿'] {
            assert!(is_sprite(&c.to_string()), "U+{:04X}", c as u32);
        }
        assert_eq!(mark('✻'), Some(Mark::Teardrops { n: 6, heavy: false }));
        assert_eq!(mark('✽'), Some(Mark::Teardrops { n: 6, heavy: true }));
        assert_eq!(mark('✢'), Some(Mark::Teardrops { n: 4, heavy: false }));
        assert_eq!(mark('✳'), Some(Mark::Spokes(8)));
        assert_eq!(mark('✶'), Some(Mark::Star(6)));
        assert_eq!(mark('⏵'), Some(Mark::Play));
        assert_eq!(lines('⎿'), lines('└'));
        assert_eq!(mark('*'), None);
        assert!(!is_sprite("✻✻"));
    }

    #[test]
    fn braille_patterns_use_all_eight_bits_and_stay_in_the_cell() {
        assert!(!is_sprite("\u{27FF}") && !is_sprite("\u{2900}"));
        assert!(!is_sprite("⠁⠂") && !is_sprite("⠁\u{FE0F}") && !is_sprite(""));
        assert_eq!(braille('A', 8, 22), None);
        let positions = [(1, 2), (1, 7), (1, 13), (5, 2), (5, 7), (5, 13), (1, 18), (5, 18)];
        for pattern in 0u32..256 {
            let c = char::from_u32(0x2800 + pattern).expect("braille codepoint");
            assert!(is_sprite(&c.to_string()));
            let expected: Vec<_> = positions
                .iter()
                .enumerate()
                .filter(|(bit, _)| pattern & (1 << bit) != 0)
                .map(|(_, &(x, y))| [x, y, x + 2, y + 2])
                .collect();
            assert_eq!(braille(c, 8, 22), Some(expected));
        }
        for w in 0..80 {
            for h in 0..160 {
                for [x0, y0, x1, y1] in braille('⣿', w, h).expect("braille") {
                    assert!(0 <= x0 && x0 <= x1 && x1 <= w);
                    assert!(0 <= y0 && y0 <= y1 && y1 <= h);
                    assert_eq!(x1 - x0, y1 - y0);
                }
                let dots = braille('⡇', w, h).expect("braille");
                let gaps = [
                    dots[1][1] - dots[0][1],
                    dots[2][1] - dots[1][1],
                    dots[3][1] - dots[2][1],
                    h + dots[0][1] - dots[3][1],
                ];
                let spread = gaps.iter().max().copied().unwrap_or(0) - gaps.iter().min().copied().unwrap_or(0);
                assert!(spread <= 1, "{w}x{h}: {gaps:?}");
            }
        }
    }

    #[test]
    fn tables_cover_their_ranges() {
        assert_eq!(lines('─'), Some([0, 1, 0, 1]));
        assert_eq!(lines('│'), Some([1, 0, 1, 0]));
        assert_eq!(lines('┼'), Some([1, 1, 1, 1]));
        assert_eq!(lines('╋'), Some([2, 2, 2, 2]));
        assert_eq!(lines('┌'), Some([0, 1, 1, 0]));
        assert_eq!(lines('┘'), Some([1, 0, 0, 1]));
        assert_eq!(lines('╏'), Some([2, 0, 2, 0]));
        assert_eq!(lines('═'), Some([0, 3, 0, 3]));
        assert_eq!(lines('╔'), Some([0, 3, 3, 0]));
        assert_eq!(lines('╬'), Some([3, 3, 3, 3]));
        assert_eq!(lines('╭'), Some([0, 1, 1, 0]));
        assert_eq!(lines('╰'), Some([1, 1, 0, 0]));
        assert_eq!(lines('╴'), Some([0, 0, 0, 1]));
        assert_eq!(lines('╱'), None);
        assert_eq!(lines('╿'), Some([2, 0, 1, 0]));
        assert_eq!(lines('\u{24FF}'), None);
        assert_eq!(lines('\u{2580}'), None);
        for c in ('\u{2500}'..='\u{2570}').chain('\u{2574}'..='\u{257F}') {
            assert!(lines(c).is_some() && is_sprite(&c.to_string()), "{c} has no entry");
        }
        for c in '\u{2580}'..='\u{259F}' {
            assert!(blocks(c).is_some() && is_sprite(&c.to_string()), "{c} has no entry");
        }
        assert_eq!(blocks('\u{25A0}'), None);
    }

    #[test]
    fn block_rects_fill_their_fractions() {
        let full = |c| blocks(c).expect("block");
        assert_eq!(full('█'), (vec![[0.0, 0.0, 1.0, 1.0]], 1.0));
        assert_eq!(full('▀'), (vec![[0.0, 0.0, 1.0, 0.5]], 1.0));
        assert_eq!(full('▄'), (vec![[0.0, 0.5, 1.0, 1.0]], 1.0));
        assert_eq!(full('▁'), (vec![[0.0, 0.875, 1.0, 1.0]], 1.0));
        assert_eq!(full('▌'), (vec![[0.0, 0.0, 0.5, 1.0]], 1.0));
        assert_eq!(full('▏'), (vec![[0.0, 0.0, 0.125, 1.0]], 1.0));
        assert_eq!(full('▐'), (vec![[0.5, 0.0, 1.0, 1.0]], 1.0));
        assert_eq!(full('▕'), (vec![[0.875, 0.0, 1.0, 1.0]], 1.0));
        assert_eq!(full('▔'), (vec![[0.0, 0.0, 1.0, 0.125]], 1.0));
        assert_eq!(full('░').1, 0.25);
        assert_eq!(full('▒').1, 0.5);
        assert_eq!(full('▓').1, 0.75);
        assert_eq!(full('▚').0, vec![[0.0, 0.0, 0.5, 0.5], [0.5, 0.5, 1.0, 1.0]]);
        assert_eq!(full('▟').0.len(), 3);
        assert_eq!(full('▗').0, vec![[0.5, 0.5, 1.0, 1.0]]);
    }

    #[test]
    fn rounded_corners_dashes_and_powerline_have_their_own_shapes() {
        for c in ['╭', '╮', '╯', '╰'] {
            assert!(arc(c).is_some() && is_sprite(&c.to_string()), "{c}");
        }
        for c in ['┄', '┅', '┆', '┇', '┈', '┉', '┊', '┋', '╌', '╍', '╎', '╏'] {
            assert!(dashes(c).is_some() && is_sprite(&c.to_string()), "{c}");
        }
        assert_eq!(arc('┌'), None);
        assert_eq!(dashes('─'), None);
        for c in '\u{E0B0}'..='\u{E0BF}' {
            assert!(is_sprite(&c.to_string()), "U+{:04X}", c as u32);
        }
        assert!(!is_sprite("\u{E0AF}") && !is_sprite("\u{E0C0}"));
        assert!(is_sprite("\u{23FA}"));
        // Icons stay font glyphs (D28): the harness codicons are not sprites.
        assert!(!is_sprite("\u{EC82}") && !is_sprite("a"));
    }
}
