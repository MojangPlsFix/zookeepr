//! Repaint of a terminal onto a fresh one (M1.T9, D46, PLAN §Attach): the screen with its history, modes, cursor
//! and title ([`Terminal::repaint`]), then mode 9001 from Ghostty's own mode state, then the parser
//! continuation captured at the same byte boundary, appended last.
//!
//! A paint is meant for a terminal of the source's size, freshly created: the app discards its mirror on
//! `PAINT_BEGIN` and creates a new one at the painted size. Soft wraps are kept so that the viewer reflows like the
//! source on its next resize. Pictures go along as their stamps (`graphics.rs`): each is placed again at its row while
//! that row is painted, less the rows that are not painted. A shell's prompts keep their marks.
//!
//! Derived from herdr-core crates/ghostty-vt/src/lib.rs (`paint`, `paint_with_reflow`, `continues_wrap`,
//! `format_with`, `strip`, `alloc_call`) and crates/herdr-core/src/viewers.rs (`first_paint`, `paint_state`),
//! Apache-2.0; modified: the libghostty-vt 1.1.0 formatter options and extras bitmask, a history budget of 0 paints
//! no history at all (recovery paints, D46), errors are returned instead of an empty paint, mode 9001 is read
//! from Ghostty and the continuation is appended by [`Terminal::repaint`], whose `None` tells the caller to wait
//! for the next boundary; no OSC 7501 records are replayed (status reaches the app as events).

// bindgen names C enum values `<Enum>_<VARIANT>`.
#![allow(non_upper_case_globals)]

mod state;

use std::ptr;

use crate::graphics::{self, Placed, STAMPS_MAX};
use crate::input::MouseEncoder;
use crate::terminal::{Error, Mode, Terminal, check};
use crate::wraps::Rows;
use ghostty_vt_sys::*;
use zookeepr_proto::picture::{self, Place};

/// A repaint, ready to feed a fresh `cols`×`rows` terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paint {
    /// The screen paint, mode 9001, then the continuation.
    pub bytes: Vec<u8>,
    pub cols: u16,
    pub rows: u16,
    /// Scrollback rows the paint includes; while the alternate screen is active, those of the hidden main screen.
    pub history_lines: u32,
}

/// A soft reset leaves mouse, focus, paste, sync and key modes alone: they are turned off too, so a viewer ends up
/// with exactly the screen's own modes, replayed by the formatter.
const RESET: &[u8] = b"\x1b[!p\x1b[?2026l\x1b[?9l\x1b[?1000l\x1b[?1001l\x1b[?1002l\x1b[?1003l\x1b[?1004l\
\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?2004l\x1b[?1l\x1b[?66l\x1b[?2031l\x1b[?2048l\x1b[=0;1u\
\x1b[?1049l\x1b[?1047l\x1b[?47l\x1b[H\x1b[2J";

/// Cancels whatever sequence a snapshot was in, then leaves the alternate screen.
const TO_PRIMARY: &[u8] = b"\x18\x1b[?1049l";

/// Every extra but the palette: the full palette would paint over the viewer's own theme.
const SCREEN_EXTRAS: GhosttyFormatterExtras = GHOSTTY_FORMATTER_EXTRAS_ALL & !GHOSTTY_FORMATTER_EXTRA_PALETTE;

/// How much of the main screen's scrollback a paint has.
#[derive(Clone, Copy)]
struct History {
    lines: usize,
    /// The most bytes of its text; `None`: however many it takes.
    bytes: Option<usize>,
}

const NO_HISTORY: History = History { lines: 0, bytes: None };

impl From<usize> for History {
    fn from(lines: usize) -> History {
        History { lines, bytes: None }
    }
}

/// How many history rows are measured at a time, at first ([`View::rows_within`]).
const MEASURED: u32 = 64;

impl Terminal {
    /// Bytes that repaint this terminal on a fresh terminal of its size, at this byte boundary: up to `history`
    /// scrollback lines of the main screen (none for 0), then the active screen with its modes, cursor and title,
    /// soft wraps kept, and the continuation last. While the alternate screen is active, the hidden main screen and
    /// its history are painted first. `None` while the continuation is unavailable (an unfinished sequence over
    /// [`crate::CONTINUATION_MAX_BYTES`]): live bytes after this point would reach the viewer as an orphaned
    /// suffix, so the caller waits for a later boundary.
    pub fn repaint(&self, history: usize) -> Result<Option<Paint>, Error> {
        match self.continuation() {
            Some(continuation) => self.assemble(history, &continuation).map(Some),
            None => Ok(None),
        }
    }

    /// [`Terminal::repaint`] for a terminal no byte will follow (its program exited): an unavailable continuation
    /// is left out instead of waited for.
    pub fn repaint_final(&self, history: usize) -> Result<Paint, Error> {
        self.assemble(history, &self.continuation().unwrap_or_default())
    }

    /// [`Terminal::repaint_final`] in at most `max` bytes, with as much of the history as fits; `None` where not even the
    /// screen does. A cell takes dozens of bytes in colour, so a scrollback that is small in memory can be a large paint.
    pub fn repaint_within(&self, max: usize) -> Result<Option<Paint>, Error> {
        let continuation = self.continuation().unwrap_or_default();
        let screen = self.assemble(NO_HISTORY, &continuation)?;
        let Some(bytes) = max.checked_sub(screen.bytes.len()) else {
            return Ok(None);
        };
        // What scrolls the history out of the screen, and the resets around it.
        let mut bytes = bytes.saturating_sub(usize::from(screen.rows) + 64);
        // Pictures and a line that goes on into the screen come on top: the second time there is room for them.
        for _ in 0..2 {
            let history = History {
                lines: usize::MAX,
                bytes: Some(bytes),
            };
            let paint = self.assemble(history, &continuation)?;
            if paint.bytes.len() <= max {
                return Ok(Some(paint));
            }
            bytes = bytes.saturating_sub(paint.bytes.len() - max);
        }
        Ok(Some(screen))
    }

    fn assemble(&self, history: impl Into<History>, continuation: &[u8]) -> Result<Paint, Error> {
        let view = View(self.raw_terminal());
        let mut bytes = Vec::new();
        view.put_saved_modes(&mut bytes)?;
        let (painted, history_lines) = paint(view, history.into(), false)?;
        bytes.extend(painted);
        self.put_mouse(&mut bytes)?;
        let win32 = self.mode(Mode::WIN32_INPUT)?;
        bytes.extend_from_slice(if win32 { b"\x1b[?9001h" } else { b"\x1b[?9001l" });
        bytes.extend_from_slice(continuation);
        let (cols, rows) = self.size()?;
        Ok(Paint {
            bytes,
            cols,
            rows,
            history_lines,
        })
    }

    /// The formatter writes the modes that are on by their numbers, and of the mouse's the last one written would be in force:
    /// the one that is comes once more, or one that is off goes off again where none is.
    fn put_mouse(&self, out: &mut Vec<u8>) -> Result<(), Error> {
        const EVENTS: [u16; 4] = [9, 1000, 1002, 1003];
        const FORMATS: [u16; 4] = [1005, 1006, 1015, 1016];
        let on = |modes: [u16; 4]| {
            let on = modes.map(|mode| self.mode(Mode::dec(mode)).map(|on| (mode, on)));
            on.into_iter().collect::<Result<Vec<_>, _>>()
        };
        let (events, formats) = (on(EVENTS)?, on(FORMATS)?);
        if !events.iter().chain(&formats).any(|(_, on)| *on) {
            return Ok(());
        }
        let in_force = MouseEncoder::in_force(self)?;
        for (modes, last) in [(events, in_force.events), (formats, in_force.format)] {
            let off = || modes.iter().find(|(_, on)| !on).map(|(mode, _)| (*mode, 'l'));
            if let Some((mode, set)) = last.map(|mode| (mode, 'h')).or_else(off) {
                out.extend_from_slice(format!("\x1b[?{mode}{set}").as_bytes());
            }
        }
        Ok(())
    }

    /// Whether the alternate screen is active.
    pub fn is_alt_screen(&self) -> Result<bool, Error> {
        View(self.raw_terminal()).alt_screen()
    }

    /// Whether a program set margins (DECSTBM, DECSLRM).
    pub(crate) fn has_margins(&self) -> Result<bool, Error> {
        let view = View(self.raw_terminal());
        let Some(cell) = view.grid_ref(0, 0) else {
            return Ok(false);
        };
        // The formatter writes the text of the cell, and behind it the margins, when they are not the screen's.
        let bytes = view.format(&span(cell, cell), GHOSTTY_FORMATTER_EXTRA_SCROLLING_REGION)?;
        let last = bytes.rsplit(|&b| b == 0x1b).next().unwrap_or_default();
        let margins = last.strip_prefix(b"[").and_then(<[u8]>::split_last);
        Ok(bytes.contains(&0x1b)
            && margins.is_some_and(|(end, numbers)| {
                matches!(end, b'r' | b's') && numbers.iter().all(|b| b.is_ascii_digit() || *b == b';')
            }))
    }
}

/// The paint of `t` and the number of history rows it includes. `under`: `t` is the main screen that the alternate one hides.
fn paint(t: View, history: History, under: bool) -> Result<(Vec<u8>, u32), Error> {
    let (cols, rows) = t.size()?;
    let last = (cols.saturating_sub(1), u32::from(rows.saturating_sub(1)));
    let alt = t.alt_screen()?;
    let mut out = RESET.to_vec();
    out.extend_from_slice(b"\x1b[?7h");
    if !alt && !under {
        t.put_left_alternate(&mut out)?;
    }
    let mut history_lines = 0;
    // The formatter only sees the active screen. A snapshot left on its main screen gives the viewer the hidden
    // main screen too, without touching this terminal or its unfinished input.
    if alt && let Some(primary) = t.primary() {
        (out, history_lines) = paint(primary.view(), history, true)?;
    }
    let available = t.history_rows()?;
    let grid = Rows { terminal: t.0, cols };
    let mut stamps = None;
    let mut lines = 0;
    if available > 0 && !alt && history.lines > 0 {
        lines = u32::try_from(history.lines).unwrap_or(u32::MAX).min(available);
        if let Some(bytes) = history.bytes {
            lines = t.rows_within(available, lines, bytes)?;
        }
    }
    if lines > 0 {
        let history = lines;
        let mut from = available.saturating_sub(history);
        let mut wraps_into_screen = grid.joins(available);
        if wraps_into_screen {
            // Keep the line entering the visible screen whole, within the history budget or three extra screens.
            // A longer wrap gets a hard break.
            let floor = available.saturating_sub(history.max(3 * u32::from(rows)));
            let mut wrap_start = available - 1;
            while wrap_start > floor && grid.joins(wrap_start) {
                wrap_start -= 1;
            }
            wraps_into_screen = !grid.joins(wrap_start);
            if wraps_into_screen {
                from = from.min(wrap_start);
            }
        }
        // Through the first cell of the screen when a line goes on into it.
        let end = if wraps_into_screen {
            (0, available)
        } else {
            (last.0, available - 1)
        };
        if from < available {
            // The text through the row a picture starts in or a prompt stands in, the picture, and on from the next row.
            let mut start = Some(from);
            let stamps = stamps.insert(Stamps::of(t, from)?);
            let mut apart = stamps.rows_before(available);
            apart.extend((from..available).filter(|&y| grid.prompt(y).is_some()));
            apart.sort_unstable();
            apart.dedup();
            for row in apart {
                let Some(from) = start else { break };
                out.extend(t.text(from, (last.0, row))?);
                out.extend_from_slice(b"\x1b[0m\x1b7\r");
                stamps.put(&mut out, row);
                out.extend_from_slice(prompt_mark(grid, row));
                out.extend_from_slice(b"\x1b8");
                let next = row + 1;
                start = (next <= end.1).then_some(next);
                if start.is_some() && !grid.joins(next) {
                    out.extend_from_slice(b"\r\n");
                }
            }
            if let Some(start) = start {
                out.extend(t.text(start, end)?);
            }
            out.extend_from_slice(b"\x1b[0m\r");
            if wraps_into_screen {
                // The first active cell continued the soft wrap across the boundary: its row stays at the top
                // for the screen paint.
                out.extend(std::iter::repeat_n(b'\n', usize::from(rows.saturating_sub(1))));
                out.extend_from_slice(b"\x1b[H");
            } else {
                // The output ends on its last row (no trailing newline): `rows` line feeds scroll every history row
                // out of the screen, and not one blank row more.
                // Not `CSI 2 J`, which takes a picture that reaches from the history into the screen away.
                out.extend(std::iter::repeat_n(b'\n', usize::from(rows)));
                out.extend_from_slice(b"\x1b[H\x1b[J");
            }
            history_lines = available - from;
        }
    }
    if alt {
        t.put_alternate(&mut out)?;
        // The main screen's pen, margins and charsets must not leak into this one.
        out.extend_from_slice(b"\x1b[!p");
        out.extend_from_slice(b"\x1b[?7h");
    }
    let stamps = match stamps {
        Some(stamps) => stamps,
        None => Stamps::of(t, available)?,
    };
    stamps.put_on_screen(&mut out, available);
    let marks = (0..u32::from(rows)).map(|y| (y + 1, prompt_mark(grid, available + y)));
    for (row, mark) in marks.filter(|(_, mark)| !mark.is_empty()) {
        out.extend_from_slice(format!("\x1b7\x1b[{row};1H").as_bytes());
        out.extend_from_slice(mark);
        out.extend_from_slice(b"\x1b8");
    }
    t.put_kept(&mut out)?;
    let top = t.grid_ref(0, available);
    if let Some((start, end)) = top.zip(t.grid_ref(last.0, available + last.1)) {
        let screen = if grid.parts(available, available + last.1).len() == 1 {
            t.format(&span(start, end), SCREEN_EXTRAS)?
        } else {
            // The text in its parts, then the rest with the first cell once more.
            out.extend_from_slice(b"\x1b[H");
            out.extend(t.text(available, (last.0, available + last.1))?);
            out.extend_from_slice(b"\x1b[0m\x1b[H");
            t.format(&span(start, start), SCREEN_EXTRAS)?
        };
        // The screen was chosen above; the formatter's own alternate-screen bits can disagree with it.
        // Synchronized output belongs to the source's viewer and would freeze a new one.
        let ignored: &[&[u8]] = &[
            b"\x1b[?2026h",
            b"\x1b[?47h",
            b"\x1b[?1047h",
            b"\x1b[?1049h",
            // It would save the cursor from where the formatter has it.
            b"\x1b[?1048h",
            b"\x1b[?7l",
            b"\x1b[4h",
        ];
        out.extend(strip(&screen, ignored));
    }
    // Only now: they change what the text above does.
    if !t.mode(Mode::dec(7))? {
        out.extend_from_slice(b"\x1b[?7l");
    }
    if t.mode(Mode::ansi(4))? {
        out.extend_from_slice(b"\x1b[4h");
    }
    let title = t.title()?;
    if !title.is_empty() {
        out.extend_from_slice(format!("\x1b]2;{title}\x1b\\").as_bytes());
    }
    Ok((out, history_lines))
}

/// What marks the cursor's row as one of a shell's prompt, if row `y` is, for the jumps from prompt to prompt; what follows is
/// output again, and nothing is printed.
fn prompt_mark(grid: Rows, y: u32) -> &'static [u8] {
    match grid.prompt(y) {
        Some(false) => b"\x1b]133;P;k=i\x1b\\\x1b]133;D\x1b\\",
        Some(true) => b"\x1b]133;P;k=c\x1b\\\x1b]133;D\x1b\\",
        None => b"",
    }
}

/// The text from `start` to `end`.
fn span(start: GhosttyGridRef, end: GhosttyGridRef) -> GhosttySelection {
    GhosttySelection {
        start,
        end,
        rectangle: false,
    }
}

/// One stamp of the painted screen.
struct Stamp {
    placed: Placed,
    pixels: Vec<u8>,
    /// Where it is painted: its column, and the first of its rows that is painted, from the top of the scrollback. None in
    /// text.
    at: Option<(u16, u32)>,
    /// How many of its rows are above that one.
    above: u32,
}

/// The stamps of one screen, by the row they are painted in.
struct Stamps(Vec<Stamp>);

impl Stamps {
    /// Those of `t`'s active screen that show when it is painted from row `top` on.
    fn of(t: View, top: u32) -> Result<Stamps, Error> {
        let stamp = |placed: Placed| {
            let (at, above) = match placed.at {
                Some((x, y)) => {
                    let above = top.saturating_sub(y);
                    (Some((x, y + above)), above)
                }
                None if placed.in_text => (None, 0),
                // Its row went out of the scrollback.
                None => return None,
            };
            (above < placed.rows).then_some(Stamp {
                pixels: graphics::pixels(t.0, placed.image)?,
                placed,
                at,
                above,
            })
        };
        let mut all: Vec<Stamp> = graphics::placements(t.0, |_| true)?
            .into_iter()
            .filter_map(stamp)
            .collect();
        all.sort_by_key(|stamp| stamp.at.map(|(_, y)| y));
        Ok(Stamps(all))
    }

    /// The rows before `end` that a picture is painted in.
    fn rows_before(&self, end: u32) -> Vec<u32> {
        let rows = self.0.iter().filter_map(|stamp| stamp.at).map(|(_, y)| y);
        let mut rows: Vec<u32> = rows.filter(|&y| y < end).collect();
        rows.dedup();
        rows
    }

    /// Places those of row `row`; the cursor is in its first column.
    fn put(&self, out: &mut Vec<u8>, row: u32) {
        for stamp in &self.0 {
            if let Some((x, y)) = stamp.at
                && y == row
            {
                out.extend_from_slice(format!("\x1b[{}G", x + 1).as_bytes());
                stamp.put(out);
            }
        }
    }

    /// Places those that start in the screen, which row `first` is the top of, and those in text. The cursor stays.
    fn put_on_screen(&self, out: &mut Vec<u8>, first: u32) {
        if self.0.is_empty() {
            return;
        }
        out.extend_from_slice(b"\x1b7");
        let mut stored = None;
        for stamp in &self.0 {
            match stamp.at {
                Some((_, y)) if y < first => {}
                Some((x, y)) => {
                    out.extend_from_slice(format!("\x1b[{};{}H", y - first + 1, x + 1).as_bytes());
                    stamp.put(out);
                }
                None => {
                    let Placed {
                        image,
                        placement,
                        cols,
                        rows,
                        ..
                    } = stamp.placed;
                    // One image, however many places it has.
                    if stored != Some(image) {
                        out.extend(picture::store(image, &stamp.pixels));
                        stored = Some(image);
                    }
                    out.extend(picture::place(image, placement, cols, rows, Place::Text));
                }
            }
        }
        out.extend_from_slice(b"\x1b8");
    }
}

impl Stamp {
    /// Stores and places it at the cursor, which stays.
    fn put(&self, out: &mut Vec<u8>) {
        let Placed {
            image,
            placement,
            cols,
            rows,
            z,
            crop: (from, shown),
            ..
        } = self.placed;
        let height = self.pixels.len() as u32 / 3;
        let shown = if shown == 0 { height.saturating_sub(from) } else { shown };
        let above = shown / rows * self.above;
        let crop = (from + above, shown - above);
        let place = Place::Cursor {
            z,
            crop: (crop != (0, height)).then_some(crop),
        };
        out.extend(picture::store(image, &self.pixels));
        out.extend(picture::place(image, placement, cols, rows - self.above, place));
    }
}

/// `haystack` without any occurrence of `needles`.
fn strip(haystack: &[u8], needles: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if let Some(needle) = needles.iter().find(|needle| haystack[i..].starts_with(needle)) {
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

/// The result of a libghostty `*_alloc` call, copied out and freed.
fn alloc(op: &'static str, call: impl FnOnce(*mut *mut u8, *mut usize) -> GhosttyResult) -> Result<Vec<u8>, Error> {
    let (mut out, mut len): (*mut u8, usize) = (ptr::null_mut(), 0);
    check(op, call(&mut out, &mut len))?;
    if out.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: on success `out` holds `len` initialized bytes, until freed below.
    let bytes = unsafe { std::slice::from_raw_parts(out, len) }.to_vec();
    // SAFETY: `out`/`len` came from an `_alloc` call with the default allocator and are freed exactly once.
    unsafe { ghostty_free(ptr::null(), out, len) };
    Ok(bytes)
}

/// Read access to a live libghostty terminal: a [`Terminal`]'s, or a [`Restored`] snapshot's.
#[derive(Clone, Copy)]
struct View(GhosttyTerminal);

impl View {
    fn get<T>(self, data: GhosttyTerminalData, out: &mut T) -> Result<(), Error> {
        // SAFETY: the terminal is live for the view's use; every caller passes the output type terminal.h documents.
        check("ghostty_terminal_get", unsafe {
            ghostty_terminal_get(self.0, data, (out as *mut T).cast())
        })
    }

    fn size(self) -> Result<(u16, u16), Error> {
        let (mut cols, mut rows) = (0u16, 0u16);
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_COLS, &mut cols)?;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_ROWS, &mut rows)?;
        Ok((cols, rows))
    }

    fn alt_screen(self) -> Result<bool, Error> {
        let mut screen: GhosttyTerminalScreen = GhosttyTerminalScreen_GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &mut screen)?;
        Ok(screen == GhosttyTerminalScreen_GHOSTTY_TERMINAL_SCREEN_ALTERNATE)
    }

    fn mode(self, mode: Mode) -> Result<bool, Error> {
        let mut config = GhosttyTerminalModeConfig {
            mode: mode.0,
            value: false,
        };
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_MODE, &mut config)?;
        Ok(config.value)
    }

    fn history_rows(self) -> Result<u32, Error> {
        let mut rows = 0usize;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS, &mut rows)?;
        Ok(u32::try_from(rows).unwrap_or(u32::MAX))
    }

    fn title(self) -> Result<String, Error> {
        let mut s = GhosttyString {
            ptr: ptr::null(),
            len: 0,
        };
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_TITLE, &mut s)?;
        if s.ptr.is_null() || s.len == 0 {
            return Ok(String::new());
        }
        // SAFETY: on success `s` borrows terminal-owned bytes valid until the next mutation; none happens here.
        Ok(String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(s.ptr, s.len) }).into_owned())
    }

    /// The cell at `x` in row `y` from the top of the scrollback.
    fn grid_ref(self, x: u16, y: u32) -> Option<GhosttyGridRef> {
        let point = GhosttyPoint {
            tag: GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x, y },
            },
        };
        let mut grid = GhosttyGridRef {
            node: ptr::null_mut(),
            x: 0,
            y: 0,
        };
        // SAFETY: the terminal is live and `grid` is a valid out pointer.
        let rc = unsafe { ghostty_terminal_grid_ref(self.0, point, &mut grid) };
        (rc == GhosttyResult_GHOSTTY_SUCCESS).then_some(grid)
    }

    /// What writes the rows from `from` on, up to column and row `to`; the cursor ends in the last one.
    fn text(self, from: u32, to: (u16, u32)) -> Result<Vec<u8>, Error> {
        let cols = self.size()?.0;
        let mut out = Vec::new();
        let rows = Rows { terminal: self.0, cols };
        for (first, last) in rows.parts(from, to.1) {
            if first > from {
                out.extend_from_slice(b"\x1b[0m\r\n");
            }
            // At a cell left empty for the wide character that starts the next row, the formatter writes that one too.
            let end = if last == to.1 { to.0 } else { cols - 1 };
            let end = end - u16::from(rows.spacer(end, last));
            if let Some((start, end)) = self.grid_ref(0, first).zip(self.grid_ref(end, last)) {
                out.extend(self.format(&span(start, end), GHOSTTY_FORMATTER_EXTRAS_NONE)?);
            }
        }
        Ok(out)
    }

    /// How many of the last `most` of `available` history rows take at most `bytes` in a paint.
    fn rows_within(self, available: u32, most: u32, mut bytes: usize) -> Result<u32, Error> {
        let last = self.size()?.0.saturating_sub(1);
        let (mut rows, mut step) = (0, MEASURED);
        while rows < most && step > 0 {
            let next = most.min(rows + step);
            // A line break follows it.
            let len = self.text(available - next, (last, available - rows - 1))?.len() + 2;
            match bytes.checked_sub(len) {
                Some(left) => (rows, bytes) = (next, left),
                None => step /= 2,
            }
        }
        Ok(rows)
    }

    /// The VT sequences recreating `selection` (untrimmed, soft-wrapped rows joined), with `extras`.
    fn format(self, selection: &GhosttySelection, extras: GhosttyFormatterExtras) -> Result<Vec<u8>, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: NULL selects the default allocator, the terminal is live and `raw` is a valid out pointer.
        check("ghostty_formatter_terminal_new", unsafe {
            ghostty_formatter_terminal_new(ptr::null(), &mut raw, self.0)
        })?;
        let formatter = Formatter(raw);
        formatter.set(
            GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_EMIT,
            &GhosttyFormatterFormat_GHOSTTY_FORMATTER_FORMAT_VT,
        )?;
        formatter.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_UNWRAP, &true)?;
        formatter.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_TRIM, &false)?;
        formatter.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_SELECTION, selection)?;
        formatter.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_EXTRAS, &extras)?;
        alloc("ghostty_formatter_format_alloc", |out, len| {
            // SAFETY: the formatter is live; NULL selects the default allocator and both out pointers are valid.
            unsafe { ghostty_formatter_format_alloc(formatter.0, ptr::null(), out, len) }
        })
    }

    /// A copy of this terminal moved to its main screen, from a snapshot; `None` when the snapshot cannot be made
    /// or restored, or the copy does not leave the alternate screen.
    fn primary(self) -> Option<Restored> {
        let snapshot = alloc("ghostty_snapshot_encode_alloc", |out, len| {
            // SAFETY: the terminal is live; NULL selects the default allocator and both out pointers are valid.
            unsafe { ghostty_snapshot_encode_alloc(self.0, ptr::null(), out, len) }
        })
        .ok()?;
        let primary = decode(&snapshot, |decoder, raw| {
            // SAFETY: the decoder is live and `raw` is a valid out pointer.
            unsafe { ghostty_snapshot_decoder_decode(decoder, raw) }
        })?;
        primary.write(TO_PRIMARY);
        (!primary.view().alt_screen().ok()?).then_some(primary)
    }
}

/// A terminal from `snapshot`, with as much of it as `read` takes from the decoder.
fn decode(
    snapshot: &[u8],
    read: impl FnOnce(GhosttySnapshotDecoder, *mut GhosttyTerminal) -> GhosttyResult,
) -> Option<Restored> {
    let stamps = STAMPS_MAX;
    let mut decoder = ptr::null_mut();
    // SAFETY: NULL selects the default allocator; `snapshot` outlives the decoder, which is freed below.
    let rc = unsafe { ghostty_snapshot_decoder_new_buf(ptr::null(), &mut decoder, snapshot.as_ptr(), snapshot.len()) };
    if rc != GhosttyResult_GHOSTTY_SUCCESS || decoder.is_null() {
        return None;
    }
    // SAFETY: the decoder is live and not yet decoding; the option takes a uint64_t pointer to a local. Failing
    // to set it leaves libghostty's own limit.
    let _ = unsafe {
        ghostty_snapshot_decoder_set(
            decoder,
            GhosttySnapshotDecoderOption_GHOSTTY_SNAPSHOT_DECODER_OPT_KITTY_IMAGE_STORAGE_LIMIT,
            (&raw const stamps).cast(),
        )
    };
    let mut raw = ptr::null_mut();
    // On success `raw` is caller-owned.
    let rc = read(decoder, &mut raw);
    // SAFETY: the decoder is live and freed exactly once; the decoded terminal does not borrow it.
    unsafe { ghostty_snapshot_decoder_free(decoder) };
    (rc == GhosttyResult_GHOSTTY_SUCCESS && !raw.is_null()).then_some(Restored(raw))
}

/// A libghostty formatter, freed on drop.
struct Formatter(GhosttyFormatter);

impl Formatter {
    fn set<T>(&self, option: GhosttyFormatterOption, value: &T) -> Result<(), Error> {
        // SAFETY: the formatter is live and every caller passes the value type formatter.h documents for `option`;
        // the formatter copies it.
        check("ghostty_formatter_set", unsafe {
            ghostty_formatter_set(self.0, option, (value as *const T).cast())
        })
    }
}

impl Drop for Formatter {
    fn drop(&mut self) {
        // SAFETY: the formatter is live and freed exactly once, here.
        unsafe { ghostty_formatter_free(self.0) };
    }
}

/// A terminal restored from a snapshot, with no callbacks; freed on drop.
struct Restored(GhosttyTerminal);

impl Restored {
    fn view(&self) -> View {
        View(self.0)
    }
}

impl Drop for Restored {
    fn drop(&mut self) {
        // SAFETY: the terminal came from the snapshot decoder, is caller-owned and freed exactly once, here.
        unsafe { ghostty_terminal_free(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_removes_every_needle_and_keeps_the_rest() {
        let ignored: &[&[u8]] = &[b"\x1b[?1049h", b"\x1b[?7l"];
        assert_eq!(strip(b"a\x1b[?1049hb\x1b[?7lc\x1b[?7h", ignored), b"abc\x1b[?7h");
        assert_eq!(strip(b"", ignored), b"");
        assert_eq!(strip(b"\x1b[?1049", ignored), b"\x1b[?1049");
    }
}
