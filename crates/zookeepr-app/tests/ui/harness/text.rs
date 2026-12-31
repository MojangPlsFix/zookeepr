//! The `text` method (TEST-PLAN §3.8): the painted text of a frame, recorded where GPUI shapes it.
//!
//! Every context the harness creates runs on a [`Recorder`], a `PlatformTextSystem` that forwards to the real one
//! (embedded fonts only) and logs each shaped line: its text, its size, the font each run asked for (family,
//! weight, style) and the font each glyph was drawn from (an icon comes from the icon fallback of a Geist or
//! JetBrains Mono run). GPUI caches line layouts across frames, so [`Driver::text_dump`] first invalidates the
//! cache (an empty `add_fonts` bumps GPUI's font generation, which drops every cached layout) and then draws one
//! frame: the log holds exactly the lines that frame shaped. The terminal grid (`type.mono` at
//! `type.terminal_size`) is not chrome and is kept apart.

use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, FontStyle, Global, GlyphId, Hsla, LineLayout,
    MissingGlyphSink, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Rgba, Size, TextRenderingMode, font,
};
use zookeepr_app::ui::test_ids::UiIds;

use super::{
    render::{Driver, Lease, Shot},
    spec::{Rgb, Spec},
};

thread_local! {
    static SYSTEM_FONTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with every context it creates on the production text system (system font discovery on) instead of
/// the embedded fonts alone (AC-TYPE-07).
pub fn with_system_fonts<T>(f: impl FnOnce() -> T) -> T {
    SYSTEM_FONTS.with(|s| s.set(true));
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    SYSTEM_FONTS.with(|s| s.set(false));
    out.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// Whether [`with_system_fonts`] is in effect on this thread.
pub fn system_fonts() -> bool {
    SYSTEM_FONTS.with(|s| s.get())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One shaped line as the platform returned it.
#[derive(Clone, Debug)]
struct Line {
    text: String,
    size: f32,
    /// `(byte length, requested font)` per font run.
    runs: Vec<(usize, FontId)>,
    /// `(byte index, font drawn from)` per glyph.
    glyphs: Vec<(usize, FontId)>,
}

#[derive(Default)]
struct Log {
    /// Every descriptor resolved to each font id (a face serves several requested weights or fallback lists).
    fonts: HashMap<FontId, Vec<Font>>,
    lines: Vec<Line>,
    /// Every line shaped since the context was created: views that keep their shaped lines across frames (the
    /// terminal grid) are not shaped again by a redraw.
    history: Vec<Shaped>,
    /// The colour of every glyph painted (GPUI asks the platform for its dilation once per glyph).
    glyph_colors: Vec<Rgb>,
}

/// A recording `PlatformTextSystem` (TEST-PLAN §3.8 `RecordingTextSystem`) over its context's leased one.
pub struct Recorder {
    inner: Lease,
    log: Mutex<Log>,
}

/// The recorder of an app context, so the harness finds it from `cx`.
pub struct TextLog(pub Arc<Recorder>);

impl Global for TextLog {}

impl Recorder {
    pub fn new(inner: Lease) -> Recorder {
        Recorder {
            inner,
            log: Mutex::default(),
        }
    }

    fn clear(&self) {
        let mut log = lock(&self.log);
        log.lines.clear();
        log.glyph_colors.clear();
    }

    /// The dump of what was recorded since the last [`Recorder::clear`].
    fn dump(&self) -> TextDump {
        let log = lock(&self.log);
        let resolved = self.inner.fonts();
        let terminal = Spec::get().type_.terminal_size;
        let mono = Spec::get().type_.mono.clone();
        let mut runs = Vec::new();
        for (line_index, line) in log.lines.iter().enumerate() {
            let mut start = 0;
            for &(len, id) in &line.runs {
                let end = (start + len).min(line.text.len());
                let fonts = log.fonts.get(&id).cloned().unwrap_or_default();
                let first = fonts.first().cloned().unwrap_or_else(|| font("?"));
                let tabular = fonts
                    .iter()
                    .any(|f| f.features.0.iter().any(|(tag, on)| tag == "tnum" && *on == 1));
                let weights: Vec<u16> = {
                    let mut w: Vec<u16> = fonts.iter().map(|f| f.weight.0.round() as u16).collect();
                    w.sort_unstable();
                    w.dedup();
                    w
                };
                // Split the run where its glyphs switch between the requested face and a fallback: the chrome fonts
                // name one fallback, the icon font (`ui::fonts`), so a glyph from another face is an icon glyph.
                // Every descriptor gets its own id, but a shaped run names one id per face (cosmic-text the first
                // loaded, DirectWrite the last): Geist 500 with `tnum` (rail numbers) and without share a face. So a
                // glyph is the requested face's own when the id it was drawn from resolves the same family, weight
                // and style; an id no descriptor resolved to is a fallback face. The text system outlives the context
                // (a `Kit`), so the face's id may be one an earlier context resolved, `.SystemUIFont` among them
                // (GPUI's default family, which names the UI font).
                let same_face = |drawn: FontId| {
                    drawn == id
                        || resolved.get(&drawn).is_some_and(|drawn| {
                            drawn.iter().any(|d| {
                                fonts.iter().any(|f| {
                                    (self.inner.family(d), d.weight, d.style)
                                        == (self.inner.family(f), f.weight, f.style)
                                })
                            })
                        })
                };
                let drawn_from = |byte: usize| {
                    line.glyphs
                        .iter()
                        .filter(|(index, _)| *index <= byte)
                        .max_by_key(|(index, _)| *index)
                        .map(|&(_, f)| f)
                };
                let mut piece_start = start;
                let mut piece_icon = None;
                for (offset, _) in line.text[start..end].char_indices() {
                    let at = start + offset;
                    let is_icon = drawn_from(at).is_some_and(|face| !same_face(face));
                    match piece_icon {
                        None => piece_icon = Some(is_icon),
                        Some(prev) if prev != is_icon => {
                            runs.push(TextRun::new(
                                line,
                                line_index,
                                piece_start..at,
                                &first,
                                &weights,
                                prev,
                                tabular,
                            ));
                            piece_start = at;
                            piece_icon = Some(is_icon);
                        }
                        Some(_) => {}
                    }
                }
                if piece_start < end {
                    runs.push(TextRun::new(
                        line,
                        line_index,
                        piece_start..end,
                        &first,
                        &weights,
                        piece_icon.unwrap_or(false),
                        tabular,
                    ));
                }
                start = end;
            }
        }
        // The terminal grid (`type.mono` at `type.terminal_size`) is not chrome.
        runs.retain(|run| !(run.family == mono && (run.size - terminal).abs() < 0.01) && !run.text.trim().is_empty());
        TextDump {
            runs,
            history: log.history.clone(),
            glyph_colors: log.glyph_colors.clone(),
        }
    }
}

impl PlatformTextSystem for Recorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        // An empty call only bumps GPUI's font generation (`Driver::text_dump`).
        if fonts.is_empty() {
            return Ok(());
        }
        self.inner.add_fonts(fonts)
    }

    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.inner.set_missing_glyph_sink(sink);
    }

    fn all_font_names(&self) -> Vec<String> {
        self.inner.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        let id = self.inner.font_id(descriptor)?;
        let mut log = lock(&self.log);
        let known = log.fonts.entry(id).or_default();
        if !known.contains(descriptor) {
            known.push(descriptor.clone());
        }
        drop(log);
        let mut resolved = self.inner.fonts();
        let known = resolved.entry(id).or_default();
        if !known.contains(descriptor) {
            known.push(descriptor.clone());
        }
        Ok(id)
    }

    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.inner.prewarm_fonts(font_ids);
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.inner.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.inner.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.inner.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.inner.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.inner.glyph_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.inner.glyph_raster(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let layout = self.inner.layout_line(text, font_size, runs);
        let glyphs = layout
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |g| (g.index, run.font_id)))
            .collect();
        // A glyph that is not the font's own glyph for its character was substituted (a ligature, an alternate).
        let substituted = layout
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |g| (run.font_id, g)))
            .filter(|(font, g)| {
                text.get(g.index..)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|c| self.inner.glyph_for_char(*font, c) != Some(g.id))
            })
            .map(|(_, g)| g.index)
            .collect();
        let mut log = lock(&self.log);
        log.history.push(Shaped {
            text: text.to_owned(),
            size: f32::from(font_size),
            glyphs: layout.runs.iter().map(|r| r.glyphs.len()).sum(),
            substituted,
        });
        log.lines.push(Line {
            text: text.to_owned(),
            size: f32::from(font_size),
            runs: runs.iter().map(|r| (r.len, r.font_id)).collect(),
            glyphs,
        });
        layout
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.inner.recommended_rendering_mode(font_id, font_size)
    }

    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        let c = Rgba::from(color);
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        lock(&self.log)
            .glyph_colors
            .push(Rgb([channel(c.r), channel(c.g), channel(c.b)]));
        self.inner.glyph_dilation_for_color(color)
    }
}

/// One line as the platform shaped it.
#[derive(Clone, Debug)]
pub struct Shaped {
    pub text: String,
    /// Logical px.
    pub size: f32,
    pub glyphs: usize,
    /// Byte indices whose glyph is not the font's cmap glyph for that character (ligatures, alternates).
    pub substituted: Vec<usize>,
}

/// One run of a shaped line in one requested font: a piece of chrome text (or an icon glyph run).
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// The whole line the run belongs to (a label with a bright match is one line of several runs).
    pub line: String,
    /// Index of the line in the frame's shaping order.
    pub line_index: usize,
    /// Requested family (`Geist`, `JetBrains Mono`).
    pub family: String,
    /// Requested weights of the face (normally one).
    pub weights: Vec<u16>,
    pub italic: bool,
    /// Logical px.
    pub size: f32,
    /// Every glyph comes from the icon font (`type.icon`, through the run's fallback).
    pub icon: bool,
    /// Some descriptor requested for the run's face has tabular numerals (`tnum`). Linux gives each feature set
    /// its own face; where a platform shares one face between them, this is also true of plain text of that weight.
    pub tabular: bool,
}

impl TextRun {
    fn new(
        line: &Line,
        line_index: usize,
        range: std::ops::Range<usize>,
        font: &Font,
        weights: &[u16],
        icon: bool,
        tabular: bool,
    ) -> TextRun {
        TextRun {
            text: line.text[range].to_owned(),
            line: line.text.clone(),
            line_index,
            family: font.family.to_string(),
            weights: weights.to_vec(),
            italic: font.style == FontStyle::Italic,
            size: line.size,
            icon,
            tabular,
        }
    }

    /// The single weight of the run's face.
    pub fn weight(&self) -> u16 {
        self.weights.iter().copied().max().unwrap_or(0)
    }
}

/// The painted text of one frame (TEST-PLAN §3.8 `Shot.text_runs`, without the element ids GPUI cannot report).
#[derive(Clone, Debug, Default)]
pub struct TextDump {
    /// Chrome runs: every non-blank run outside the terminal grid, icon runs included (`TextRun::icon`).
    pub runs: Vec<TextRun>,
    /// Every line the context ever shaped, grid lines included.
    pub history: Vec<Shaped>,
    /// The paint colour of every glyph of the frame, in paint order.
    pub glyph_colors: Vec<Rgb>,
}

impl TextDump {
    /// Chrome text runs (icon glyph runs left out).
    pub fn text_runs(&self) -> impl Iterator<Item = &TextRun> {
        self.runs.iter().filter(|r| !r.icon)
    }

    /// The chrome lines as shaped, whitespace kept: one string per line (runs of one line joined), icons left
    /// out. GPUI shapes an identical line once per frame, however often it is drawn.
    pub fn raw_lines(&self) -> Vec<String> {
        let mut lines: Vec<(usize, String)> = Vec::new();
        for run in self.text_runs() {
            match lines.last_mut() {
                Some((index, text)) if *index == run.line_index => text.push_str(&run.text),
                _ => lines.push((run.line_index, run.text.clone())),
            }
        }
        lines.into_iter().map(|(_, text)| text).collect()
    }

    /// The chrome lines as painted, trimmed ([`TextDump::raw_lines`]).
    pub fn strings(&self) -> Vec<String> {
        self.raw_lines().into_iter().map(|l| l.trim().to_owned()).collect()
    }

    /// Whether any chrome line equals `text` exactly.
    pub fn has(&self, text: &str) -> bool {
        self.strings().iter().any(|s| s == text)
    }

    /// The chrome text as read: consecutive lines joined where one ends or the next starts with a space (a
    /// sentence drawn in pieces, `Create branch ` · mono `login-fix` · ` from ` · mono `origin/main`).
    pub fn flow(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut open = false;
        for line in self.raw_lines() {
            let joins = open || line.starts_with(char::is_whitespace);
            match out.last_mut() {
                Some(prev) if joins => prev.push_str(&line),
                _ => out.push(line.clone()),
            }
            open = line.ends_with(char::is_whitespace);
        }
        out.iter().map(|s| s.trim().to_owned()).collect()
    }
}

impl Driver {
    /// Whether any frame since the last [`Driver::text_dump`] shaped a line with `text` in it, however soon it went again.
    pub fn was_drawn(&mut self, text: &str) -> bool {
        let recorder = self.cx.update(|cx| cx.global::<TextLog>().0.clone());
        let log = lock(&recorder.log);
        log.lines.iter().any(|line| line.text.contains(text))
    }

    /// The painted text of the current state: drops GPUI's line-layout cache, draws one frame and returns what
    /// it shaped.
    pub fn text_dump(&mut self) -> TextDump {
        self.cx.run_until_parked();
        let recorder = self.cx.update(|cx| cx.global::<TextLog>().0.clone());
        self.cx
            .update(|cx| cx.text_system().add_fonts(Vec::new()))
            .unwrap_or_else(|e| panic!("bump the font generation: {e:#}"));
        recorder.clear();
        self.cx
            .update_window(self.window, |_, window, cx| {
                UiIds::clear(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                UiIds::clear(cx);
            })
            .unwrap_or_else(|e| panic!("draw {}: {e:#}", self.scenario));
        // Missing-glyph reports of the redraw arrive on the foreground executor; drain them here.
        self.cx.run_until_parked();
        recorder.dump()
    }
}

impl Shot {
    /// The painted text of this shot's frame (`Scenario::render` records it).
    pub fn text(&self) -> &TextDump {
        self.text.as_deref().unwrap_or_else(|| {
            panic!(
                "{}: no text dump (shots from Driver::capture carry none; use Driver::text_dump)",
                self.scenario
            )
        })
    }
}
