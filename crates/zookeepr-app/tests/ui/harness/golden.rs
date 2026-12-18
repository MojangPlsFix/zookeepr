//! The `golden` method (TEST-PLAN §3.5, §5): perceptual diff against an approved baseline.
//!
//! The diff is a port of pixelmatch (https://github.com/mapbox/pixelmatch, ISC, © Mapbox): YIQ colour delta
//! with a threshold plus anti-aliasing detection. A result passes when the differing fraction is at most
//! `golden_max_diff_fraction` and the largest 8-connected cluster is at most `golden_max_cluster_px`.
//! Without an approved baseline (an `APPROVALS.toml` entry whose sha256 matches the file) the result is
//! `advisory` and never fails.

use std::path::PathBuf;

use image::{Rgba, RgbaImage};
use serde::Deserialize;

use super::{
    env_var, platform,
    render::Shot,
    spec::{Spec, sha256_hex},
    ui_dir,
};

fn rgb2y(p: [f64; 3]) -> f64 {
    p[0] * 0.29889531 + p[1] * 0.58662247 + p[2] * 0.11448223
}

fn rgb2i(p: [f64; 3]) -> f64 {
    p[0] * 0.59597799 - p[1] * 0.27417610 - p[2] * 0.32180189
}

fn rgb2q(p: [f64; 3]) -> f64 {
    p[0] * 0.21147017 - p[1] * 0.52261711 + p[2] * 0.31114694
}

/// RGB of a pixel blended onto white by its alpha (pixelmatch `blend`).
fn blended(p: &Rgba<u8>) -> [f64; 3] {
    let a = p.0[3] as f64 / 255.0;
    [0, 1, 2].map(|i| 255.0 + (p.0[i] as f64 - 255.0) * a)
}

/// pixelmatch `colorDelta`: squared YIQ distance, signed by brightness; `y_only` gives the brightness delta.
pub fn color_delta(a: &Rgba<u8>, b: &Rgba<u8>, y_only: bool) -> f64 {
    if a == b {
        return 0.0;
    }
    let (pa, pb) = (blended(a), blended(b));
    let y = rgb2y(pa) - rgb2y(pb);
    if y_only {
        return y;
    }
    let i = rgb2i(pa) - rgb2i(pb);
    let q = rgb2q(pa) - rgb2q(pb);
    let delta = 0.5053 * y * y + 0.299 * i * i + 0.1957 * q * q;
    if rgb2y(pa) > rgb2y(pb) { -delta } else { delta }
}

fn neighbours(x: u32, y: u32, w: u32, h: u32) -> (u32, u32, u32, u32) {
    (
        x.saturating_sub(1),
        y.saturating_sub(1),
        (x + 1).min(w - 1),
        (y + 1).min(h - 1),
    )
}

/// pixelmatch `hasManySiblings`: more than two identical neighbours.
fn has_many_siblings(img: &RgbaImage, x1: u32, y1: u32) -> bool {
    let (w, h) = img.dimensions();
    let (x0, y0, x2, y2) = neighbours(x1, y1, w, h);
    let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    let p = img.get_pixel(x1, y1);
    for x in x0..=x2 {
        for y in y0..=y2 {
            if (x, y) == (x1, y1) {
                continue;
            }
            if img.get_pixel(x, y) == p {
                zeroes += 1;
            }
            if zeroes > 2 {
                return true;
            }
        }
    }
    false
}

/// pixelmatch `antialiased`: whether the pixel at (x1, y1) of `img` is likely anti-aliasing.
pub fn antialiased(img: &RgbaImage, x1: u32, y1: u32, other: &RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    let (x0, y0, x2, y2) = neighbours(x1, y1, w, h);
    let mut zeroes = u32::from(x1 == x0 || x1 == x2 || y1 == y0 || y1 == y2);
    let (mut min, mut max) = (0.0, 0.0);
    let (mut min_at, mut max_at) = ((0, 0), (0, 0));
    let center = img.get_pixel(x1, y1);
    for x in x0..=x2 {
        for y in y0..=y2 {
            if (x, y) == (x1, y1) {
                continue;
            }
            let delta = color_delta(center, img.get_pixel(x, y), true);
            if delta == 0.0 {
                zeroes += 1;
                if zeroes > 2 {
                    return false;
                }
            } else if delta < min {
                min = delta;
                min_at = (x, y);
            } else if delta > max {
                max = delta;
                max_at = (x, y);
            }
        }
    }
    if min == 0.0 || max == 0.0 {
        return false;
    }
    (has_many_siblings(img, min_at.0, min_at.1) && has_many_siblings(other, min_at.0, min_at.1))
        || (has_many_siblings(img, max_at.0, max_at.1) && has_many_siblings(other, max_at.0, max_at.1))
}

/// Outcome of comparing two equally sized images.
#[derive(Clone, Debug)]
pub struct Diff {
    pub different: usize,
    pub antialiased: usize,
    pub total: usize,
    pub largest_cluster: usize,
    /// pixelmatch-style diff image: red = different, yellow = anti-aliasing, faded grey = equal.
    pub image: RgbaImage,
}

impl Diff {
    pub fn fraction(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.different as f64 / self.total as f64
        }
    }

    pub fn passes(&self, max_fraction: f64, max_cluster: usize) -> bool {
        self.fraction() <= max_fraction && self.largest_cluster <= max_cluster
    }
}

/// pixelmatch with anti-aliasing detection on, plus the 8-connected cluster size of differing pixels.
pub fn pixelmatch(a: &RgbaImage, b: &RgbaImage, threshold: f64) -> Diff {
    assert_eq!(a.dimensions(), b.dimensions(), "golden: image sizes differ");
    let (w, h) = a.dimensions();
    let max_delta = 35215.0 * threshold * threshold;
    let mut mask = vec![false; (w * h) as usize];
    let mut out = RgbaImage::new(w, h);
    let (mut different, mut aa) = (0, 0);
    for y in 0..h {
        for x in 0..w {
            let (pa, pb) = (a.get_pixel(x, y), b.get_pixel(x, y));
            let delta = color_delta(pa, pb, false);
            if delta.abs() > max_delta {
                if antialiased(a, x, y, b) || antialiased(b, x, y, a) {
                    aa += 1;
                    out.put_pixel(x, y, Rgba([255, 255, 0, 255]));
                } else {
                    different += 1;
                    mask[(y * w + x) as usize] = true;
                    out.put_pixel(x, y, Rgba([255, 0, 0, 255]));
                }
            } else {
                let v = (255.0 + (rgb2y(blended(pa)) - 255.0) * 0.1) as u8;
                out.put_pixel(x, y, Rgba([v, v, v, 255]));
            }
        }
    }
    Diff {
        different,
        antialiased: aa,
        total: (w * h) as usize,
        largest_cluster: largest_cluster(&mask, w, h),
        image: out,
    }
}

/// Size of the largest 8-connected component of `mask` (row-major, `w`×`h`).
pub fn largest_cluster(mask: &[bool], w: u32, h: u32) -> usize {
    let mut seen = vec![false; mask.len()];
    let mut largest = 0;
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut size = 0;
        while let Some(i) = stack.pop() {
            size += 1;
            let (x, y) = ((i as u32 % w) as i64, (i as u32 / w) as i64);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let n = (ny as u32 * w + nx as u32) as usize;
                    if mask[n] && !seen[n] {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        largest = largest.max(size);
    }
    largest
}

/// One `[[approval]]` of `golden/APPROVALS.toml`.
#[derive(Clone, Debug, Deserialize)]
pub struct Approval {
    pub scenario: String,
    pub platform: String,
    pub scale: f32,
    pub sha256: String,
    pub approved_by: String,
    pub date: String,
    pub decision: String,
}

#[derive(Debug, Default, Deserialize)]
struct Approvals {
    #[serde(default)]
    approval: Vec<Approval>,
}

pub fn golden_dir() -> PathBuf {
    ui_dir().join("golden")
}

pub fn approvals() -> Vec<Approval> {
    let path = golden_dir().join("APPROVALS.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    toml::from_str::<Approvals>(&text)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .approval
}

/// The result of a golden check.
#[derive(Clone, Debug, PartialEq)]
pub enum GoldenOutcome {
    Pass,
    /// No approved baseline, or a non-gating backend: shown in the report, never failing.
    Advisory(String),
}

/// Whether `ZOOKEEPR_TEST_UI_GOLDEN_UPDATE` (`all` or a comma list of scenario ids) selects `scenario`.
pub fn update_selected(scenario: &str) -> bool {
    env_var("ZOOKEEPR_TEST_UI_GOLDEN_UPDATE").is_some_and(|list| {
        list.split(',')
            .map(str::trim)
            .any(|s| s == "all" || s == "--all" || s == scenario)
    })
}

/// Scenarios whose frames cannot be approved yet, with why (DECISIONS "s4 goldens wait for the skills mockup"): no
/// pending candidate is written for them and their golden stays advisory, so `just ui-golden-approve` has nothing
/// to promote.
pub const NOT_APPROVABLE: [(&str, &str); 2] = [
    ("s4-skills", "docs/mockups/skills-page.html is not final"),
    ("s4-skills-installed", "docs/mockups/skills-page.html is not final"),
];

/// Why `scenario`'s golden cannot be approved yet, if it cannot.
pub fn not_approvable(scenario: &str) -> Option<&'static str> {
    NOT_APPROVABLE
        .iter()
        .find(|(id, _)| *id == scenario)
        .map(|(_, why)| *why)
}

/// Gating backend for `linux` baselines: lavapipe (Vulkan). Other backends compare and report advisory.
fn gating_backend(adapter: &str) -> bool {
    platform() != "linux" || adapter.to_lowercase().contains("(vulkan)")
}

impl Shot {
    /// Compares this shot with its approved baseline `golden/<platform>/<scenario>@<scale>.png`.
    pub fn golden(&self) -> GoldenOutcome {
        let image = self.pixels();
        let file = self.file_name();
        if let Some(why) = not_approvable(&self.scenario) {
            let message = format!("not approvable: {why}");
            super::report::advisory(&message);
            return GoldenOutcome::Advisory(message);
        }
        if update_selected(&self.scenario) {
            let pending = golden_dir().join("pending").join(platform());
            std::fs::create_dir_all(&pending).unwrap_or_else(|e| panic!("create {}: {e}", pending.display()));
            image
                .save(pending.join(&file))
                .unwrap_or_else(|e| panic!("write pending golden {file}: {e}"));
        }
        let baseline_path = golden_dir().join(platform()).join(&file);
        let outcome = match std::fs::read(&baseline_path) {
            Err(_) => GoldenOutcome::Advisory(format!("unapproved: no baseline {file}")),
            Ok(bytes) => {
                let sha = sha256_hex(&bytes);
                let approvals = approvals();
                let approved = approvals.iter().any(|a| {
                    a.scenario == self.scenario
                        && a.platform == platform()
                        && a.scale == self.scale
                        && a.sha256 == sha
                        && a.approved_by == "user"
                });
                if !approved {
                    GoldenOutcome::Advisory(format!("unapproved: {file} has no matching APPROVALS.toml entry"))
                } else {
                    let baseline = image::load_from_memory(&bytes)
                        .unwrap_or_else(|e| panic!("decode {file}: {e}"))
                        .to_rgba8();
                    let limits = &Spec::get().limits;
                    let diff = pixelmatch(&baseline, image, limits.golden_yiq_threshold);
                    super::report::golden_diff(self, &diff);
                    let approval = approvals
                        .iter()
                        .find(|a| a.sha256 == sha)
                        .map(|a| format!("approved {} ({})", a.date, a.decision))
                        .unwrap_or_default();
                    let message = format!(
                        "{file} [{approval}]: {:.4} % different ({} anti-aliased ignored), largest cluster {} px",
                        diff.fraction() * 100.0,
                        diff.antialiased,
                        diff.largest_cluster
                    );
                    if diff.passes(limits.golden_max_diff_fraction, limits.golden_max_cluster_px) {
                        GoldenOutcome::Pass
                    } else if gating_backend(&self.adapter) {
                        panic!("golden mismatch: {message}");
                    } else {
                        GoldenOutcome::Advisory(format!("non-gating backend {}: {message}", self.adapter))
                    }
                }
            }
        };
        if let GoldenOutcome::Advisory(message) = &outcome {
            super::report::advisory(message);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, v: u8) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([v, v, v, 255]))
    }

    #[test]
    fn harness_pixelmatch_identical_and_block_change() {
        let a = solid(16, 16, 0);
        let same = pixelmatch(&a, &a, 0.1);
        assert_eq!((same.different, same.largest_cluster), (0, 0));
        let mut b = a.clone();
        for y in 4..8 {
            for x in 4..8 {
                b.put_pixel(x, y, Rgba([240, 240, 240, 255]));
            }
        }
        let diff = pixelmatch(&a, &b, 0.1);
        assert_eq!(diff.largest_cluster, diff.different);
        assert!(diff.different >= 4, "a 4x4 block change must count: {diff:?}");
        assert!(
            !diff.passes(0.001, 64),
            "{} of 256 pixels differ, over 0.1 %",
            diff.different
        );
    }

    #[test]
    fn harness_pixelmatch_threshold_ignores_tiny_deltas() {
        let (a, b) = (solid(8, 8, 100), solid(8, 8, 101));
        assert_eq!(pixelmatch(&a, &b, 0.1).different, 0);
    }

    #[test]
    fn harness_cluster_is_8_connected() {
        // Diagonal pixels join; a separate pixel does not.
        let mask = [
            true, false, false, false, true, false, false, false, false, false, false, false, false, false, false, true,
        ];
        assert_eq!(largest_cluster(&mask, 4, 4), 2);
    }

    #[test]
    fn harness_color_delta_sign_and_zero() {
        let (black, white) = (Rgba([0, 0, 0, 255]), Rgba([255, 255, 255, 255]));
        assert_eq!(color_delta(&black, &black, false), 0.0);
        assert!(color_delta(&white, &black, false) < 0.0);
        assert!(color_delta(&black, &white, false) > 0.0);
        // Black ↔ white is pure luma: 0.5053 × 255².
        assert!((color_delta(&white, &black, false).abs() - 0.5053 * 255.0 * 255.0).abs() < 1.0);
    }
}
