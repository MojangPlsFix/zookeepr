//! The `probe` method (TEST-PLAN §3.1): exact token colours at solid fill interiors, hairlines with the
//! `metrics.hairline_snap` rule, and anti-aliased text/glyph colour checked against a calibration raster.

use std::{cell::Cell, collections::BTreeMap, rc::Rc};

use gpui::{
    AppContext as _, Context, Font, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    px, rgb, svg,
};
use image::RgbaImage;
use zookeepr_app::icons::Icon;

use super::{
    ids::Rect,
    render::{Driver, Shot, new_context},
    spec::{Rgb, Spec},
};

/// Device pixels a probe point must keep from any element edge.
const EDGE_CLEARANCE: f32 = 2.0;
/// `probe_rect` inset from the element's corners, device px.
const RECT_INSET: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

impl Shot {
    pub fn pixel(&self, x: u32, y: u32) -> Rgb {
        let image = self.pixels();
        assert!(
            x < image.width() && y < image.height(),
            "{}: pixel ({x}, {y}) outside the image",
            self.scenario
        );
        let p = image.get_pixel(x, y);
        assert_eq!(p.0[3], 255, "{}: pixel ({x}, {y}) is not opaque", self.scenario);
        Rgb::from_pixel(p)
    }

    /// Logical point → device pixel `(p × scale).floor()`.
    pub fn device_point(&self, (x, y): (f32, f32)) -> (u32, u32) {
        (
            (x * self.scale).floor().max(0.0) as u32,
            (y * self.scale).floor().max(0.0) as u32,
        )
    }

    /// Fails unless the device pixel at logical `p` keeps `EDGE_CLEARANCE` from every element edge.
    fn assert_fill_interior(&self, p: (f32, f32)) {
        let (dx, dy) = (p.0 * self.scale, p.1 * self.scale);
        for b in &self.ids {
            let r = b.bounds;
            let (x0, y0, x1, y1) = (
                r.x * self.scale,
                r.y * self.scale,
                r.right() * self.scale,
                r.bottom() * self.scale,
            );
            let inside_x = dx > x0 - EDGE_CLEARANCE && dx < x1 + EDGE_CLEARANCE;
            let inside_y = dy > y0 - EDGE_CLEARANCE && dy < y1 + EDGE_CLEARANCE;
            let near_v = inside_y && ((dx - x0).abs() < EDGE_CLEARANCE || (dx - x1).abs() < EDGE_CLEARANCE);
            let near_h = inside_x && ((dy - y0).abs() < EDGE_CLEARANCE || (dy - y1).abs() < EDGE_CLEARANCE);
            assert!(
                !(near_v || near_h),
                "{}: probe {p:?} is within {EDGE_CLEARANCE} device px of {}'s edge",
                self.scenario,
                b.id
            );
        }
    }

    /// One device pixel equals `token` within `probe_channel_tolerance` (solid fill interiors only).
    pub fn probe_px(&self, p: (f32, f32), token: Rgb) {
        self.assert_fill_interior(p);
        let (x, y) = self.device_point(p);
        let got = self.pixel(x, y);
        let tol = Spec::get().limits.probe_channel_tolerance;
        assert!(
            got.max_channel_delta(token) <= tol,
            "{}: pixel {p:?} = {got}, expected {token} ±{tol}",
            self.scenario
        );
    }

    /// The fill interior of `id`: centre plus four points inset 3 device px from its corners, less those a glyph or
    /// icon sprite covers: that ink is content, not `id`'s fill. A container's centre often lands on a label, and
    /// whether the pixel falls between its strokes depends on the platform's glyph advances.
    pub fn probe_rect(&self, id: &str, token: Rgb) {
        let r = self.bounds_of(id);
        let inset = RECT_INSET / self.scale;
        let points = [
            r.center(),
            (r.x + inset, r.y + inset),
            (r.right() - inset - 1.0 / self.scale, r.y + inset),
            (r.x + inset, r.bottom() - inset - 1.0 / self.scale),
            (
                r.right() - inset - 1.0 / self.scale,
                r.bottom() - inset - 1.0 / self.scale,
            ),
        ];
        let tol = Spec::get().limits.probe_channel_tolerance;
        let inked = |(x, y): (u32, u32)| {
            let (x, y) = (x as f32, y as f32);
            self.sprites.iter().any(|s| {
                let (o, d) = (s.bounds.origin, s.bounds.size);
                (o.x.0..o.x.0 + d.width.0).contains(&x) && (o.y.0..o.y.0 + d.height.0).contains(&y)
            })
        };
        // Pixels first: `no-gpu` has no sprites and records skipped(backend) here.
        self.pixels();
        let flat: Vec<_> = points
            .into_iter()
            .map(|p| (p, self.device_point(p)))
            .filter(|&(_, d)| !inked(d))
            .collect();
        assert!(
            !flat.is_empty(),
            "{}: glyphs cover every probe point of {id}",
            self.scenario
        );
        for (p, (x, y)) in flat {
            let got = self.pixel(x, y);
            assert!(
                got.max_channel_delta(token) <= tol,
                "{}: {id} at {p:?} = {got}, expected {token} ±{tol}",
                self.scenario
            );
        }
    }

    /// Every pixel of a logical region equals `token` (e.g. the whole first frame is `bg`).
    pub fn probe_region(&self, region: Rect, token: Rgb) {
        let (x0, y0, x1, y1) = self.device_rect(region);
        let tol = Spec::get().limits.probe_channel_tolerance;
        let image = self.pixels();
        let bad: Vec<(u32, u32, Rgb)> = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| (x, y, Rgb::from_pixel(image.get_pixel(x, y))))
            .filter(|(_, _, c)| c.max_channel_delta(token) > tol)
            .take(20)
            .collect();
        assert!(
            bad.is_empty(),
            "{}: pixels != {token} in {region:?}: {bad:?}",
            self.scenario
        );
    }

    /// The device pixels across `edge` of `id`, from 3 px outside to 3 px inside plus the hairline width,
    /// sampled at the middle of the edge. Returns `(position of the first sample, samples)`.
    fn edge_profile(&self, id: &str, edge: Edge, run: u32) -> (i64, Vec<Rgb>) {
        let r = self.bounds_of(id);
        let s = self.scale;
        let image = self.pixels();
        let span = 3 + run as i64 + 3;
        let (start, fixed, vertical) = match edge {
            Edge::Top => ((r.y * s).round() as i64 - 3, (r.center().0 * s).floor() as i64, true),
            Edge::Bottom => (
                (r.bottom() * s).round() as i64 - run as i64 - 3,
                (r.center().0 * s).floor() as i64,
                true,
            ),
            Edge::Left => ((r.x * s).round() as i64 - 3, (r.center().1 * s).floor() as i64, false),
            Edge::Right => (
                (r.right() * s).round() as i64 - run as i64 - 3,
                (r.center().1 * s).floor() as i64,
                false,
            ),
        };
        let samples = (start..start + span)
            .map(|v| {
                let (x, y) = if vertical { (fixed, v) } else { (v, fixed) };
                let (x, y) = (
                    x.clamp(0, image.width() as i64 - 1) as u32,
                    y.clamp(0, image.height() as i64 - 1) as u32,
                );
                Rgb::from_pixel(image.get_pixel(x, y))
            })
            .collect();
        (start, samples)
    }

    /// A 1 px border on `edge` of `id` (AC-TOK-07 `metrics.hairline_snap`): a solid run of round(scale) device px,
    /// each `token` ± tolerance, with no partial blend on either side, so summed coverage is round(scale) ± 0.1.
    pub fn probe_hairline(&self, id: &str, edge: Edge, token: Rgb) {
        let run = self.scale.round().max(1.0) as u32;
        let (_, samples) = self.edge_profile(id, edge, run);
        let (outside, inside) = (samples[0], samples[samples.len() - 1]);
        let line = &samples[3..3 + run as usize];
        let tol = Spec::get().limits.probe_channel_tolerance;
        assert!(
            line.iter().all(|c| c.max_channel_delta(token) <= tol),
            "{}: {id} {edge:?} hairline {line:?} != {token} ({run} px at scale {})",
            self.scenario,
            self.scale
        );
        let coverage = hairline_coverage(&samples, token, outside, inside);
        assert!(
            (coverage - run as f32).abs() <= 0.1,
            "{}: {id} {edge:?} hairline coverage {coverage:.2} != {run} (partial blends: {samples:?})",
            self.scenario
        );
    }

    /// No hairline on `edge` of `id`: coverage of `token` below 0.1.
    pub fn probe_no_hairline(&self, id: &str, edge: Edge, token: Rgb) {
        let (_, samples) = self.edge_profile(id, edge, 1);
        let (outside, inside) = (samples[0], samples[samples.len() - 1]);
        let coverage = hairline_coverage(&samples, token, outside, inside);
        assert!(
            coverage < 0.1,
            "{}: {id} {edge:?} has a {token} edge (coverage {coverage:.2})",
            self.scenario
        );
    }

    /// The text colour of an anti-aliased run in `region`: ≥ 95 % of its ink pixels (calibration pixels above
    /// 10 % of the `bg`→`token` span) equal the calibration raster of the same string painted in `token` on `bg`
    /// (`calibrate_text`) within `text_fit_residual`, and the run reaches `text_min_coverage`.
    ///
    /// The calibration is painted in the token itself, not white: GPUI 0.3.0 adjusts glyph coverage by text
    /// colour (grayscale enhanced contrast), so a white-on-black mask does not predict an `fg` run's pixels
    /// (measured on lavapipe: a white α of 0.40 gives 74/255 for `#d0d0d0`, not the linear 84).
    pub fn probe_text(&self, region: Rect, calibration: &RgbaImage, bg: Rgb, token: Rgb) {
        let limits = &Spec::get().limits;
        let fit = text_fit(
            self.pixels(),
            calibration,
            self.device_rect(region),
            bg,
            token,
            limits.text_fit_residual,
        );
        assert!(
            fit.samples > 0,
            "{}: no ink in the calibration raster for {region:?}",
            self.scenario
        );
        assert!(
            fit.within_fraction() >= 0.95,
            "{}: text in {region:?} matches {token} on {bg} for only {:.1} % of {} ink pixels",
            self.scenario,
            fit.within_fraction() * 100.0,
            fit.samples
        );
        assert!(
            fit.max_alpha >= limits.text_min_coverage,
            "{}: text in {region:?} reaches coverage {:.2} < {}",
            self.scenario,
            fit.max_alpha,
            limits.text_min_coverage
        );
    }

    /// The glyph in `region` has `token` ink and its mask matches the calibration raster (IoU ≥ 0.9).
    /// The most common colour of the 1 px ring just outside `rect` (device px): the fill an icon sits on.
    fn ring_fill(&self, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> Rgb {
        let image = self.pixels();
        let (left, top) = (x0.saturating_sub(1), y0.saturating_sub(1));
        let (right, bottom) = (x1.min(image.width() - 1), y1.min(image.height() - 1));
        let ring = (left..=right)
            .flat_map(|x| [(x, top), (x, bottom)])
            .chain((top..=bottom).flat_map(|y| [(left, y), (right, y)]));
        let mut counts: BTreeMap<[u8; 3], usize> = BTreeMap::new();
        for (x, y) in ring {
            *counts.entry(self.pixel(x, y).0).or_default() += 1;
        }
        counts
            .into_iter()
            .max_by_key(|&(_, n)| n)
            .map_or(Rgb([0; 3]), |(c, _)| Rgb(c))
    }

    /// Whether each `(id, icon, size)` paints its `size` px icon, centred in the id's box, in `ink`: the box's
    /// peak equals the peak of the same asset painted alone in `ink` over the same fill (the ring around the box),
    /// from one calibration render of every icon at the same device positions (thin strokes never reach full
    /// coverage), within `text_fit_residual`.
    pub fn icons_inked(&self, icons: &[(&str, Icon, f32)], ink: Rgb) -> bool {
        let placed: Vec<CalibrationIcon> = icons
            .iter()
            .map(|&(id, icon, size)| {
                let b = self.bounds_of(id);
                let at = Rect {
                    x: b.x + (b.w - size) / 2.0,
                    y: b.y + (b.h - size) / 2.0,
                    w: size,
                    h: size,
                };
                let fill = self.ring_fill(self.device_rect(at));
                CalibrationIcon { icon, at, ink, fill }
            })
            .collect();
        let peaks: Vec<(Rect, Rgb)> = placed.iter().map(|i| (i.at, i.fill)).collect();
        let calibration = calibrate(self, CalibrationIcons { icons: placed });
        let tol = Spec::get().limits.text_fit_residual;
        peaks.into_iter().all(|(at, fill)| {
            let rect = self.device_rect(at);
            let peak = |image: &RgbaImage| {
                (rect.1..rect.3)
                    .flat_map(|y| (rect.0..rect.2).map(move |x| (x, y)))
                    .map(|(x, y)| Rgb::from_pixel(image.get_pixel(x, y)))
                    .max_by_key(|p| p.max_channel_delta(fill))
                    .unwrap_or(fill)
            };
            let (got, want) = (peak(self.pixels()), peak(&calibration));
            let ok = got.max_channel_delta(want) <= tol;
            if !ok {
                eprintln!(
                    "{}: icon in {at:?}: peak {got} != calibrated {want} ±{tol} on {fill}",
                    self.scenario
                );
            }
            ok
        })
    }

    pub fn probe_glyph(&self, region: Rect, calibration: &RgbaImage, bg: Rgb, token: Rgb) {
        self.probe_text(region, calibration, bg, token);
        let rect = self.device_rect(region);
        let iou = iou(&ink_mask(self.pixels(), rect, bg), &ink_mask(calibration, rect, bg));
        assert!(iou >= 0.9, "{}: glyph in {region:?} IoU {iou:.3} < 0.9", self.scenario);
    }

    /// Ink mass in `region` is closer to the `expected` weight's reference than to the other one
    /// (`probe_weight`; references are calibration rasters of the same string, colour and size at both weights).
    pub fn probe_weight(&self, region: Rect, bg: Rgb, reference_expected: &RgbaImage, reference_other: &RgbaImage) {
        let rect = self.device_rect(region);
        let mass = ink_mass(self.pixels(), rect, bg);
        let (want, other) = (
            ink_mass(reference_expected, rect, bg),
            ink_mass(reference_other, rect, bg),
        );
        assert!(
            (mass - want).abs() < (mass - other).abs(),
            "{}: ink mass {mass:.1} in {region:?} is not closer to the expected weight ({want:.1}) than to {other:.1}",
            self.scenario
        );
    }
}

/// Coverage of `token` across an edge profile: per pixel α = |p − fill| / |token − fill| on the largest channel
/// difference, taking the smaller α of the two fills either side of the edge, so a pixel of either fill counts 0
/// and a blend of the line into either fill counts its share.
pub fn hairline_coverage(samples: &[Rgb], token: Rgb, side_a: Rgb, side_b: Rgb) -> f32 {
    let alpha = |p: Rgb, fill: Rgb| {
        let denom = (0..3)
            .map(|i| (token.0[i] as f32 - fill.0[i] as f32).abs())
            .fold(0.0, f32::max);
        if denom < 1.0 {
            return 0.0;
        }
        let num = (0..3)
            .map(|i| (p.0[i] as f32 - fill.0[i] as f32).abs())
            .fold(0.0, f32::max);
        (num / denom).min(1.0)
    };
    samples.iter().map(|&p| alpha(p, side_a).min(alpha(p, side_b))).sum()
}

/// Result of matching a text run against its calibration raster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFit {
    pub samples: usize,
    pub within: usize,
    /// Highest calibration coverage on the `bg`→`token` span.
    pub max_alpha: f32,
}

impl TextFit {
    pub fn within_fraction(&self) -> f32 {
        if self.samples == 0 {
            0.0
        } else {
            self.within as f32 / self.samples as f32
        }
    }
}

/// Compares `actual` with `reference` (the same run painted in `token` on `bg`) at every reference ink pixel.
pub fn text_fit(
    actual: &RgbaImage,
    reference: &RgbaImage,
    rect: (u32, u32, u32, u32),
    bg: Rgb,
    token: Rgb,
    residual: u8,
) -> TextFit {
    let (x0, y0, x1, y1) = rect;
    let span = token.max_channel_delta(bg) as f32;
    let mut fit = TextFit {
        samples: 0,
        within: 0,
        max_alpha: 0.0,
    };
    if span == 0.0 {
        return fit;
    }
    for y in y0..y1.min(reference.height()).min(actual.height()) {
        for x in x0..x1.min(reference.width()).min(actual.width()) {
            let want = Rgb::from_pixel(reference.get_pixel(x, y));
            let alpha = (want.max_channel_delta(bg) as f32 / span).min(1.0);
            if alpha <= 0.1 {
                continue;
            }
            fit.samples += 1;
            fit.max_alpha = fit.max_alpha.max(alpha);
            let got = Rgb::from_pixel(actual.get_pixel(x, y));
            fit.within += usize::from(got.max_channel_delta(want) <= residual);
        }
    }
    fit
}

/// Pixels in `rect` whose largest channel difference from `bg` exceeds 40 (ink).
pub fn ink_mask(image: &RgbaImage, (x0, y0, x1, y1): (u32, u32, u32, u32), bg: Rgb) -> Vec<bool> {
    (y0..y1.min(image.height()))
        .flat_map(|y| (x0..x1.min(image.width())).map(move |x| (x, y)))
        .map(|(x, y)| Rgb::from_pixel(image.get_pixel(x, y)).max_channel_delta(bg) > 40)
        .collect()
}

/// Summed coverage (largest channel difference from `bg`, 0-1) in `rect`.
pub fn ink_mass(image: &RgbaImage, (x0, y0, x1, y1): (u32, u32, u32, u32), bg: Rgb) -> f32 {
    (y0..y1.min(image.height()))
        .flat_map(|y| (x0..x1.min(image.width())).map(move |x| (x, y)))
        .map(|(x, y)| Rgb::from_pixel(image.get_pixel(x, y)).max_channel_delta(bg) as f32 / 255.0)
        .sum()
}

/// The outline pixels of the ink in `rect` (inked pixels with a 4-neighbour of `bg`) and how many of them blend
/// `ink` into `bg` part-way (coverage 0.1–0.9 on the largest channel difference): an anti-aliased shape's outline
/// is mostly partial, an aliased one (pixelated) is all solid.
pub fn outline_coverage(
    image: &RgbaImage,
    (x0, y0, x1, y1): (u32, u32, u32, u32),
    bg: Rgb,
    ink: Rgb,
) -> (usize, usize) {
    let span = f32::from(ink.max_channel_delta(bg)).max(1.0);
    let alpha = |x: u32, y: u32| f32::from(Rgb::from_pixel(image.get_pixel(x, y)).max_channel_delta(bg)) / span;
    let (x1, y1) = (x1.min(image.width()), y1.min(image.height()));
    let inked = |x: u32, y: u32| (x0..x1).contains(&x) && (y0..y1).contains(&y) && alpha(x, y) > 0.02;
    let (mut outline, mut partial) = (0, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            if !inked(x, y) {
                continue;
            }
            let open = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)]
                .into_iter()
                .any(|(nx, ny)| !inked(nx, ny));
            if open {
                outline += 1;
                if (0.1..=0.9).contains(&alpha(x, y)) {
                    partial += 1;
                }
            }
        }
    }
    (outline, partial)
}

/// Intersection over union of two equally sized masks; two empty masks count as identical.
pub fn iou(a: &[bool], b: &[bool]) -> f32 {
    let inter = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let union = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    if union == 0 { 1.0 } else { inter as f32 / union as f32 }
}

/// One text run on a `bg` fill at a logical origin: the calibration view of `probe_text`.
struct CalibrationText {
    text: SharedString,
    font: Font,
    size: f32,
    origin: (f32, f32),
    color: Rgb,
    bg: Rgb,
}

fn to_rgba(c: Rgb) -> gpui::Rgba {
    rgb(u32::from_be_bytes([0, c.0[0], c.0[1], c.0[2]]))
}

impl Render for CalibrationText {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().relative().bg(to_rgba(self.bg)).child(
            div()
                .absolute()
                .left(px(self.origin.0))
                .top(px(self.origin.1))
                .font(self.font.clone())
                .text_size(px(self.size))
                .text_color(to_rgba(self.color))
                .child(self.text.clone()),
        )
    }
}

/// Text placement for a calibration render.
#[derive(Clone, Debug)]
pub struct TextRun {
    pub text: String,
    pub font: Font,
    pub size: f32,
    /// Logical origin of the run's box, as laid out in the shot.
    pub origin: (f32, f32),
}

/// Chrome icons (`[icons]` SVG assets), each in a `size` px square of its fill with its box at a logical origin,
/// tinted its ink: the calibration view of [`Shot::icons_inked`].
struct CalibrationIcons {
    icons: Vec<CalibrationIcon>,
}

struct CalibrationIcon {
    icon: Icon,
    at: Rect,
    ink: Rgb,
    fill: Rgb,
}

impl Render for CalibrationIcons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().relative().children(self.icons.iter().map(|i| {
            div()
                .absolute()
                .left(px(i.at.x))
                .top(px(i.at.y))
                .size(px(i.at.w))
                .bg(to_rgba(i.fill))
                .child(svg().path(i.icon.path()).size(px(i.at.w)).text_color(to_rgba(i.ink)))
        }))
    }
}

/// Renders `run` in `color` on `bg` in a hidden window of `shot`'s size and scale (same sub-pixel phase): the
/// reference raster for `probe_text`/`probe_glyph`/`probe_weight`.
pub fn calibrate_text(shot: &Shot, run: &TextRun, color: Rgb, bg: Rgb) -> RgbaImage {
    let view = CalibrationText {
        text: run.text.clone().into(),
        font: run.font.clone(),
        size: run.size,
        origin: run.origin,
        color,
        bg,
    };
    calibrate(shot, view)
}

fn calibrate<V: Render>(shot: &Shot, view: V) -> RgbaImage {
    // A shot without pixels has nothing to compare against: `skipped(backend)`.
    shot.pixels();
    let (mut cx, _) = new_context(shot.backend);
    let window = Driver::open_view(&mut cx, shot.logical, Rc::new(Cell::new(0)), |_, cx| cx.new(|_| view));
    cx.simulate_window_scale_factor_change(window, shot.scale);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.draw(cx).clear(cx);
        window.render_to_image()
    })
    .unwrap_or_else(|e| panic!("calibration window: {e:#}"))
    .unwrap_or_else(|e| panic!("calibration readback: {e:#}"))
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn harness_outline_coverage_tells_antialiased_from_aliased_ink() {
        let (bg, ink) = (Rgb([0, 0, 0]), Rgb([0xa4, 0xa4, 0xa4]));
        // A 4x4 solid square in an 8x8 image: every outline pixel is solid (pixelated).
        let mut aliased = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 0, 255]));
        for y in 2..6 {
            for x in 2..6 {
                aliased.put_pixel(x, y, Rgba([0xa4, 0xa4, 0xa4, 255]));
            }
        }
        assert_eq!(outline_coverage(&aliased, (0, 0, 8, 8), bg, ink), (12, 0));
        // The same square half a pixel off: its outline ring blends at half coverage, the corners at a quarter.
        let mut smooth = aliased.clone();
        for i in 1..7 {
            for (x, y) in [(i, 1), (i, 6), (1, i), (6, i)] {
                let corner = (x == 1 || x == 6) && (y == 1 || y == 6);
                let v = if corner { 0x29 } else { 0x52 };
                smooth.put_pixel(x, y, Rgba([v, v, v, 255]));
            }
        }
        assert_eq!(outline_coverage(&smooth, (0, 0, 8, 8), bg, ink), (20, 20));
        // Pixels outside `rect` do not count, and the rect's border is open.
        assert_eq!(outline_coverage(&aliased, (2, 2, 6, 6), bg, ink), (12, 0));
    }

    #[test]
    fn harness_hairline_coverage_counts_solid_and_partial_pixels() {
        let (bg, line) = (Rgb([0, 0, 0]), Rgb([0x1c, 0x1c, 0x1c]));
        let solid = [bg, bg, bg, line, bg, bg, bg];
        assert!((hairline_coverage(&solid, line, bg, bg) - 1.0).abs() < 0.01);
        let half = Rgb([0x0e, 0x0e, 0x0e]);
        let blurred = [bg, bg, half, half, bg, bg, bg];
        assert!((hairline_coverage(&blurred, line, bg, bg) - 1.0).abs() < 0.05);
        assert!(hairline_coverage(&[bg; 7], line, bg, bg) < 0.1);
        // Two different fills meeting with no line between them: no coverage.
        let fill = Rgb([0x1a, 0x1a, 0x1a]);
        assert!(hairline_coverage(&[fill, fill, fill, fill, bg, bg, bg], line, fill, bg) < 0.1);
    }

    #[test]
    fn harness_text_fit_tells_fg_from_fg_strong() {
        let bg = Rgb([0, 0, 0]);
        let (fg, fg_strong) = (Rgb([0xd0, 0xd0, 0xd0]), Rgb([0xf0, 0xf0, 0xf0]));
        let paint = |token: Rgb| {
            RgbaImage::from_fn(4, 1, move |x, _| {
                let a = [1.0f32, 0.5, 0.25, 0.0][x as usize];
                let v = (a * token.0[0] as f32).round() as u8;
                Rgba([v, v, v, 255])
            })
        };
        let reference = paint(fg);
        let ok = text_fit(&paint(fg), &reference, (0, 0, 4, 1), bg, fg, 2);
        assert_eq!((ok.samples, ok.within), (3, 3));
        assert!((ok.max_alpha - 1.0).abs() < f32::EPSILON);
        let wrong = text_fit(&paint(fg_strong), &reference, (0, 0, 4, 1), bg, fg, 2);
        assert!(wrong.within_fraction() < 0.95, "{wrong:?}");
        assert_eq!(text_fit(&reference, &reference, (0, 0, 4, 1), bg, bg, 2).samples, 0);
    }

    #[test]
    fn harness_iou_and_ink() {
        assert_eq!(iou(&[true, true, false], &[true, false, false]), 0.5);
        assert_eq!(iou(&[false], &[false]), 1.0);
        let image = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 255])
            }
        });
        assert_eq!(ink_mask(&image, (0, 0, 2, 1), Rgb([0, 0, 0])), vec![true, false]);
        assert!((ink_mass(&image, (0, 0, 2, 1), Rgb([0, 0, 0])) - 1.0).abs() < f32::EPSILON);
    }
}
