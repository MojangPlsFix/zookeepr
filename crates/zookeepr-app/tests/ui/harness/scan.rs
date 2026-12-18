//! The `scan` method (TEST-PLAN §3.2): every pixel of a region is an allowed colour or a documented blend, plus
//! detectors for forbidden patterns (accent bars, hues, gradients, shadows).

use std::collections::HashMap;

use image::RgbaImage;

use super::{
    ids::Rect,
    render::Shot,
    spec::{Rgb, Spec},
};

/// Device-pixel rect `(x0, y0, x1, y1)`, exclusive.
pub type DeviceRect = (u32, u32, u32, u32);

/// Euclidean RGB distance from `p` to the segment `a`–`b`.
pub fn distance_to_segment(p: Rgb, a: Rgb, b: Rgb) -> f32 {
    let f = |c: Rgb| [c.0[0] as f32, c.0[1] as f32, c.0[2] as f32];
    let (p, a, b) = (f(p), f(a), f(b));
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let len2 = ab.iter().map(|v| v * v).sum::<f32>();
    let t = if len2 == 0.0 {
        0.0
    } else {
        (ap.iter().zip(&ab).map(|(x, y)| x * y).sum::<f32>() / len2).clamp(0.0, 1.0)
    };
    (0..3).map(|i| (a[i] + t * ab[i] - p[i]).powi(2)).sum::<f32>().sqrt()
}

/// Whether `p` is an allowed colour (± `tolerance` per channel) or within `blend` of a blend of two of them.
pub fn explained(p: Rgb, allowed: &[Rgb], tolerance: u8, blend: f32) -> bool {
    allowed.iter().any(|&a| p.max_channel_delta(a) <= tolerance)
        || allowed
            .iter()
            .enumerate()
            .any(|(i, &a)| allowed[i + 1..].iter().any(|&b| distance_to_segment(p, a, b) <= blend))
}

/// Offending pixels of a scan: the first 20 and the total count.
#[derive(Debug, Default)]
pub struct ScanFailures {
    pub first: Vec<(u32, u32, Rgb)>,
    pub count: usize,
    /// Every offending pixel's position, for the report heat-map.
    pub all: Vec<(u32, u32)>,
}

/// Scans `rect` of `image`; `exclude` rects (swatches, glyph boxes) are skipped first.
pub fn scan(
    image: &RgbaImage,
    rect: DeviceRect,
    allowed: &[Rgb],
    exclude: &[DeviceRect],
    tolerance: u8,
    blend: f32,
) -> ScanFailures {
    let mut failures = ScanFailures::default();
    let (x0, y0, x1, y1) = rect;
    // A frame paints few distinct colours (fills and the blends of anti-aliased edges): each is judged once.
    let mut verdicts: HashMap<Rgb, bool> = HashMap::new();
    let mut last: Option<(Rgb, bool)> = None;
    for y in y0..y1.min(image.height()) {
        for x in x0..x1.min(image.width()) {
            if exclude
                .iter()
                .any(|&(ex0, ey0, ex1, ey1)| x >= ex0 && x < ex1 && y >= ey0 && y < ey1)
            {
                continue;
            }
            let p = Rgb::from_pixel(image.get_pixel(x, y));
            let ok = match last {
                Some((q, ok)) if q == p => ok,
                _ => *verdicts
                    .entry(p)
                    .or_insert_with(|| explained(p, allowed, tolerance, blend)),
            };
            last = Some((p, ok));
            if !ok {
                failures.count += 1;
                failures.all.push((x, y));
                if failures.first.len() < 20 {
                    failures.first.push((x, y, p));
                }
            }
        }
    }
    failures
}

/// Flat runs of ≥ 3×3 device px of one forbidden colour (the last classification step of TEST-PLAN §3.2).
pub fn forbidden_fills(image: &RgbaImage, rect: DeviceRect, forbidden: &[Rgb]) -> Vec<(u32, u32, Rgb)> {
    let (x0, y0, x1, y1) = rect;
    let (x1, y1) = (x1.min(image.width()), y1.min(image.height()));
    let mut hits = Vec::new();
    for y in y0..y1.saturating_sub(2) {
        for x in x0..x1.saturating_sub(2) {
            let p = Rgb::from_pixel(image.get_pixel(x, y));
            if !forbidden.contains(&p) {
                continue;
            }
            let flat = (0..3).all(|dy| (0..3).all(|dx| Rgb::from_pixel(image.get_pixel(x + dx, y + dy)) == p));
            if flat {
                hits.push((x, y, p));
            }
        }
    }
    hits
}

/// Vertical bars ≥ 2 px wide and ≥ 50 % of the row height, differing from `fill`, within 6 px of either side.
pub fn accent_bars(image: &RgbaImage, row: DeviceRect, fill: Rgb, tolerance: u8, scale: f32) -> Vec<u32> {
    let (x0, y0, x1, y1) = row;
    let band = (6.0 * scale).ceil() as u32;
    let height = y1.saturating_sub(y0);
    let columns: Vec<u32> = (x0..(x0 + band).min(x1))
        .chain(x1.saturating_sub(band).max(x0)..x1)
        .collect();
    let differs = |x: u32| {
        (y0..y1)
            .filter(|&y| Rgb::from_pixel(image.get_pixel(x, y)).max_channel_delta(fill) > tolerance)
            .count() as u32
            * 2
            >= height
    };
    let bars: Vec<u32> = columns.iter().copied().filter(|&x| differs(x)).collect();
    bars.windows(2).filter(|w| w[1] == w[0] + 1).map(|w| w[0]).collect()
}

/// Pixels whose max − min channel exceeds `chroma_max`, outside `exclude`.
pub fn hued(image: &RgbaImage, rect: DeviceRect, exclude: &[DeviceRect], chroma_max: u8) -> Vec<(u32, u32, Rgb)> {
    let (x0, y0, x1, y1) = rect;
    let mut hits = Vec::new();
    for y in y0..y1.min(image.height()) {
        for x in x0..x1.min(image.width()) {
            if exclude.iter().any(|&(a, b, c, d)| x >= a && x < c && y >= b && y < d) {
                continue;
            }
            let p = Rgb::from_pixel(image.get_pixel(x, y));
            let (max, min) = (
                p.0.iter().max().copied().unwrap_or(0),
                p.0.iter().min().copied().unwrap_or(0),
            );
            if max - min > chroma_max {
                hits.push((x, y, p));
            }
        }
    }
    hits
}

/// Runs longer than 16 px with ≥ 4 distinct, monotonically changing values (rows and columns), outside `exclude`.
pub fn gradients(image: &RgbaImage, rect: DeviceRect, exclude: &[DeviceRect]) -> Vec<(u32, u32)> {
    let (x0, y0, x1, y1) = rect;
    let (x1, y1) = (x1.min(image.width()), y1.min(image.height()));
    let excluded = |x: u32, y: u32| exclude.iter().any(|&(a, b, c, d)| x >= a && x < c && y >= b && y < d);
    let luma = |x: u32, y: u32| image.get_pixel(x, y).0[..3].iter().map(|&c| c as u32).sum::<u32>();
    let mut hits = Vec::new();
    let mut check_line = |points: Vec<(u32, u32)>| {
        let mut start = 0;
        while start < points.len() {
            let mut end = start + 1;
            let mut direction = 0i64;
            let mut distinct = 1;
            while end < points.len() && !excluded(points[end].0, points[end].1) {
                let (a, b) = (
                    luma(points[end - 1].0, points[end - 1].1) as i64,
                    luma(points[end].0, points[end].1) as i64,
                );
                let step = (b - a).signum();
                if step != 0 {
                    if direction != 0 && step != direction {
                        break;
                    }
                    direction = step;
                    distinct += 1;
                }
                end += 1;
            }
            if end - start > 16 && distinct >= 4 {
                hits.push(points[start]);
            }
            start = end;
        }
    };
    for y in y0..y1 {
        check_line((x0..x1).map(|x| (x, y)).collect());
    }
    for x in x0..x1 {
        check_line((y0..y1).map(|y| (x, y)).collect());
    }
    hits
}

impl Shot {
    /// Every pixel of `region` (logical; the window when `None`) is in `allowed` or a blend of two of them.
    pub fn scan_region(&self, region: Option<Rect>, allowed: &[Rgb], exclude_ids: &[&str]) {
        let spec = Spec::get();
        let rect = self.device_rect(region.unwrap_or_else(|| self.window_rect()));
        let exclude: Vec<DeviceRect> = exclude_ids
            .iter()
            .map(|id| self.device_rect(self.bounds_of(id)))
            .collect();
        let failures = scan(
            self.pixels(),
            rect,
            allowed,
            &exclude,
            spec.limits.probe_channel_tolerance,
            spec.limits.scan_blend_distance,
        );
        super::report::scan_heatmap(self, &failures.all);
        assert!(
            failures.count == 0,
            "{}: {} pixels outside {:?} (first: {:?})",
            self.scenario,
            failures.count,
            allowed.iter().map(|c| c.hex()).collect::<Vec<_>>(),
            failures.first
        );
        let forbidden = forbidden_fills(self.pixels(), rect, &spec.forbidden);
        assert!(
            forbidden.is_empty(),
            "{}: forbidden flat fills: {:?}",
            self.scenario,
            &forbidden[..forbidden.len().min(20)]
        );
    }

    /// `only_tokens`: `[colors]` + `[status]` + the region's documented extras.
    pub fn only_tokens(&self, region: Option<Rect>, extras: &[Rgb], exclude_ids: &[&str]) {
        let spec = Spec::get();
        let mut allowed: Vec<Rgb> = spec
            .colors
            .iter()
            .filter(|(name, _)| name.as_str() != "picker_handle")
            .map(|(_, c)| *c)
            .collect();
        allowed.extend(spec.status.values().copied());
        allowed.extend_from_slice(extras);
        allowed.sort_by_key(|c| c.0);
        allowed.dedup();
        self.scan_region(region, &allowed, exclude_ids);
    }

    /// `no_accent_bar(row_id)` (R1, D27). A list's scrollbar thumb over the row's end (ui-spec `[metrics.scrollbar]`)
    /// is no accent: the row is scanned up to its track.
    pub fn no_accent_bar(&self, row_id: &str, fill: Rgb) {
        let mut row = self.bounds_of(row_id);
        let track = 2.0 * crate::layout::metric("scrollbar", "inset");
        for thumb in self.ids.iter().filter(|b| b.id.ends_with(".scrollbar.thumb")) {
            let t = thumb.bounds;
            if t.x < row.right() && t.right() > row.x && t.y < row.bottom() && t.bottom() > row.y {
                row.w = row.w.min(t.x - track / 2.0 - row.x);
            }
        }
        let rect = self.device_rect(row);
        let bars = accent_bars(
            self.pixels(),
            rect,
            fill,
            Spec::get().limits.probe_channel_tolerance,
            self.scale,
        );
        assert!(
            bars.is_empty(),
            "{}: accent bar at device x {bars:?} in {row_id}",
            self.scenario
        );
    }

    /// `no_hue(region, except_ids)`: max − min channel ≤ `chroma_neutral_max` outside the exempt ids.
    pub fn no_hue(&self, region: Option<Rect>, except_ids: &[&str]) {
        let rect = self.device_rect(region.unwrap_or_else(|| self.window_rect()));
        let exclude: Vec<DeviceRect> = except_ids
            .iter()
            .map(|id| self.device_rect(self.bounds_of(id)))
            .collect();
        let hits = hued(self.pixels(), rect, &exclude, Spec::get().limits.chroma_neutral_max);
        assert!(
            hits.is_empty(),
            "{}: hued pixels: {:?}",
            self.scenario,
            &hits[..hits.len().min(20)]
        );
    }

    /// `no_gradient(region)` outside the exempt ids (glyph boxes, the colour picker).
    pub fn no_gradient(&self, region: Option<Rect>, except_ids: &[&str]) {
        let rect = self.device_rect(region.unwrap_or_else(|| self.window_rect()));
        let exclude: Vec<DeviceRect> = except_ids
            .iter()
            .map(|id| self.device_rect(self.bounds_of(id)))
            .collect();
        let hits = gradients(self.pixels(), rect, &exclude);
        assert!(
            hits.is_empty(),
            "{}: gradient runs start at {:?}",
            self.scenario,
            &hits[..hits.len().min(20)]
        );
    }

    /// `no_shadow(id)`: the 12 px band outside `id` equals `base` × (1 − `dim`) (`dim` = `scrim_opacity` for
    /// scrimmed overlays, 0 for popovers), except the ids whose state legitimately changed.
    pub fn no_shadow(&self, id: &str, base: &Shot, dim: f32, except_ids: &[&str]) {
        let tol = Spec::get().limits.probe_channel_tolerance;
        let (x0, y0, x1, y1) = self.device_rect(self.bounds_of(id));
        let band = (12.0 * self.scale).ceil() as u32;
        let image = self.pixels();
        let base_image = base.pixels();
        let exclude: Vec<DeviceRect> = except_ids.iter().map(|e| self.device_rect(self.bounds_of(e))).collect();
        let (w, h) = image.dimensions();
        let mut bad = Vec::new();
        for y in y0.saturating_sub(band)..(y1 + band).min(h) {
            for x in x0.saturating_sub(band)..(x1 + band).min(w) {
                let inside = x >= x0 && x < x1 && y >= y0 && y < y1;
                if inside || exclude.iter().any(|&(a, b, c, d)| x >= a && x < c && y >= b && y < d) {
                    continue;
                }
                let b = Rgb::from_pixel(base_image.get_pixel(x, y));
                let expected = Rgb(b.0.map(|c| (c as f32 * (1.0 - dim)).round() as u8));
                let got = Rgb::from_pixel(image.get_pixel(x, y));
                if got.max_channel_delta(expected) > tol && bad.len() < 20 {
                    bad.push((x, y, got, expected));
                }
            }
        }
        assert!(bad.is_empty(), "{}: shadow around {id}: {bad:?}", self.scenario);
    }
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    fn solid(w: u32, h: u32, c: Rgb) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([c.0[0], c.0[1], c.0[2], 255]))
    }

    #[test]
    fn harness_scan_accepts_tokens_and_their_blends() {
        let (bg, fg) = (Rgb([0, 0, 0]), Rgb([0xd0, 0xd0, 0xd0]));
        let mut image = solid(4, 1, bg);
        image.put_pixel(1, 0, Rgba([0xd0, 0xd0, 0xd0, 255]));
        image.put_pixel(2, 0, Rgba([0x68, 0x68, 0x68, 255]));
        assert_eq!(scan(&image, (0, 0, 4, 1), &[bg, fg], &[], 1, 2.5).count, 0);
        image.put_pixel(3, 0, Rgba([0x40, 0x00, 0x00, 255]));
        let failures = scan(&image, (0, 0, 4, 1), &[bg, fg], &[], 1, 2.5);
        assert_eq!((failures.count, failures.first[0].0), (1, 3));
        assert_eq!(scan(&image, (0, 0, 4, 1), &[bg, fg], &[(3, 0, 4, 1)], 1, 2.5).count, 0);
    }

    #[test]
    fn harness_forbidden_needs_a_flat_3x3_run() {
        let forbidden = Rgb([0x0c, 0x0c, 0x0c]);
        let mut image = solid(5, 5, Rgb([0, 0, 0]));
        image.put_pixel(2, 2, Rgba([0x0c, 0x0c, 0x0c, 255]));
        assert!(forbidden_fills(&image, (0, 0, 5, 5), &[forbidden]).is_empty());
        let image = solid(5, 5, forbidden);
        assert!(!forbidden_fills(&image, (0, 0, 5, 5), &[forbidden]).is_empty());
    }

    #[test]
    fn harness_detects_accent_bar_hue_and_gradient() {
        let fill = Rgb([0x1a, 0x1a, 0x1a]);
        let mut row = solid(40, 10, fill);
        assert!(accent_bars(&row, (0, 0, 40, 10), fill, 1, 1.0).is_empty());
        for y in 0..10 {
            for x in 1..3 {
                row.put_pixel(x, y, Rgba([0x3b, 0x8e, 0xea, 255]));
            }
        }
        assert!(!accent_bars(&row, (0, 0, 40, 10), fill, 1, 1.0).is_empty());
        assert!(!hued(&row, (0, 0, 40, 10), &[], 8).is_empty());
        assert!(hued(&row, (0, 0, 40, 10), &[(0, 0, 3, 10)], 8).is_empty());

        let ramp = RgbaImage::from_fn(32, 1, |x, _| Rgba([x as u8 * 4, x as u8 * 4, x as u8 * 4, 255]));
        assert!(!gradients(&ramp, (0, 0, 32, 1), &[]).is_empty());
        assert!(gradients(&solid(32, 32, fill), (0, 0, 32, 32), &[]).is_empty());
    }

    #[test]
    fn harness_segment_distance() {
        let (a, b) = (Rgb([0, 0, 0]), Rgb([100, 100, 100]));
        assert!(distance_to_segment(Rgb([50, 50, 50]), a, b) < 0.01);
        assert!((distance_to_segment(Rgb([0, 0, 10]), a, a) - 10.0).abs() < 0.01);
    }
}
