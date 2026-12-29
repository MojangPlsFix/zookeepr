//! The custom colour picker's colour: hue, saturation and value, and the hex field's text.

use super::{SV_HEIGHT, SV_WIDTH};

/// Hue (degrees, 0–360), saturation and value (0–1) of the custom colour picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn from_rgb(rgb: u32) -> Hsv {
        let [r, g, b] = [16, 8, 0].map(|shift| ((rgb >> shift) & 0xff) as f32 / 255.0);
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        let s = if max == 0.0 { 0.0 } else { d / max };
        Hsv { h, s, v: max }
    }

    pub fn to_rgb(self) -> u32 {
        let c = self.v * self.s;
        let x = c * (1.0 - ((self.h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match (self.h.rem_euclid(360.0) / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = self.v - c;
        let byte = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u32;
        byte(r) * 0x1_0000 + byte(g) * 0x100 + byte(b)
    }

    /// The SV ring's centre in the `SV_WIDTH`×`SV_HEIGHT` square.
    pub fn ring(self) -> (f32, f32) {
        (self.s * SV_WIDTH, (1.0 - self.v) * SV_HEIGHT)
    }

    /// The hue bar's centre on the strip, `SV_WIDTH` wide.
    pub fn bar(self) -> f32 {
        self.h / 360.0 * SV_WIDTH
    }
}

/// `#rrggbb` (lower case).
pub fn hex(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

/// `#rrggbb` or `rrggbb`, any case.
pub fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.trim().strip_prefix('#').unwrap_or(text.trim());
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
}
