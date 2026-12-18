//! Cell metrics and zoom decisions (M1.U8).
//!
//! Terminal cell geometry comes from the bundled JetBrains Mono tables (`ttf-parser`, via [`FontFile`]) at a font
//! size and a device scale; nothing here needs a text system. One rule rounds everything: the font is sized in
//! *device* pixels (`size × scale`), every derived length (advance, ascent, descent, line height, underline) is
//! rounded to whole device pixels from that size, so cell edges always land on device pixels and a full-screen block
//! fill has no seams at 125 % or 150 % (AC-TERM-07).
//!
//! The cell height follows the font, as Ghostty computes it (`src/font/Metrics.zig`, also ported by Herdr): the
//! natural height is `round(ascent − descent + line gap)`, the baseline sits where the face's own baseline lands
//! once the rounding difference is split evenly, and `config [terminal] line_height` multiplies the natural height
//! (rounded again) with the extra pixels split above and below the face, the odd one on the side that best centres
//! it. JetBrains Mono at 13 px is an 8 × 17 cell with its baseline 13 px down (`ui-spec metrics.terminal`,
//! AC-TYPE-10; user decision 2026-12-14).
//!
//! Zoom is a clamped step on the browser's table of percentages (`ui-spec [type.zoom] steps`). The chrome (UI
//! zoom) and the terminal (cell size) each keep their own step ([`ZoomState`]), both persisted in `ui.json`. As in
//! Windows Terminal, `Ctrl+=`/`Ctrl++`, `Ctrl+-`, `Ctrl+0` ([`ZoomAction`], app-global by the D29 exception) and
//! `Ctrl+wheel` over the terminal zoom the terminal; the palette also lists every step for each target
//! ([`ZoomPick`]: `Zoom: N %` for the terminal, `UI zoom: N %` for the rail, panel and tab strip text).

use crate::font_files::{FontFile, Metrics};

/// `type.terminal_size`: the font size a fresh config starts from (`config [terminal] font_size`).
pub const TERMINAL_FONT_PX: f32 = 13.0;

/// `metrics.terminal.line_height`: the default `config [terminal] line_height`, the font's natural height.
pub const LINE_HEIGHT_DEFAULT: f32 = 1.0;
/// `metrics.terminal.line_height_min` / `line_height_max`: the multiplier is clamped to this range (as Herdr).
pub const LINE_HEIGHT_MIN: f32 = 0.8;
pub const LINE_HEIGHT_MAX: f32 = 2.0;

/// `config [terminal]`'s font: the size in logical px and the line-height multiplier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalFont {
    pub size_px: f32,
    pub line_height: f32,
}

impl TerminalFont {
    /// The defaults of a fresh config: 13 px at the natural line height.
    pub const DEFAULT: TerminalFont = TerminalFont {
        size_px: TERMINAL_FONT_PX,
        line_height: LINE_HEIGHT_DEFAULT,
    };
}

impl Default for TerminalFont {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// `line_height` clamped to [`LINE_HEIGHT_MIN`]`..=`[`LINE_HEIGHT_MAX`]; a non-finite value is the default.
pub fn clamp_line_height(line_height: f32) -> f32 {
    if line_height.is_finite() {
        line_height.clamp(LINE_HEIGHT_MIN, LINE_HEIGHT_MAX)
    } else {
        LINE_HEIGHT_DEFAULT
    }
}

/// Cell geometry of one monospace face at one size and scale, in whole device pixels.
///
/// Vertical positions count down from the top of the cell. The height is the face's natural line height
/// (ascent − descent + line gap, rounded) times the line-height multiplier, rounded again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    /// Device scale factor the metrics were computed for.
    pub scale: f32,
    /// Logical font size in px (zoom included).
    pub size_px: f32,
    /// Cell width: the advance of the face, at least 1.
    pub advance: u32,
    /// Cell height: the natural line height times the multiplier, at least 1.
    pub height: u32,
    /// Face ascent (`hhea`), rounded.
    pub ascent: u32,
    /// Face descent (`hhea`, positive), rounded.
    pub descent: u32,
    /// Baseline, measured from the top of the cell, within `0..=height`.
    pub baseline: u32,
    /// Top edge of the underline, within the cell.
    pub underline_top: u32,
    /// Underline thickness, at least 1 and never taller than the cell.
    pub underline_thickness: u32,
}

impl CellMetrics {
    /// Metrics of `file` at `size_px` logical px and `scale`, at the natural line height. `None` when the size or
    /// scale is not a positive finite number or the file lacks the tables (the embedded fonts have them).
    pub fn new(file: FontFile, size_px: f32, scale: f32) -> Option<Self> {
        Self::with_line_height(file, size_px, LINE_HEIGHT_DEFAULT, scale)
    }

    /// [`CellMetrics::new`] with the line-height multiplier `line_height` (clamped, [`clamp_line_height`]).
    pub fn with_line_height(file: FontFile, size_px: f32, line_height: f32, scale: f32) -> Option<Self> {
        if !(size_px.is_finite() && size_px > 0.0 && scale.is_finite() && scale > 0.0) {
            return None;
        }
        Self::compute(
            file,
            f64::from(size_px),
            clamp_line_height(line_height),
            f64::from(scale),
        )
    }

    /// The terminal grid: JetBrains Mono at `font`'s size scaled by `zoom` and its line height, at device `scale`.
    pub fn terminal(font: TerminalFont, zoom: ZoomStep, scale: f32) -> Option<Self> {
        let base = font.size_px;
        if !(base.is_finite() && base > 0.0 && scale.is_finite() && scale > 0.0) {
            return None;
        }
        let size = f64::from(base) * f64::from(zoom.percent()) / 100.0;
        let line_height = clamp_line_height(font.line_height);
        Self::compute(FontFile::MonoRegular, size, line_height, f64::from(scale))
    }

    fn compute(file: FontFile, size: f64, line_height: f32, scale: f64) -> Option<Self> {
        let face = file.metrics()?;
        let underline = file.underline()?;
        let advance_units = file.advance('M')?;
        let em = size * scale;
        let upem = f64::from(face.units_per_em);
        let units = |u: i32| f64::from(u) * em / upem;

        let advance = (units(i32::from(advance_units)).round() as u32).max(1);
        let ascent = units(i32::from(face.ascender)).round().max(0.0) as u32;
        let descent = units(-i32::from(face.descender)).round().max(0.0) as u32;
        let LineMetrics { height, baseline } = line_metrics(&face, em, line_height);

        let thickness = (units(i32::from(underline.thickness)).ceil().max(1.0) as u32).min(height);
        let below = units(-i32::from(underline.position)).round() as i64;
        let top = (i64::from(baseline) + below).clamp(0, i64::from(height - thickness)) as u32;

        Some(Self {
            scale: scale as f32,
            size_px: size as f32,
            advance,
            height,
            ascent,
            descent,
            baseline,
            underline_top: top,
            underline_thickness: thickness,
        })
    }

    /// Cell width in logical px (`advance / scale`).
    pub fn cell_width(&self) -> f32 {
        self.advance as f32 / self.scale
    }

    /// Cell height in logical px (`height / scale`).
    pub fn cell_height(&self) -> f32 {
        self.height as f32 / self.scale
    }
}

/// A cell's height and baseline (from the top), in whole device px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMetrics {
    pub height: u32,
    pub baseline: u32,
}

/// Ghostty's vertical cell metrics (`src/font/Metrics.zig`) for `face` at `em` device px with the multiplier
/// `line_height` (used as given): the natural height is round(ascent − descent + line gap); the baseline sits half the
/// line gap above the descent, shifted by half the rounding difference; the multiplier's extra pixels split above
/// and below the face, the odd one on the side that best centres it.
pub fn line_metrics(face: &Metrics, em: f64, line_height: f32) -> LineMetrics {
    let units = |u: i16| f64::from(u) * em / f64::from(face.units_per_em);
    let gap = units(face.line_gap);
    let face_height = units(face.ascender) - units(face.descender) + gap;
    let natural = face_height.round().max(1.0);
    let face_baseline = gap / 2.0 - units(face.descender);
    let natural_bottom = (face_baseline - (natural - face_height) / 2.0).round();
    let height = (natural * f64::from(line_height)).round().max(1.0);
    let half = (height - natural) / 2.0;
    let face_offset = natural_bottom - face_baseline - (natural - face_height) / 2.0;
    let above = if face_offset > 0.0 { half.ceil() } else { half.floor() };
    LineMetrics {
        height: height as u32,
        baseline: (natural - natural_bottom + above).clamp(0.0, height) as u32,
    }
}

/// `logical` px as whole device px: `round(logical × scale)`, the one snapping rule for edges (`metrics.hairline_snap`).
pub fn device_px(logical: f32, scale: f32) -> i32 {
    (f64::from(logical) * f64::from(scale)).round() as i32
}

/// `logical` snapped to the device pixel grid, back in logical px.
pub fn snap(logical: f32, scale: f32) -> f32 {
    device_px(logical, scale) as f32 / scale
}

/// Device px of a hairline: `round(scale)`, at least 1 (1 at 1.0, 1 at 1.25, 2 at 1.5, 2 at 2.0).
pub fn hairline_px(scale: f32) -> u32 {
    (f64::from(scale).round() as u32).max(1)
}

/// The logical width that draws a 1 px stroke (hairline, focus ring, control edge) as [`hairline_px`] whole device
/// px (AC-TOK-07). A plain 1 px would not: GPUI snaps a stroke half toward zero (one device px at 150 %), and a
/// 1 px box covers one or two device px at 125 % and 150 % depending on where it lands.
pub fn hairline(scale: f32) -> f32 {
    hairline_px(scale) as f32 / scale
}

// ---------------------------------------------------------------------------------------------------------------
// Zoom

/// The zoom table, in percent: the familiar browser steps (`ui-spec [type.zoom] steps`). Index [`DEFAULT_INDEX`]
/// is 100 %.
const PERCENTS: [u16; 13] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
const DEFAULT_INDEX: i32 = 5;

/// One zoom level: a clamped step from 100 % on a fixed table (`-5` = 50 % … `+7` = 300 %).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ZoomStep(i8);

impl Default for ZoomStep {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl ZoomStep {
    /// 100 %: also what reset returns to.
    pub const DEFAULT: ZoomStep = ZoomStep(0);
    /// 50 %.
    pub const MIN: ZoomStep = ZoomStep(-(DEFAULT_INDEX as i8));
    /// 300 %.
    pub const MAX: ZoomStep = ZoomStep((PERCENTS.len() as i32 - 1 - DEFAULT_INDEX) as i8);

    /// `step` clamped to `MIN..=MAX`.
    pub fn new(step: i32) -> Self {
        Self(step.clamp(i32::from(Self::MIN.0), i32::from(Self::MAX.0)) as i8)
    }

    /// Every level, smallest first.
    pub fn all() -> impl Iterator<Item = ZoomStep> {
        (Self::MIN.0..=Self::MAX.0).map(ZoomStep)
    }

    /// The step whose percentage is nearest `factor` (1.0 = 100 %); non-finite factors give the default.
    pub fn from_factor(factor: f32) -> Self {
        if !factor.is_finite() {
            return Self::DEFAULT;
        }
        let want = f64::from(factor) * 100.0;
        let index = (0..PERCENTS.len())
            .min_by(|a, b| {
                let da = (f64::from(PERCENTS[*a]) - want).abs();
                let db = (f64::from(PERCENTS[*b]) - want).abs();
                da.total_cmp(&db)
            })
            .unwrap_or(DEFAULT_INDEX as usize);
        Self::new(index as i32 - DEFAULT_INDEX)
    }

    /// The step from 100 % (what `ui.json` `zoom` stores).
    pub fn step(self) -> i32 {
        i32::from(self.0)
    }

    pub fn percent(self) -> u16 {
        PERCENTS[self.index()]
    }

    /// The index into the table.
    fn index(self) -> usize {
        (i32::from(self.0) + DEFAULT_INDEX) as usize
    }

    /// `percent / 100`.
    pub fn factor(self) -> f32 {
        f32::from(self.percent()) / 100.0
    }

    /// `px` times the zoom factor.
    pub fn scaled(self, px: f32) -> f32 {
        (f64::from(px) * f64::from(self.percent()) / 100.0) as f32
    }

    /// `delta` steps from here, clamped.
    pub fn offset(self, delta: i32) -> Self {
        Self::new(self.step().saturating_add(delta))
    }

    pub fn zoom_in(self) -> Self {
        self.offset(1)
    }

    pub fn zoom_out(self) -> Self {
        self.offset(-1)
    }

    pub fn can_zoom_in(self) -> bool {
        self != Self::MAX
    }

    pub fn can_zoom_out(self) -> bool {
        self != Self::MIN
    }
}

/// What a zoom chord or its palette row does to the terminal's level; the ids are the keymap's and the palette's
/// (`zoom.in`, `zoom.out`, `zoom.reset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoomAction {
    In,
    Out,
    Reset,
}

impl ZoomAction {
    pub const ALL: [ZoomAction; 3] = [ZoomAction::In, ZoomAction::Out, ZoomAction::Reset];

    pub const fn id(self) -> &'static str {
        match self {
            ZoomAction::In => "zoom.in",
            ZoomAction::Out => "zoom.out",
            ZoomAction::Reset => "zoom.reset",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn apply(self, zoom: ZoomStep) -> ZoomStep {
        match self {
            ZoomAction::In => zoom.zoom_in(),
            ZoomAction::Out => zoom.zoom_out(),
            ZoomAction::Reset => ZoomStep::DEFAULT,
        }
    }
}

/// What a zoom command changes: the chrome's text sizes or the terminal's cell size, independently (AC-A11Y-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoomTarget {
    Ui,
    Terminal,
}

/// Palette ids of the `Zoom: N %` rows, in table order.
const TERMINAL_PICK_IDS: [&str; 13] = [
    "zoom.terminal.50",
    "zoom.terminal.67",
    "zoom.terminal.75",
    "zoom.terminal.80",
    "zoom.terminal.90",
    "zoom.terminal.100",
    "zoom.terminal.110",
    "zoom.terminal.125",
    "zoom.terminal.150",
    "zoom.terminal.175",
    "zoom.terminal.200",
    "zoom.terminal.250",
    "zoom.terminal.300",
];
/// Palette ids of the `UI zoom: N %` rows, in table order.
const UI_PICK_IDS: [&str; 13] = [
    "zoom.ui.50",
    "zoom.ui.67",
    "zoom.ui.75",
    "zoom.ui.80",
    "zoom.ui.90",
    "zoom.ui.100",
    "zoom.ui.110",
    "zoom.ui.125",
    "zoom.ui.150",
    "zoom.ui.175",
    "zoom.ui.200",
    "zoom.ui.250",
    "zoom.ui.300",
];

/// `copy.palette_zoom_row` and `copy.palette_ui_zoom_row` up to the percentage.
pub const PICK_TITLE_TERMINAL: &str = "Zoom: ";
pub const PICK_TITLE_UI: &str = "UI zoom: ";

/// One row of the palette's zoom lists: sets `target` to `step`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ZoomPick {
    pub target: ZoomTarget,
    pub step: ZoomStep,
}

impl ZoomPick {
    /// Every row: the terminal's list, then the chrome's, each smallest first.
    pub fn all() -> impl Iterator<Item = ZoomPick> {
        [ZoomTarget::Terminal, ZoomTarget::Ui]
            .into_iter()
            .flat_map(|target| ZoomStep::all().map(move |step| ZoomPick { target, step }))
    }

    /// The palette item id (`zoom.terminal.90`, `zoom.ui.125`).
    pub fn id(self) -> &'static str {
        let ids = match self.target {
            ZoomTarget::Terminal => &TERMINAL_PICK_IDS,
            ZoomTarget::Ui => &UI_PICK_IDS,
        };
        ids[self.step.index()]
    }

    /// The palette title: `Zoom: 90 %`, `UI zoom: 125 %`.
    pub fn title(self) -> String {
        let prefix = match self.target {
            ZoomTarget::Terminal => PICK_TITLE_TERMINAL,
            ZoomTarget::Ui => PICK_TITLE_UI,
        };
        format!("{prefix}{} %", self.step.percent())
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::all().find(|p| p.id() == id)
    }
}

/// The two independent zoom levels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoomState {
    pub ui: ZoomStep,
    pub terminal: ZoomStep,
}

impl ZoomState {
    pub fn get(&self, target: ZoomTarget) -> ZoomStep {
        match target {
            ZoomTarget::Ui => self.ui,
            ZoomTarget::Terminal => self.terminal,
        }
    }

    fn slot(&mut self, target: ZoomTarget) -> &mut ZoomStep {
        match target {
            ZoomTarget::Ui => &mut self.ui,
            ZoomTarget::Terminal => &mut self.terminal,
        }
    }

    /// Applies `action` to `target`; true when the level changed (so callers repaint and persist only then).
    pub fn apply(&mut self, target: ZoomTarget, action: ZoomAction) -> bool {
        let next = action.apply(self.get(target));
        self.set(target, next)
    }

    /// Moves `target` by `delta` steps (clamped); true when the level changed.
    pub fn step(&mut self, target: ZoomTarget, delta: i32) -> bool {
        let next = self.get(target).offset(delta);
        self.set(target, next)
    }

    /// Sets `target` to `step`; true when the level changed.
    pub fn set(&mut self, target: ZoomTarget, step: ZoomStep) -> bool {
        let slot = self.slot(target);
        let changed = step != *slot;
        *slot = step;
        changed
    }
}

/// Wheel lines per notch: both platforms report a notch as three lines (GPUI's Linux `SCROLL_LINES`, the Windows
/// default `wheel_scroll_lines`).
pub const WHEEL_LINES_PER_NOTCH: f32 = 3.0;

/// Turns wheel deltas into whole zoom steps: a notch is `1.0`; fractional deltas (smooth wheels, touchpads)
/// accumulate until they add up to a notch, and a change of direction drops the leftover.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelZoom {
    pending: f32,
}

impl WheelZoom {
    /// Adds `notches` (positive = wheel up) and returns the whole steps now due, positive for zoom in.
    pub fn push(&mut self, notches: f32) -> i32 {
        // A zero delta has no direction: it neither adds to nor drops the leftover.
        if !notches.is_finite() || notches == 0.0 {
            return 0;
        }
        // An empty leftover is `+0.0`, so dropping it on a downward delta changes nothing.
        if notches.signum() != self.pending.signum() {
            self.pending = 0.0;
        }
        self.pending += notches;
        let steps = self.pending.trunc();
        self.pending -= steps;
        steps.clamp(i32::MIN as f32, i32::MAX as f32) as i32
    }
}
