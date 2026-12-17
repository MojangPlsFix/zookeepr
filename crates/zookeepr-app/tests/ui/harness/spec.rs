//! `Spec::get()`: typed values from `docs/ui/ui-spec.toml` (TEST-PLAN §2.1). Tests never hard-code a colour,
//! size, timing or tolerance; they read them here.

use std::{collections::BTreeMap, path::PathBuf, sync::LazyLock};

use serde::Deserialize;
use sha2::{Digest as _, Sha256};

/// Lower-case hex sha256 of `bytes` (spec hash, golden approvals).
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// An sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    /// Parses `#rrggbb`.
    pub fn parse(hex: &str) -> Option<Rgb> {
        let hex = hex.strip_prefix('#')?;
        if hex.len() != 6 {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Rgb([channel(0)?, channel(2)?, channel(4)?]))
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2])
    }

    /// Largest per-channel difference.
    pub fn max_channel_delta(self, other: Rgb) -> u8 {
        (0..3).map(|i| self.0[i].abs_diff(other.0[i])).max().unwrap_or(0)
    }

    pub fn from_pixel(pixel: &image::Rgba<u8>) -> Rgb {
        Rgb([pixel.0[0], pixel.0[1], pixel.0[2]])
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.hex())
    }
}

/// `[limits]` harness tolerances and budgets (TEST-PLAN §4).
#[derive(Clone, Debug, Deserialize)]
pub struct Limits {
    pub probe_channel_tolerance: u8,
    pub text_fit_residual: u8,
    pub text_min_coverage: f32,
    pub layout_tolerance_px: f32,
    pub scan_blend_distance: f32,
    pub chroma_neutral_max: u8,
    pub golden_yiq_threshold: f64,
    pub golden_max_diff_fraction: f64,
    pub golden_max_cluster_px: usize,
    pub max_test_ms: u64,
    pub idle_app_timers: u32,
}

/// `[type]` values the harness needs.
#[derive(Clone, Debug, Deserialize)]
pub struct TypeSpec {
    pub ui: String,
    pub mono: String,
    pub icon: String,
    pub sizes: Vec<f32>,
    pub terminal_size: f32,
}

/// `[metrics.terminal]` cell values the harness needs (JetBrains Mono at `type.terminal_size`, scale 1).
#[derive(Clone, Debug, Deserialize)]
pub struct TerminalSpec {
    pub cell_width: f32,
    pub cell_height: f32,
    pub baseline: f32,
}

/// `[a11y]` values the harness needs.
#[derive(Clone, Debug, Deserialize)]
pub struct A11y {
    pub text_contrast_min: f64,
    pub non_text_contrast_min: f64,
    pub scales: Vec<f32>,
}

pub struct Spec {
    /// `[colors]` hex entries by token name.
    pub colors: BTreeMap<String, Rgb>,
    /// `[status.<name>].color` by status name.
    pub status: BTreeMap<String, Rgb>,
    /// `colors.forbidden`.
    pub forbidden: Vec<Rgb>,
    pub limits: Limits,
    pub type_: TypeSpec,
    pub terminal: TerminalSpec,
    pub a11y: A11y,
    /// sha256 of the spec file, for the report header.
    pub sha256: String,
    /// The whole file, for values without a typed field yet.
    pub raw: toml::Table,
}

pub fn spec_path() -> PathBuf {
    super::repo_root().join("docs/ui/ui-spec.toml")
}

impl Spec {
    pub fn get() -> &'static Spec {
        static SPEC: LazyLock<Spec> = LazyLock::new(|| {
            let path = spec_path();
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            Spec::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        });
        &SPEC
    }

    pub fn parse(text: &str) -> Result<Spec, String> {
        let raw: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        let table = |key: &str| {
            raw.get(key)
                .and_then(toml::Value::as_table)
                .ok_or(format!("missing [{key}]"))
        };
        let colors_table = table("colors")?;
        let colors = colors_table
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), Rgb::parse(value.as_str()?)?)))
            .collect();
        let forbidden = colors_table
            .get("forbidden")
            .and_then(toml::Value::as_array)
            .map(|list| list.iter().filter_map(|v| Rgb::parse(v.as_str()?)).collect())
            .unwrap_or_default();
        let status = table("status")?
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), Rgb::parse(value.as_table()?.get("color")?.as_str()?)?)))
            .collect();
        let typed = |key: &str| -> Result<toml::Value, String> { Ok(toml::Value::Table(table(key)?.clone())) };
        let limits: Limits = typed("limits")?
            .try_into()
            .map_err(|e: toml::de::Error| format!("[limits]: {e}"))?;
        let type_: TypeSpec = typed("type")?
            .try_into()
            .map_err(|e: toml::de::Error| format!("[type]: {e}"))?;
        let a11y: A11y = typed("a11y")?
            .try_into()
            .map_err(|e: toml::de::Error| format!("[a11y]: {e}"))?;
        let terminal: TerminalSpec = table("metrics")?
            .get("terminal")
            .cloned()
            .ok_or("missing [metrics.terminal]")?
            .try_into()
            .map_err(|e: toml::de::Error| format!("[metrics.terminal]: {e}"))?;
        let sha256 = sha256_hex(text.as_bytes());
        Ok(Spec {
            colors,
            status,
            forbidden,
            limits,
            type_,
            terminal,
            a11y,
            sha256,
            raw,
        })
    }

    /// A `[colors]` token; panics on an unknown name, so a typo never passes silently.
    pub fn color(&self, token: &str) -> Rgb {
        *self
            .colors
            .get(token)
            .unwrap_or_else(|| panic!("ui-spec has no colors.{token}"))
    }

    /// A numeric `[motion]` token; panics on an unknown name.
    pub fn motion_value(&self, key: &str) -> f32 {
        let value = self
            .raw
            .get("motion")
            .and_then(|m| m.get(key))
            .unwrap_or_else(|| panic!("ui-spec has no motion.{key}"));
        value
            .as_float()
            .or_else(|| value.as_integer().map(|i| i as f64))
            .unwrap_or_else(|| panic!("motion.{key} is not a number")) as f32
    }

    /// The terminal cell height in logical px at the default font: `metrics.terminal.cell_height` (the font's
    /// natural line height, AC-TYPE-10).
    pub fn terminal_line_px(&self) -> f32 {
        self.terminal.cell_height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_spec_loads_tokens_and_limits() {
        let spec = Spec::get();
        assert_eq!(spec.color("bg"), Rgb([0, 0, 0]));
        assert!(spec.colors.contains_key("fg_strong"));
        assert!(!spec.forbidden.is_empty());
        assert!(spec.status.contains_key("blocked"));
        assert!(spec.limits.probe_channel_tolerance <= 2);
        assert!(spec.a11y.scales.contains(&1.0));
        assert_eq!(spec.sha256.len(), 64);
    }

    /// `metrics.terminal` is what the app computes for the default font (AC-TYPE-10).
    #[test]
    fn harness_terminal_cell_matches_the_app_metrics() {
        use zookeepr_app::vm::metrics::{CellMetrics, TerminalFont, ZoomStep};
        let spec = Spec::get();
        let m = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, 1.0).expect("metrics");
        assert_eq!(
            (m.advance as f32, m.height as f32, m.baseline as f32),
            (
                spec.terminal.cell_width,
                spec.terminal.cell_height,
                spec.terminal.baseline
            )
        );
    }

    #[test]
    fn harness_rgb_parse_rejects_malformed() {
        assert_eq!(Rgb::parse("#1a2B3c"), Some(Rgb([0x1a, 0x2b, 0x3c])));
        assert_eq!(Rgb::parse("1a2b3c"), None);
        assert_eq!(Rgb::parse("#1a2b3"), None);
        assert_eq!(Rgb::parse("#gg0000"), None);
        assert_eq!(Rgb([1, 2, 3]).max_channel_delta(Rgb([4, 0, 3])), 3);
    }
}
