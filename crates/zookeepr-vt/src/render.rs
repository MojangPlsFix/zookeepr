//! RenderState rows/cells to `Frame`, row cache, cursor, colours, render-hold (M1.T2).
//!
//! [`RenderState`] wraps libghostty's render state with its row and cell iterators and turns one update into a plain
//! [`Frame`]: rows of [`Cell`]s with resolved colours, wide flags, row ids and dirty bits, the cursor and the colours.
//!
//! Row cache. Rows are cached by their libghostty row id ([`RowId`], stable while a line scrolls). A row libghostty
//! reports clean is not read again; its cells come back as the same `Arc` as last frame. A row that is read again but
//! turns out identical (libghostty marks every row dirty when the screen scrolls) also keeps its `Arc`, and its
//! [`Row::dirty`] stays false: the consumer rebuilds paint ops only for rows with `dirty` set or an id it has not
//! seen at that position.
//!
//! Render hold (mode 2026, synchronized output). While a program holds the screen, [`RenderState::update`] does not
//! capture and [`RenderState::frame`] repeats the last frame. The hold ends when the program releases the mode, or
//! after [`RENDER_HOLD_CAP`], when the mode is forced off. The clock is injected (`now`), and it starts the first
//! time an update observes the mode set.
//!
//! Pictures. [`Frame::pictures`] lists what is drawn where, from the stamps libghostty tracks (`graphics.rs`) and the
//! placeholders in the rows (`placeholder.rs`); it is the same allocation as last frame while nothing about them changed.
//!
//! The terminal is only touched in [`RenderState::update`] (libghostty's `begin_update`), so a caller that shares the
//! terminal behind a lock can release it before [`RenderState::frame`] reads the rows.

// bindgen names C enum values `<Enum>_<VARIANT>`; they are matched as patterns here.
#![allow(non_upper_case_globals)]

mod pictures;

use crate::placeholder::{self, PLACEHOLDER, Run, Runs};
use crate::terminal::{CellWidth, Error, Mode, Rgb, Terminal, check};
use ghostty_vt_sys::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use pictures::Picture;
use pictures::{Stamps, color_number};

/// Longest a synchronized-output hold keeps the screen frozen (PLAN §Rendering pipeline).
pub const RENDER_HOLD_CAP: Duration = Duration::from_secs(1);

/// Synchronized output (DEC 2026), the only thing that starts a render hold.
const SYNCHRONIZED_OUTPUT: Mode = Mode::dec(2026);

/// Codepoints a cell reads into stack space before falling back to the heap.
const INLINE_CODEPOINTS: usize = 8;

/// libghostty's identity of a row across updates. Opaque: only equality means anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowId([u64; 2]);

/// How much of the screen changed since the previous frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dirty {
    /// Nothing visible changed; painting can be skipped.
    Clean,
    /// Some rows (or only the cursor) changed.
    Partial,
    /// Everything must be repainted: first frame, resize, new colours, or [`RenderState::invalidate`].
    Full,
}

/// Underline style of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// On/off text attributes of a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attrs(u8);

impl Attrs {
    pub const BOLD: Attrs = Attrs(1 << 0);
    pub const ITALIC: Attrs = Attrs(1 << 1);
    pub const FAINT: Attrs = Attrs(1 << 2);
    pub const BLINK: Attrs = Attrs(1 << 3);
    /// Reverse video. Already applied to [`Cell::fg`] and [`Cell::bg`]; the flag is informational.
    pub const INVERSE: Attrs = Attrs(1 << 4);
    /// Hidden text. [`Cell::text`] is already empty.
    pub const INVISIBLE: Attrs = Attrs(1 << 5);
    pub const STRIKETHROUGH: Attrs = Attrs(1 << 6);
    pub const OVERLINE: Attrs = Attrs(1 << 7);

    /// Whether every attribute of `other` is set.
    pub const fn contains(self, other: Attrs) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// libghostty's `GhosttyStyleFlags` low byte (one `GHOSTTY_STYLE_FLAG_*` per bit) uses the same bit order.
    const fn from_style_flags(flags: u16) -> Attrs {
        Attrs(flags as u8)
    }
}

/// One cell of a frame, colours resolved through the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The grapheme cluster. Empty for a blank cell, for the second half of a wide character, for hidden text and for a
    /// placeholder of a picture.
    pub text: String,
    pub width: CellWidth,
    /// Resolved foreground (the default foreground when the program set none). With reverse video, the background.
    pub fg: Rgb,
    /// Resolved background; `None` is the terminal default (paint nothing). With reverse video, the foreground.
    pub bg: Option<Rgb>,
    pub attrs: Attrs,
    pub underline: Underline,
    /// Resolved underline colour; `None` follows the text.
    pub underline_color: Option<Rgb>,
}

/// One viewport row.
#[derive(Clone, Debug)]
pub struct Row {
    /// Stable across scrolling; `None` when libghostty reports no id, in which case the row is never cached.
    pub id: Option<RowId>,
    /// The cells differ from what this row's id showed last frame (always true for a new id and in a
    /// [`Dirty::Full`] frame, always false in a held frame). A row that only moved keeps this false.
    pub dirty: bool,
    /// One cell per column. The same allocation as last frame while the row is unchanged.
    pub cells: Arc<[Cell]>,
    /// The placeholders among them; None without any.
    placeholders: Option<Arc<[Run]>>,
}

impl Row {
    /// A row without placeholders.
    pub fn new(id: Option<RowId>, dirty: bool, cells: Arc<[Cell]>) -> Row {
        Row {
            id,
            dirty,
            cells,
            placeholders: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Bar,
    Block,
    Underline,
    BlockHollow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// `(column, row)` in the viewport; `None` when the cursor is scrolled out of view. On the second half of a wide
    /// character it points at the first half.
    pub position: Option<(u16, u16)>,
    /// Whether the program wants it shown (DECTCEM); independent of `position`.
    pub visible: bool,
    pub shape: CursorShape,
    /// The program asked for a blinking cursor. zookeepr never blinks (D23); the bit is passed through.
    pub blinking: bool,
    /// The cursor colour, or the default foreground when none is set.
    pub color: Rgb,
}

impl Cursor {
    /// Where to draw the cursor, if it is shown at all.
    pub fn shown(&self) -> Option<(u16, u16)> {
        self.position.filter(|_| self.visible)
    }
}

/// The colours a frame was resolved with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameColors {
    pub foreground: Rgb,
    pub background: Rgb,
    /// All 256 palette entries.
    pub palette: Arc<[Rgb; 256]>,
}

/// Everything needed to paint one frame.
#[derive(Clone, Debug)]
pub struct Frame {
    pub cols: u16,
    pub rows: Vec<Row>,
    pub pictures: Arc<[Picture]>,
    pub cursor: Cursor,
    pub colors: FrameColors,
    pub dirty: Dirty,
    /// The program holds the screen (synchronized output): this is the last frame again, with nothing dirty.
    pub held: bool,
}

/// What an update decided; proof that [`RenderState::frame`] has something to read.
#[must_use = "read the update with RenderState::frame"]
#[derive(Debug)]
pub struct Update(());

/// The render-hold state machine: pure, with the clock passed in.
#[derive(Debug, Default)]
struct Hold {
    since: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
enum HoldStep {
    /// Capture a fresh state from the terminal.
    Capture,
    /// Keep showing the last frame.
    Hold,
    /// The cap ran out: turn the mode off, then capture.
    Release,
}

impl Hold {
    /// `synchronized`: mode 2026 is set. `can_hold`: there is a previous frame to keep showing.
    fn step(&mut self, synchronized: bool, can_hold: bool, now: Instant) -> HoldStep {
        if !synchronized {
            self.since = None;
            return HoldStep::Capture;
        }
        if !can_hold {
            return HoldStep::Capture;
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) >= RENDER_HOLD_CAP {
            self.since = None;
            HoldStep::Release
        } else {
            HoldStep::Hold
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.since.map(|since| since + RENDER_HOLD_CAP)
    }
}

/// What a row read before was: its cells and their placeholders.
type CachedRow = (Arc<[Cell]>, Option<Arc<[Run]>>);

/// A render state with its iterators and the row cache. Owns no terminal: pass it to [`RenderState::update`].
pub struct RenderState {
    state: GhosttyRenderState,
    rows_it: GhosttyRenderStateRowIterator,
    cells: GhosttyRenderStateRowCells,
    /// NULL until the first picture.
    images_it: GhosttyRenderStateImageIterator,
    stamps: Stamps,
    /// libghostty's count of changes to where pictures are, at the last frame.
    placements: u64,
    hold: Hold,
    /// Captured by `update`, not yet read by `frame`.
    captured: bool,
    /// The next frame reports [`Dirty::Full`].
    invalidated: bool,
    /// The next frame reads every row, as `invalidated` does, but only changed rows are dirty.
    reread: bool,
    /// Showing `last` again instead of capturing.
    holding: bool,
    last: Option<Frame>,
    cache: HashMap<RowId, CachedRow>,
}

// SAFETY: libghostty render states keep no thread-affine state; they only require serialized calls, which `&mut self`
// gives. The raw handles are owned and freed only in `Drop`.
unsafe impl Send for RenderState {}

impl RenderState {
    pub fn new() -> Result<RenderState, Error> {
        let mut rs = RenderState {
            state: ptr::null_mut(),
            rows_it: ptr::null_mut(),
            cells: ptr::null_mut(),
            images_it: ptr::null_mut(),
            stamps: Stamps::default(),
            placements: 0,
            hold: Hold::default(),
            captured: false,
            invalidated: true,
            reread: false,
            holding: false,
            last: None,
            cache: HashMap::new(),
        };
        // From here `Drop` frees whatever was created, also when a later call fails.
        // SAFETY: NULL selects the default allocator and each out pointer is valid.
        check("ghostty_render_state_new", unsafe {
            ghostty_render_state_new(ptr::null(), &mut rs.state)
        })?;
        // SAFETY: as above.
        check("ghostty_render_state_row_iterator_new", unsafe {
            ghostty_render_state_row_iterator_new(ptr::null(), &mut rs.rows_it)
        })?;
        // SAFETY: as above.
        check("ghostty_render_state_row_cells_new", unsafe {
            ghostty_render_state_row_cells_new(ptr::null(), &mut rs.cells)
        })?;
        Ok(rs)
    }

    /// Forces the next frame to read every row and report [`Dirty::Full`] (font, scale or theme changed).
    pub fn invalidate(&mut self) {
        self.invalidated = true;
    }

    /// The frame on the screen: the last one read.
    pub fn last_frame(&self) -> Option<&Frame> {
        self.last.as_ref()
    }

    /// When a hold that is in progress runs out, so the caller can schedule a frame then.
    pub fn hold_deadline(&self) -> Option<Instant> {
        self.hold.deadline().filter(|_| self.holding)
    }

    /// Whether an update now would show the last frame again: what the terminal holds is not on the screen then.
    pub fn holds(&self, term: &Terminal, now: Instant) -> Result<bool, Error> {
        let synchronized = term.mode(SYNCHRONIZED_OUTPUT)?;
        let mut hold = Hold { since: self.hold.since };
        Ok(hold.step(synchronized, self.last.is_some(), now) == HoldStep::Hold)
    }

    /// Captures the terminal's current screen, unless the program is holding it (then the last frame stays).
    /// Call [`RenderState::frame`] with the result; the terminal is not needed after this returns.
    pub fn update(&mut self, term: &mut Terminal, now: Instant) -> Result<Update, Error> {
        let synchronized = term.mode(SYNCHRONIZED_OUTPUT)?;
        match self.hold.step(synchronized, self.last.is_some(), now) {
            HoldStep::Hold => {
                self.holding = true;
                return Ok(Update(()));
            }
            HoldStep::Release => set_synchronized_output(term, false)?,
            HoldStep::Capture => {}
        }
        self.holding = false;
        if self.captured {
            // An earlier capture was never read; libghostty may have merged its dirt, so read every row once.
            self.reread = true;
        }
        // SAFETY: both handles are live; `term` is exclusively borrowed.
        check("ghostty_render_state_begin_update", unsafe {
            ghostty_render_state_begin_update(self.state, term.raw_terminal())
        })?;
        self.captured = true;
        self.stamps.read(term)?;
        Ok(Update(()))
    }

    /// Reads the frame captured by `update`.
    pub fn frame(&mut self, _update: Update) -> Result<Frame, Error> {
        if self.holding
            && let Some(last) = &self.last
        {
            let mut frame = last.clone();
            frame.held = true;
            frame.dirty = Dirty::Clean;
            for row in &mut frame.rows {
                row.dirty = false;
            }
            return Ok(frame);
        }
        self.captured = false;
        // SAFETY: `state` is live; end_update only touches the render state.
        check("ghostty_render_state_end_update", unsafe {
            ghostty_render_state_end_update(self.state)
        })?;
        let frame = self.read()?;
        // SAFETY: `state` is live; the frame is complete.
        check("ghostty_render_state_clean", unsafe {
            ghostty_render_state_clean(self.state)
        })?;
        self.invalidated = false;
        self.reread = false;
        self.last = Some(frame.clone());
        Ok(frame)
    }

    /// [`RenderState::update`] then [`RenderState::frame`], for callers that need no lock split.
    pub fn render(&mut self, term: &mut Terminal, now: Instant) -> Result<Frame, Error> {
        let update = self.update(term, now)?;
        self.frame(update)
    }

    fn state_get<T>(&self, data: GhosttyRenderStateData, out: &mut T) -> Result<(), Error> {
        // SAFETY: `state` is live; every caller passes the output type render.h documents for `data`.
        check("ghostty_render_state_get", unsafe {
            ghostty_render_state_get(self.state, data, (out as *mut T).cast())
        })
    }

    fn read(&mut self) -> Result<Frame, Error> {
        let (mut cols, mut row_count) = (0u16, 0u16);
        self.state_get(GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_COLS, &mut cols)?;
        self.state_get(GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_ROWS, &mut row_count)?;
        let mut lib_dirty: GhosttyRenderStateDirty = GhosttyRenderStateDirty_GHOSTTY_RENDER_STATE_DIRTY_FULL;
        self.state_get(GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_DIRTY, &mut lib_dirty)?;

        let raw_colors = self.raw_colors()?;
        let colors = self.frame_colors(&raw_colors);
        let cursor = self.read_cursor(&raw_colors)?;

        let prev = self.last.as_ref();
        // `force`: the consumer must repaint everything. `reread`: libghostty cannot vouch for any row (it reports
        // a full redraw on every scroll), so every row is read again, but one that comes out the same stays clean.
        let force = self.invalidated
            || prev.is_none_or(|p| p.cols != cols || p.rows.len() != usize::from(row_count) || p.colors != colors);
        let reread = force || self.reread || lib_dirty == GhosttyRenderStateDirty_GHOSTTY_RENDER_STATE_DIRTY_FULL;
        let any_dirty = lib_dirty != GhosttyRenderStateDirty_GHOSTTY_RENDER_STATE_DIRTY_FALSE;

        let mut cache = HashMap::with_capacity(usize::from(row_count));
        let mut rows = Vec::with_capacity(usize::from(row_count));
        let mut changed = false;
        let mut rows_it = self.rows_it;
        self.state_get(
            GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
            &mut rows_it,
        )?;
        // SAFETY: `rows_it` was populated by the render state above and the state is not updated while it is read.
        while unsafe { ghostty_render_state_row_iterator_next(self.rows_it) } {
            let id = self.row_id();
            let lib_row_dirty = reread || self.row_dirty()?;
            let cached = id.and_then(|id| self.cache.get(&id));
            let ((cells, placeholders), dirty) = match cached {
                Some(row) if !lib_row_dirty => (row.clone(), false),
                _ => {
                    let read = self.read_cells(&colors)?;
                    match cached {
                        // A scroll marks every row dirty; one that only moved is the same row.
                        Some(old) if *old == read => (old.clone(), force),
                        _ => (read, true),
                    }
                }
            };
            changed |= dirty;
            if let Some(id) = id {
                cache.insert(id, (Arc::clone(&cells), placeholders.clone()));
            }
            rows.push(Row {
                id,
                dirty,
                cells,
                placeholders,
            });
        }
        self.cache = cache;
        let pictures = self.pictures(&rows)?;
        changed |= self.last.as_ref().is_some_and(|p| !Arc::ptr_eq(&p.pictures, &pictures));
        let prev = self.last.as_ref();

        let dirty = if force {
            Dirty::Full
        } else if changed || any_dirty || prev.is_none_or(|p| p.cursor != cursor) {
            Dirty::Partial
        } else {
            Dirty::Clean
        };
        Ok(Frame {
            cols,
            rows,
            pictures,
            cursor,
            colors,
            dirty,
            held: false,
        })
    }

    fn raw_colors(&self) -> Result<GhosttyRenderStateColors, Error> {
        let mut colors = GhosttyRenderStateColors {
            size: size_of::<GhosttyRenderStateColors>(),
            background: GhosttyColorRgb { r: 0, g: 0, b: 0 },
            foreground: GhosttyColorRgb { r: 0, g: 0, b: 0 },
            cursor: GhosttyColorRgb { r: 0, g: 0, b: 0 },
            cursor_has_value: false,
            palette: [GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256],
        };
        self.state_get(GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_COLORS, &mut colors)?;
        Ok(colors)
    }

    /// The frame colours, sharing last frame's palette allocation when nothing changed.
    fn frame_colors(&self, raw: &GhosttyRenderStateColors) -> FrameColors {
        let palette = raw.palette.map(rgb);
        let palette = match &self.last {
            Some(last) if *last.colors.palette == palette => Arc::clone(&last.colors.palette),
            _ => Arc::new(palette),
        };
        FrameColors {
            foreground: rgb(raw.foreground),
            background: rgb(raw.background),
            palette,
        }
    }

    fn read_cursor(&self, colors: &GhosttyRenderStateColors) -> Result<Cursor, Error> {
        let mut c = GhosttyRenderStateCursor {
            size: size_of::<GhosttyRenderStateCursor>(),
            viewport_has_value: false,
            viewport_x: 0,
            viewport_y: 0,
            wide_tail: false,
            visible: false,
            blinking: false,
            password_input: false,
            visual_style: 0,
        };
        self.state_get(GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_CURSOR, &mut c)?;
        Ok(Cursor {
            position: c
                .viewport_has_value
                .then(|| (c.viewport_x - u16::from(c.wide_tail && c.viewport_x > 0), c.viewport_y)),
            visible: c.visible,
            shape: match c.visual_style {
                GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BAR => CursorShape::Bar,
                GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_UNDERLINE => CursorShape::Underline,
                GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW => CursorShape::BlockHollow,
                _ => CursorShape::Block,
            },
            blinking: c.blinking,
            color: rgb(if colors.cursor_has_value {
                colors.cursor
            } else {
                colors.foreground
            }),
        })
    }

    fn row_get<T>(&self, data: GhosttyRenderStateRowData, out: &mut T) -> GhosttyResult {
        // SAFETY: `rows_it` is positioned on a row by `row_iterator_next`; callers pass the type render.h documents.
        unsafe { ghostty_render_state_row_get(self.rows_it, data, (out as *mut T).cast::<c_void>()) }
    }

    fn row_id(&self) -> Option<RowId> {
        let mut id = GhosttyRenderStateRowId { bits: [0; 2] };
        let rc = self.row_get(GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_ID, &mut id);
        // An all-zero id is "no row" (render.h).
        (rc == GhosttyResult_GHOSTTY_SUCCESS && id.bits != [0; 2]).then_some(RowId(id.bits))
    }

    fn row_dirty(&self) -> Result<bool, Error> {
        let mut dirty = true;
        check(
            "ghostty_render_state_row_get(DIRTY)",
            self.row_get(
                GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY,
                &mut dirty,
            ),
        )?;
        Ok(dirty)
    }

    fn read_cells(&self, colors: &FrameColors) -> Result<CachedRow, Error> {
        let mut cells = self.cells;
        check(
            "ghostty_render_state_row_get(CELLS)",
            self.row_get(
                GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                &mut cells,
            ),
        )?;
        let mut out = Vec::new();
        let mut placeholders = Runs::default();
        // SAFETY: `cells` was populated from the current row and the state is not updated while it is read.
        while unsafe { ghostty_render_state_row_cells_next(self.cells) } {
            let (cell, placeholder) = self.read_cell(colors)?;
            if let Some(placeholder) = placeholder {
                placeholders.push(out.len() as u16, placeholder);
            }
            out.push(cell);
        }
        Ok((out.into(), placeholders.done()))
    }

    fn cell_get<T>(&self, data: GhosttyRenderStateRowCellsData, out: &mut T) -> GhosttyResult {
        // SAFETY: `cells` is positioned on a cell by `row_cells_next`; callers pass the type render.h documents.
        unsafe { ghostty_render_state_row_cells_get(self.cells, data, (out as *mut T).cast::<c_void>()) }
    }

    fn read_cell(&self, colors: &FrameColors) -> Result<(Cell, Option<placeholder::Cell>), Error> {
        let mut raw: GhosttyCell = 0;
        check(
            "row_cells_get(RAW)",
            self.cell_get(
                GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW,
                &mut raw,
            ),
        )?;
        let mut wide: GhosttyCellWide = 0;
        // SAFETY: CELL_DATA_WIDE writes a GhosttyCellWide.
        check("ghostty_cell_get(WIDE)", unsafe {
            ghostty_cell_get(raw, GhosttyCellData_GHOSTTY_CELL_DATA_WIDE, (&raw mut wide).cast())
        })?;
        let width = match wide {
            GhosttyCellWide_GHOSTTY_CELL_WIDE_WIDE => CellWidth::Wide,
            GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_TAIL => CellWidth::SpacerTail,
            GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_HEAD => CellWidth::SpacerHead,
            _ => CellWidth::Narrow,
        };

        let mut style = GhosttyStyle {
            fg_color: NO_COLOR,
            bg_color: NO_COLOR,
            underline_color: NO_COLOR,
            flags: 0,
            reserved: 0,
        };
        check(
            "row_cells_get(STYLE)",
            self.cell_get(
                GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                &mut style,
            ),
        )?;
        let attrs = Attrs::from_style_flags(style.flags);

        let mut fg = GhosttyColorRgb { r: 0, g: 0, b: 0 };
        let fg_rc = self.cell_get(
            GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR,
            &mut fg,
        );
        let fg = if fg_rc == GhosttyResult_GHOSTTY_SUCCESS {
            rgb(fg)
        } else {
            colors.foreground
        };
        let mut bg = GhosttyColorRgb { r: 0, g: 0, b: 0 };
        let bg_rc = self.cell_get(
            GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
            &mut bg,
        );
        let bg = (bg_rc == GhosttyResult_GHOSTTY_SUCCESS).then(|| rgb(bg));
        // Reverse video swaps the text colours, not the underline's own.
        let (fg, bg) = if attrs.contains(Attrs::INVERSE) {
            (bg.unwrap_or(colors.background), Some(fg))
        } else {
            (fg, bg)
        };

        let mut text =
            if matches!(width, CellWidth::SpacerTail | CellWidth::SpacerHead) || attrs.contains(Attrs::INVISIBLE) {
                String::new()
            } else {
                self.read_text()?
            };
        let placeholder = text.starts_with(PLACEHOLDER).then(|| {
            let colors = (color_number(style.fg_color), color_number(style.underline_color));
            placeholder::Cell::read(&std::mem::take(&mut text), colors)
        });

        let underline = match ((u32::from(style.flags) & GHOSTTY_STYLE_UNDERLINE_MASK) >> GHOSTTY_STYLE_UNDERLINE_SHIFT)
            as GhosttySgrUnderline
        {
            GhosttySgrUnderline_GHOSTTY_SGR_UNDERLINE_NONE => Underline::None,
            GhosttySgrUnderline_GHOSTTY_SGR_UNDERLINE_DOUBLE => Underline::Double,
            GhosttySgrUnderline_GHOSTTY_SGR_UNDERLINE_CURLY => Underline::Curly,
            GhosttySgrUnderline_GHOSTTY_SGR_UNDERLINE_DOTTED => Underline::Dotted,
            GhosttySgrUnderline_GHOSTTY_SGR_UNDERLINE_DASHED => Underline::Dashed,
            _ => Underline::Single,
        };
        let underline_color = (underline != Underline::None)
            .then(|| style_color(style.underline_color, &colors.palette))
            .flatten();
        let cell = Cell {
            text,
            width,
            fg,
            bg,
            attrs,
            underline,
            underline_color,
        };
        Ok((cell, placeholder.flatten()))
    }

    fn read_text(&self) -> Result<String, Error> {
        let mut len = 0u32;
        check(
            "row_cells_get(GRAPHEMES_LEN)",
            self.cell_get(
                GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN,
                &mut len,
            ),
        )?;
        if len == 0 {
            return Ok(String::new());
        }
        let mut inline = [0u32; INLINE_CODEPOINTS];
        let mut heap = Vec::new();
        let buf: &mut [u32] = if len as usize <= INLINE_CODEPOINTS {
            &mut inline
        } else {
            heap.resize(len as usize, 0);
            &mut heap
        };
        let mut out = GhosttyCodepointBuffer {
            ptr: buf.as_mut_ptr(),
            cap: buf.len(),
            len: 0,
        };
        check(
            "row_cells_get(GRAPHEMES_BUF)",
            self.cell_get(
                GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
                &mut out,
            ),
        )?;
        let written = out.len.min(buf.len());
        Ok(buf[..written].iter().copied().filter_map(char::from_u32).collect())
    }
}

impl Drop for RenderState {
    fn drop(&mut self) {
        // SAFETY: each handle is either NULL (never created) or live and freed exactly once, here.
        unsafe {
            if !self.cells.is_null() {
                ghostty_render_state_row_cells_free(self.cells);
            }
            if !self.images_it.is_null() {
                ghostty_render_state_image_iterator_free(self.images_it);
            }
            if !self.rows_it.is_null() {
                ghostty_render_state_row_iterator_free(self.rows_it);
            }
            ghostty_render_state_free(self.state);
        }
    }
}

/// `GhosttyStyleColor` with no colour set.
const NO_COLOR: GhosttyStyleColor = GhosttyStyleColor {
    tag: 0,
    value: GhosttyStyleColorValue { palette: 0 },
};

fn rgb(c: GhosttyColorRgb) -> Rgb {
    Rgb { r: c.r, g: c.g, b: c.b }
}

fn style_color(c: GhosttyStyleColor, palette: &[Rgb; 256]) -> Option<Rgb> {
    match GhosttyStyleColorTag::from(c.tag) {
        // SAFETY: the tag says `palette` is the active union field (style.h).
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_PALETTE => Some(palette[usize::from(unsafe { c.value.palette })]),
        // SAFETY: the tag says `rgb` is the active union field (style.h).
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_RGB => Some(rgb(unsafe { c.value.rgb })),
        _ => None,
    }
}

/// Sets or clears mode 2026 without telling the program (`GHOSTTY_TERMINAL_OPT_MODE` runs no callbacks).
fn set_synchronized_output(term: &mut Terminal, on: bool) -> Result<(), Error> {
    let config = GhosttyTerminalModeConfig {
        mode: SYNCHRONIZED_OUTPUT_RAW,
        value: on,
    };
    // SAFETY: the handle is live and `term` exclusively borrowed; OPT_MODE takes a GhosttyTerminalModeConfig pointer.
    check("ghostty_terminal_set(MODE)", unsafe {
        ghostty_terminal_set(
            term.raw_terminal(),
            GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_MODE,
            (&raw const config).cast(),
        )
    })
}

/// `ghostty_mode_new(2026, false)`: DEC modes are the plain number.
const SYNCHRONIZED_OUTPUT_RAW: GhosttyMode = 2026;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        // A fixed origin per test run; only differences matter.
        static ORIGIN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        *ORIGIN + Duration::from_millis(ms)
    }

    #[test]
    fn hold_captures_when_not_synchronized() {
        let mut h = Hold::default();
        assert_eq!(h.step(false, true, at(0)), HoldStep::Capture);
        assert_eq!(h.deadline(), None);
    }

    #[test]
    fn hold_keeps_the_frame_until_the_cap_then_releases_once() {
        let mut h = Hold::default();
        assert_eq!(h.step(true, true, at(100)), HoldStep::Hold);
        assert_eq!(h.deadline(), Some(at(1100)));
        assert_eq!(h.step(true, true, at(1099)), HoldStep::Hold);
        assert_eq!(h.step(true, true, at(1100)), HoldStep::Release);
        assert_eq!(h.deadline(), None);
        // The program sets the mode again: a fresh cap starts.
        assert_eq!(h.step(true, true, at(1200)), HoldStep::Hold);
        assert_eq!(h.deadline(), Some(at(2200)));
    }

    #[test]
    fn hold_ends_when_the_program_releases_it() {
        let mut h = Hold::default();
        assert_eq!(h.step(true, true, at(0)), HoldStep::Hold);
        assert_eq!(h.step(false, true, at(10)), HoldStep::Capture);
        assert_eq!(h.deadline(), None);
        // A later hold gets a full cap again, not the remainder.
        assert_eq!(h.step(true, true, at(5000)), HoldStep::Hold);
        assert_eq!(h.step(true, true, at(5999)), HoldStep::Hold);
    }

    #[test]
    fn hold_without_a_frame_to_keep_captures() {
        let mut h = Hold::default();
        assert_eq!(h.step(true, false, at(0)), HoldStep::Capture);
        assert_eq!(h.deadline(), None);
    }

    #[test]
    fn attrs_follow_the_style_flag_bits() {
        let a = Attrs::from_style_flags(GHOSTTY_STYLE_FLAG_BOLD as u16 | GHOSTTY_STYLE_FLAG_OVERLINE as u16);
        assert!(a.contains(Attrs::BOLD) && a.contains(Attrs::OVERLINE));
        assert!(!a.contains(Attrs::ITALIC) && !a.is_empty());
        assert_eq!(Attrs::from_style_flags(0x0100), Attrs::default());
        for (flag, attr) in [
            (GHOSTTY_STYLE_FLAG_ITALIC, Attrs::ITALIC),
            (GHOSTTY_STYLE_FLAG_FAINT, Attrs::FAINT),
            (GHOSTTY_STYLE_FLAG_BLINK, Attrs::BLINK),
            (GHOSTTY_STYLE_FLAG_INVERSE, Attrs::INVERSE),
            (GHOSTTY_STYLE_FLAG_INVISIBLE, Attrs::INVISIBLE),
            (GHOSTTY_STYLE_FLAG_STRIKETHROUGH, Attrs::STRIKETHROUGH),
        ] {
            assert_eq!(Attrs::from_style_flags(flag as u16), attr);
        }
    }
}
