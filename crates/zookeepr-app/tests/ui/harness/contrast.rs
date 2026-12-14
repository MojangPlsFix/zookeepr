//! WCAG 2.1 relative luminance and contrast ratio (https://www.w3.org/TR/WCAG21/#dfn-contrast-ratio), for the
//! `a11y` method (TEST-PLAN §3.6): token pairs (unit) and measured contrast from a shot (gpu).

use super::{ids::Rect, render::Shot, spec::Rgb};

fn linear(channel: u8) -> f64 {
    let c = channel as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(c: Rgb) -> f64 {
    0.2126 * linear(c.0[0]) + 0.7152 * linear(c.0[1]) + 0.0722 * linear(c.0[2])
}

pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

impl Shot {
    /// Contrast between the darkest and the brightest pixel in `region`: the measured text contrast of a run
    /// (ink against its fully covered background).
    pub fn measured_contrast(&self, region: Rect) -> f64 {
        let (x0, y0, x1, y1) = self.device_rect(region);
        let image = self.pixels();
        let mut lum: Vec<(f64, Rgb)> = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| {
                let c = Rgb::from_pixel(image.get_pixel(x, y));
                (relative_luminance(c), c)
            })
            .collect();
        lum.sort_by(|a, b| a.0.total_cmp(&b.0));
        match (lum.first(), lum.last()) {
            (Some(lo), Some(hi)) => contrast_ratio(lo.1, hi.1),
            _ => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Spec;

    #[test]
    fn harness_faint_is_icon_contrast_only() {
        // `faint` is allowed for icons (non-text ≥ 3:1) and never for text (≥ 4.5:1).
        let spec = Spec::get();
        let ratio = contrast_ratio(spec.color("faint"), spec.color("bg"));
        assert!(
            ratio >= spec.a11y.non_text_contrast_min && ratio < spec.a11y.text_contrast_min,
            "{ratio:.2}"
        );
    }

    #[test]
    fn harness_wcag_reference_values() {
        assert!((contrast_ratio(Rgb([0, 0, 0]), Rgb([255, 255, 255])) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(Rgb([7, 7, 7]), Rgb([7, 7, 7])) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn harness_contrast_matches_spec_measured_table() {
        // ui-spec [a11y.measured] lists the ratios computed from the tokens; the math must reproduce them.
        let spec = Spec::get();
        let measured = spec.raw["a11y"]["measured"].as_table().expect("[a11y.measured]");
        for (token, row) in measured {
            let fg = spec.colors.get(token).or_else(|| spec.status.get(token)).copied();
            let Some(fg) = fg else { continue };
            for (bg, value) in row.as_table().expect("measured row") {
                let Some(&bg_color) = spec.colors.get(bg) else { continue };
                let expected = value.as_float().expect("ratio");
                let got = contrast_ratio(fg, bg_color);
                assert!((got - expected).abs() < 0.01, "{token} on {bg}: {got:.2} != {expected}");
            }
        }
    }
}
