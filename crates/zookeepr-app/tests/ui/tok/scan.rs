//! Chrome scans over every available mockup scenario (M1.U2): no forbidden flat fill (AC-TOK-02), no non-black
//! flat area but the three fills (AC-TOK-04), no gradient (AC-TOK-10). One test per scenario keeps each within
//! `limits.max_test_ms`; `ac_tok_02_04_10_cover_every_mockup_scenario` fails when a mockup fixture lands without
//! its test.

use crate::harness::{Scenario, Spec, case, ids::Rect, mockups, render::Shot, scan::DeviceRect, spec::Rgb};

/// Overlay boxes: chrome even where they cover the terminal.
const OVERLAYS: [&str; 5] = ["palette", "menu", "modal", "dialog", "usage.popover"];

/// A shot's pixels packed as `0xRRGGBB`, with a mask of the pixels a scan reads.
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
    pub mask: Vec<bool>,
}

pub fn pack(c: Rgb) -> u32 {
    u32::from_be_bytes([0, c.0[0], c.0[1], c.0[2]])
}

pub fn unpack(p: u32) -> Rgb {
    let [_, r, g, b] = p.to_be_bytes();
    Rgb([r, g, b])
}

impl Frame {
    /// The chrome region of `shot` (ACCEPTANCE Conventions, Regions) minus the swatch masks: every pixel but the
    /// terminal grid (the `term` slot outside any overlay box), `modal.picker.sv`/`modal.picker.hue`, the
    /// `modal.color:*` cells and the `modal.picker.hex` preview dot.
    pub fn chrome(shot: &Shot) -> Frame {
        let image = shot.pixels();
        let (w, h) = image.dimensions();
        let px = image
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_be_bytes([0, c[0], c[1], c[2]]))
            .collect();
        let mut frame = Frame {
            w,
            h,
            px,
            mask: vec![true; (w * h) as usize],
        };
        let rect = |id: &str| shot.id(id).map(|b| shot.device_rect(b.bounds));
        if let Some(term) = rect("term") {
            frame.set(term, false);
            for overlay in OVERLAYS.iter().filter_map(|id| rect(id)) {
                frame.set(overlay, true);
            }
        }
        for r in ["modal.picker.sv", "modal.picker.hue"].iter().filter_map(|id| rect(id)) {
            frame.set(r, false);
        }
        for b in shot.ids_matching("modal.color:") {
            frame.set(shot.device_rect(b.bounds), false);
        }
        if let Some(hex) = shot.id("modal.picker.hex") {
            // The preview dot sits in the field's styled indent (`metrics.modal.styled_indent`).
            let mut dot = hex.bounds;
            dot.w = modal_metric("styled_indent");
            frame.set(shot.device_rect(dot), false);
        }
        frame
    }

    /// Marks `rect` scanned or not.
    fn set(&mut self, (x0, y0, x1, y1): DeviceRect, on: bool) {
        for y in y0..y1.min(self.h) {
            let row = (y * self.w) as usize;
            self.mask[row + x0.min(self.w) as usize..row + x1.min(self.w) as usize].fill(on);
        }
    }

    /// Leaves the glyph boxes out ([`glyph_boxes`]): icon glyphs are ink, not fills.
    fn without_glyphs(mut self, shot: &Shot) -> Frame {
        for r in glyph_boxes(shot) {
            self.set(shot.device_rect(r), false);
        }
        self
    }

    /// The packed pixel at `i`, `colors.bg` outside the mask.
    fn at(&self, i: usize) -> u32 {
        if self.mask[i] { self.px[i] } else { 0 }
    }

    /// Top-left corners of the `n`×`n` blocks of one colour inside the mask whose colour `keep` accepts, with
    /// that colour. `colors.bg` (the bulk of every frame) is never kept.
    fn flat_blocks(&self, n: u32, keep: impl Fn(Rgb) -> bool) -> Vec<(u32, u32, Rgb)> {
        let (w, h) = (self.w as usize, self.h as usize);
        let n = n as usize;
        // run[i]: equal pixels from i rightwards; tall[i]: rows up to i whose run at this x reaches n, same colour.
        let mut run = vec![1usize; w * h];
        for y in 0..h {
            for x in (0..w - 1).rev() {
                let i = y * w + x;
                if self.at(i) == self.at(i + 1) {
                    run[i] = run[i + 1] + 1;
                }
            }
        }
        let mut tall = vec![0usize; w * h];
        let mut hits = Vec::new();
        let mut last: Option<(u32, bool)> = None;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if run[i] < n {
                    continue;
                }
                tall[i] = if y > 0 && tall[i - w] > 0 && self.at(i - w) == self.at(i) {
                    tall[i - w] + 1
                } else {
                    1
                };
                let p = self.at(i);
                if tall[i] >= n && p != 0 {
                    let kept = match last {
                        Some((q, kept)) if q == p => kept,
                        _ => keep(unpack(p)),
                    };
                    last = Some((p, kept));
                    if kept {
                        hits.push((x as u32, (y + 1 - n) as u32, unpack(p)));
                    }
                }
            }
        }
        hits
    }
}

fn inside((x0, y0, x1, y1): DeviceRect, x: u32, y: u32) -> bool {
    x >= x0 && x < x1 && y >= y0 && y < y1
}

fn modal_metric(key: &str) -> f32 {
    Spec::get().raw["metrics"]["modal"][key].as_integer().unwrap_or(0) as f32
}

/// Glyph boxes: the tracked icon, chevron, close and status-glyph boxes (`*.icon`, `*.chevron`, `*.close`,
/// `*.glyph` three levels deep), the centred `metrics.modal.icon_cell_glyph` square of each `modal.icon:*` cell
/// and the leading glyph of each `modal.glyph:*` row.
pub fn glyph_boxes(shot: &Shot) -> Vec<Rect> {
    let (glyph, row_pad) = (modal_metric("icon_cell_glyph"), modal_metric("glyph_row_padding_x"));
    shot.ids
        .iter()
        .filter_map(|b| {
            let path = b.id.split(':').next().unwrap_or_default();
            let parts: Vec<&str> = path.split('.').collect();
            let r = b.bounds;
            match parts.as_slice() {
                [_, _, last, ..] if ["icon", "chevron", "close", "glyph"].contains(last) => Some(r),
                ["modal", "icon"] | ["modal", "icon", "custom"] => Some(Rect {
                    x: r.x + (r.w - glyph) / 2.0,
                    y: r.y + (r.h - glyph) / 2.0,
                    w: glyph,
                    h: glyph,
                }),
                ["modal", "glyph"] => Some(Rect {
                    x: r.x + row_pad,
                    y: r.y + (r.h - glyph) / 2.0,
                    w: glyph,
                    h: glyph,
                }),
                _ => None,
            }
        })
        .collect()
}

/// `c` with the scrim over it: × (1 − `colors.scrim_opacity`), rounded.
pub fn dimmed(c: Rgb) -> Rgb {
    let keep = 1.0 - Spec::get().raw["colors"]["scrim_opacity"].as_float().unwrap_or(0.0);
    Rgb(c.0.map(|v| (v as f64 * keep).round() as u8))
}

/// Every documented exact colour (AC-TOK-01's set): `[colors]`, the six status colours, the swatches, and each
/// of them under the scrim. A flat run of one of these is classified as that colour before `colors.forbidden`.
fn documented() -> Vec<Rgb> {
    let spec = Spec::get();
    let mut colors: Vec<Rgb> = spec.colors.values().copied().collect();
    colors.extend(spec.status.values().copied());
    let swatches = spec.raw["swatches"].as_table().expect("[swatches]");
    colors.extend(swatches.values().filter_map(|v| Rgb::parse(v.as_str()?)));
    let dim: Vec<Rgb> = colors.iter().map(|&c| dimmed(c)).collect();
    colors.extend(dim);
    colors
}

/// The fill tokens (`fill_hover`, `fill_selected`, `input_selection`) and their scrim-dimmed values.
fn fill_tokens() -> Vec<Rgb> {
    let spec = Spec::get();
    let mut fills: Vec<Rgb> = ["fill_hover", "fill_selected", "input_selection"]
        .iter()
        .map(|t| spec.color(t))
        .collect();
    fills.extend(fills.clone().into_iter().map(dimmed));
    fills
}

/// AC-TOK-02: no unblended flat chrome fill (≥ 3×3 device px of one colour) matches a `colors.forbidden` entry
/// within `probe_channel_tolerance`, after the documented colours have claimed theirs.
fn no_forbidden_fill(shot: &Shot, frame: &Frame) {
    let spec = Spec::get();
    let tol = spec.limits.probe_channel_tolerance;
    let documented = documented();
    let forbidden = |c: Rgb| {
        spec.forbidden.iter().any(|f| c.max_channel_delta(*f) <= tol)
            && !documented.iter().any(|d| c.max_channel_delta(*d) <= tol)
    };
    let hits: Vec<(u32, u32, String)> = frame
        .flat_blocks(3, forbidden)
        .into_iter()
        .map(|(x, y, c)| (x, y, c.hex()))
        .take(20)
        .collect();
    assert!(
        hits.is_empty(),
        "{}: forbidden flat fills (AC-TOK-02): {hits:?}",
        shot.scenario
    );
}

/// AC-TOK-04: every non-black flat chrome area of 8×8 px or more (glyph boxes left out) is `fill_hover`,
/// `fill_selected` or `input_selection`, or one of them under the scrim.
fn only_three_fills(shot: &Shot, frame: &Frame) {
    let spec = Spec::get();
    let tol = spec.limits.probe_channel_tolerance;
    let n = (8.0 * shot.scale).round() as u32;
    let bg = spec.color("bg");
    let fills = fill_tokens();
    let other = |c: Rgb| c.max_channel_delta(bg) > tol && !fills.iter().any(|f| c.max_channel_delta(*f) <= tol);
    let mut bad: Vec<(u32, u32, String)> = frame
        .flat_blocks(n, other)
        .into_iter()
        .map(|(x, y, c)| (x, y, c.hex()))
        .collect();
    bad.dedup_by(|a, b| a.2 == b.2 && a.1 == b.1);
    bad.truncate(20);
    assert!(
        bad.is_empty(),
        "{}: other flat fills (AC-TOK-04): {bad:?}",
        shot.scenario
    );
}

/// The flat fill regions of AC-TOK-10 (rows, rail buttons, overlays, buttons, fields): prefixes ending in `:`
/// match keyed ids, the others one id exactly.
const FILL_REGIONS: [&str; 23] = [
    "rail.env:",
    "rail.search",
    "rail.config",
    "panel.head",
    "panel.search",
    "panel.filter",
    "panel.tree.header",
    "panel.tree.row:",
    "tabs.tab:",
    "tabs.add",
    "palette",
    "palette.query",
    "palette.row:",
    "menu",
    "menu.row:",
    "modal",
    "modal.name",
    "modal.glyph_search",
    "modal.icon:",
    "modal.glyph:",
    "modal.btn:",
    "dialog",
    "dialog.btn:",
];

fn is_fill_region(id: &str) -> bool {
    FILL_REGIONS
        .iter()
        .any(|p| if p.ends_with(':') { id.starts_with(p) } else { id == *p })
}

/// AC-TOK-10: every flat fill region has zero colour variance over its non-text, non-icon interior. Every chrome
/// text and icon token is lighter than every fill it sits on, so text and icons only ever raise a pixel above
/// the fill: the darkest pixel of each interior row and of each interior column (inset `metrics.radius_max` + 1,
/// nested fill regions and pixels of the other fill tokens left out) is the fill itself, while a ramp makes the
/// darkest pixel change from line to line. The picker's SV square and hue strip are outside the mask.
fn no_gradient(shot: &Shot, frame: &Frame) {
    let spec = Spec::get();
    let tol = spec.limits.probe_channel_tolerance;
    let w = frame.w;
    let radius = spec.raw["metrics"]["radius_max"].as_integer().unwrap_or(2) as f32;
    let inset = ((radius + 1.0) * shot.scale).ceil() as u32;
    let mut tokens = fill_tokens();
    tokens.extend([spec.color("bg"), dimmed(spec.color("bg"))]);
    let tokens: Vec<u32> = tokens.into_iter().map(pack).collect();
    let luma = |p: u32| (p >> 16) + ((p >> 8) & 0xff) + (p & 0xff);
    let regions: Vec<_> = shot.ids.iter().filter(|b| b.visible && is_fill_region(&b.id)).collect();
    let mut bad = Vec::new();
    for region in &regions {
        let (x0, y0, x1, y1) = shot.device_rect(region.bounds);
        let (x0, y0, x1, y1) = (
            x0 + inset,
            y0 + inset,
            x1.saturating_sub(inset),
            y1.saturating_sub(inset),
        );
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let nested: Vec<DeviceRect> = regions
            .iter()
            .filter(|o| o.id != region.id && region.bounds.contains(&o.bounds))
            .map(|o| shot.device_rect(o.bounds))
            .collect();
        // The pixels of this region's own interior, row by row.
        let mut lines: Vec<Vec<(u32, u32)>> = vec![Vec::new(); (y1 - y0) as usize];
        let mut columns: Vec<Vec<(u32, u32)>> = vec![Vec::new(); (x1 - x0) as usize];
        let mut fill: Option<u32> = None;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) as usize;
                if !frame.mask[i] || nested.iter().any(|&n| inside(n, x, y)) {
                    continue;
                }
                let p = frame.px[i];
                if fill.is_none_or(|f| luma(p) < luma(f)) {
                    fill = Some(p);
                }
                lines[(y - y0) as usize].push((x, p));
                columns[(x - x0) as usize].push((y, p));
            }
        }
        let Some(fill) = fill else { continue };
        let near = |a: u32, b: u32| unpack(a).max_channel_delta(unpack(b)) <= tol;
        // Another fill token inside (a selection, a hovered child) is its own flat region.
        let own = |p: u32| near(p, fill) || !tokens.iter().any(|&t| near(p, t));
        for (what, set, start) in [("row y", &lines, y0), ("column x", &columns, x0)] {
            for (k, line) in set.iter().enumerate() {
                let darkest = line
                    .iter()
                    .map(|&(_, p)| p)
                    .filter(|&p| own(p))
                    .min_by_key(|&p| luma(p));
                if let Some(p) = darkest
                    && !near(p, fill)
                {
                    bad.push(format!(
                        "{} {what}={}: darkest {} != fill {}",
                        region.id,
                        start + k as u32,
                        unpack(p),
                        unpack(fill)
                    ));
                }
            }
        }
    }
    bad.truncate(20);
    assert!(
        bad.is_empty(),
        "{}: non-flat fills (AC-TOK-10): {bad:#?}",
        shot.scenario
    );
}

fn chrome_scans(name: &str, scenario: &str) {
    case(name, Some("AC-TOK-02"), scenario, "scan", || {
        let shot = Scenario::new(scenario).render();
        let frame = Frame::chrome(&shot);
        no_forbidden_fill(&shot, &frame);
        let frame = frame.without_glyphs(&shot);
        only_three_fills(&shot, &frame);
        no_gradient(&shot, &frame);
    });
}

/// The scenarios the tests below cover, one each.
const COVERED: [&str; 18] = [
    "c3-main",
    "c3-filter",
    "c3-collapsed",
    "c3-usage",
    "c3-keyboard",
    "c3-rename",
    "c3-edit-project",
    "c3-edit-worktree",
    "c3-edit-custom-icon",
    "c3-edit-custom-color",
    "f3-palette",
    "f3-new-worktree",
    "f3-reuse",
    "f3-empty",
    "f3-confirm",
    "f3-go-to-session",
    "s4-skills",
    "s4-skills-installed",
];

#[test]
fn ac_tok_02_04_10_cover_every_mockup_scenario() {
    mockups::assert_covers_every_mockup("AC-TOK-02/04/10", &COVERED);
}

#[test]
fn ac_tok_02_04_10_c3_main() {
    chrome_scans("ac_tok_02_04_10_c3_main", "c3-main");
}

#[test]
fn ac_tok_02_04_10_c3_filter() {
    chrome_scans("ac_tok_02_04_10_c3_filter", "c3-filter");
}

#[test]
fn ac_tok_02_04_10_c3_collapsed() {
    chrome_scans("ac_tok_02_04_10_c3_collapsed", "c3-collapsed");
}

#[test]
fn ac_tok_02_04_10_c3_usage() {
    chrome_scans("ac_tok_02_04_10_c3_usage", "c3-usage");
}

#[test]
fn ac_tok_02_04_10_c3_keyboard() {
    chrome_scans("ac_tok_02_04_10_c3_keyboard", "c3-keyboard");
}

#[test]
fn ac_tok_02_04_10_c3_rename() {
    chrome_scans("ac_tok_02_04_10_c3_rename", "c3-rename");
}

#[test]
fn ac_tok_02_04_10_c3_edit_project() {
    chrome_scans("ac_tok_02_04_10_c3_edit_project", "c3-edit-project");
}

#[test]
fn ac_tok_02_04_10_c3_edit_worktree() {
    chrome_scans("ac_tok_02_04_10_c3_edit_worktree", "c3-edit-worktree");
}

#[test]
fn ac_tok_02_04_10_c3_edit_custom_icon() {
    chrome_scans("ac_tok_02_04_10_c3_edit_custom_icon", "c3-edit-custom-icon");
}

#[test]
fn ac_tok_02_04_10_c3_edit_custom_color() {
    chrome_scans("ac_tok_02_04_10_c3_edit_custom_color", "c3-edit-custom-color");
}

#[test]
fn ac_tok_02_04_10_f3_palette() {
    chrome_scans("ac_tok_02_04_10_f3_palette", "f3-palette");
}

#[test]
fn ac_tok_02_04_10_f3_new_worktree() {
    chrome_scans("ac_tok_02_04_10_f3_new_worktree", "f3-new-worktree");
}

#[test]
fn ac_tok_02_04_10_f3_reuse() {
    chrome_scans("ac_tok_02_04_10_f3_reuse", "f3-reuse");
}

#[test]
fn ac_tok_02_04_10_f3_confirm() {
    chrome_scans("ac_tok_02_04_10_f3_confirm", "f3-confirm");
}

#[test]
fn ac_tok_02_04_10_f3_empty() {
    chrome_scans("ac_tok_02_04_10_f3_empty", "f3-empty");
}

#[test]
fn ac_tok_02_04_10_s4_skills() {
    chrome_scans("ac_tok_02_04_10_s4_skills", "s4-skills");
}

#[test]
fn ac_tok_02_04_10_s4_skills_installed() {
    chrome_scans("ac_tok_02_04_10_s4_skills_installed", "s4-skills-installed");
}

#[test]
fn ac_tok_02_04_10_f3_go_to_session() {
    chrome_scans("ac_tok_02_04_10_f3_go_to_session", "f3-go-to-session");
}

/// AC-TOK-04's hover scenario: the hovered row's `fill_hover` is the only new flat fill.
#[test]
fn ac_tok_04_s_hover_row() {
    case(
        "ac_tok_04_s_hover_row",
        Some("AC-TOK-04"),
        "s-hover-row",
        "scan",
        || {
            let shot = Scenario::new("s-hover-row").render();
            only_three_fills(&shot, &Frame::chrome(&shot).without_glyphs(&shot));
        },
    );
}
