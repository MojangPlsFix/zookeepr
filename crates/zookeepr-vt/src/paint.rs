//! Repaint of a terminal onto a fresh one (M1.T9, D46, PLAN §Attach): the screen with its history, modes, cursor
//! and title ([`Terminal::paint_with_reflow`]), then mode 9001 from Ghostty's own mode state, then the parser
//! continuation captured at the same byte boundary, appended last ([`Terminal::repaint`]).
//!
//! A paint is meant for a terminal of the source's size, freshly created: the app discards its mirror on
//! `PAINT_BEGIN` and creates a new one at the painted size. With `reflow`, soft wraps are kept so that the viewer
//! reflows like the source on its next resize.
//!
//! Derived from herdr-core crates/ghostty-vt/src/lib.rs (`paint`, `paint_with_reflow`, `continues_wrap`,
//! `format_with`, `strip`, `alloc_call`) and crates/herdr-core/src/viewers.rs (`first_paint`, `paint_state`),
//! Apache-2.0; modified: the libghostty-vt 1.1.0 formatter options and extras bitmask, a history budget of 0 paints
//! no history at all (recovery paints, D46), errors are returned instead of an empty paint, mode 9001 is read
//! from Ghostty and the continuation is appended by [`Terminal::repaint`], whose `None` tells the caller to wait
//! for the next boundary; no OSC 7501 records are replayed (status reaches the app as events).

// bindgen names C enum values `<Enum>_<VARIANT>`.
#![allow(non_upper_case_globals)]

use std::ptr;

use crate::terminal::{Error, Mode, Terminal, check};
use ghostty_vt_sys::*;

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

impl Terminal {
    /// Bytes that repaint this terminal on a fresh terminal of its size: up to `history` scrollback lines of the
    /// main screen (none for 0), then the active screen with its modes, cursor and title. While the alternate screen
    /// is active, the hidden main screen and its history are painted first. `reflow` keeps soft wraps (and paints
    /// with autowrap on), for a viewer at the source grid.
    pub fn paint_with_reflow(&self, history: usize, reflow: bool) -> Result<Vec<u8>, Error> {
        paint(View(self.raw_terminal()), history, reflow).map(|(bytes, _)| bytes)
    }

    /// The repaint at this byte boundary (with reflow), the continuation appended last; `None` while the
    /// continuation is unavailable (an unfinished sequence over [`crate::CONTINUATION_MAX_BYTES`]): live bytes
    /// after this point would reach the viewer as an orphaned suffix, so the caller waits for a later boundary.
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

    fn assemble(&self, history: usize, continuation: &[u8]) -> Result<Paint, Error> {
        let (mut bytes, history_lines) = paint(View(self.raw_terminal()), history, true)?;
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

    /// Whether the alternate screen is active.
    pub fn is_alt_screen(&self) -> Result<bool, Error> {
        View(self.raw_terminal()).alt_screen()
    }
}

/// The paint of `t` and the number of history rows it includes.
fn paint(t: View, history: usize, reflow: bool) -> Result<(Vec<u8>, u32), Error> {
    let (cols, rows) = t.size()?;
    let last = (cols.saturating_sub(1), u32::from(rows.saturating_sub(1)));
    let alt = t.alt_screen()?;
    let mut out = RESET.to_vec();
    if reflow {
        out.extend_from_slice(b"\x1b[?7h");
    }
    let mut history_lines = 0;
    // The formatter only sees the active screen. A snapshot left on its main screen gives the viewer the hidden
    // main screen too, without touching this terminal or its unfinished input.
    if alt && let Some(primary) = t.primary() {
        (out, history_lines) = paint(primary.view(), history, reflow)?;
    }
    let available = t.history_rows()?;
    if available > 0 && !alt && history > 0 {
        let history = u32::try_from(history).unwrap_or(u32::MAX);
        let mut from = available.saturating_sub(history);
        let mut wraps_into_screen = reflow && t.continues_wrap(GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE, 0);
        if wraps_into_screen {
            // Keep the line entering the visible screen whole, within the history budget or three extra screens.
            // A longer wrap gets a hard break.
            let floor = available.saturating_sub(history.max(3 * u32::from(rows)));
            let mut wrap_start = available - 1;
            while wrap_start > floor && t.continues_wrap(GhosttyPointTag_GHOSTTY_POINT_TAG_HISTORY, wrap_start) {
                wrap_start -= 1;
            }
            wraps_into_screen = !t.continues_wrap(GhosttyPointTag_GHOSTTY_POINT_TAG_HISTORY, wrap_start);
            if wraps_into_screen {
                from = from.min(wrap_start);
            }
        }
        let end = if wraps_into_screen {
            t.grid_ref(GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE, 0, 0)
        } else {
            t.grid_ref(GhosttyPointTag_GHOSTTY_POINT_TAG_HISTORY, last.0, available - 1)
        };
        if from < available
            && let Some((start, end)) = t.grid_ref(GhosttyPointTag_GHOSTTY_POINT_TAG_HISTORY, 0, from).zip(end)
        {
            let selection = GhosttySelection {
                start,
                end,
                rectangle: false,
            };
            out.extend(t.format(&selection, GHOSTTY_FORMATTER_EXTRAS_NONE, reflow)?);
            out.extend_from_slice(b"\x1b[0m\r");
            if wraps_into_screen {
                // The first active cell continued the soft wrap across the boundary: its row stays at the top
                // for the screen paint.
                out.extend(std::iter::repeat_n(b'\n', usize::from(rows.saturating_sub(1))));
                out.extend_from_slice(b"\x1b[H");
            } else {
                // The output ends on its last row (no trailing newline): `rows` line feeds scroll every history row
                // out of the screen, and not one blank row more.
                out.extend(std::iter::repeat_n(b'\n', usize::from(rows)));
                out.extend_from_slice(b"\x1b[H\x1b[2J");
            }
            history_lines = available - from;
        }
    }
    if alt {
        // The main screen's pen, margins and charsets must not leak into this one.
        out.extend_from_slice(b"\x1b[?1049h\x1b[!p");
        if reflow {
            out.extend_from_slice(b"\x1b[?7h");
        }
    }
    if let Some((start, end)) = t
        .grid_ref(GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE, 0, 0)
        .zip(t.grid_ref(GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE, last.0, last.1))
    {
        let selection = GhosttySelection {
            start,
            end,
            rectangle: false,
        };
        let screen = t.format(&selection, SCREEN_EXTRAS, reflow)?;
        // The screen was chosen above; the formatter's own alternate-screen bits can disagree with it.
        // Synchronized output belongs to the source's viewer and would freeze a new one.
        let ignored: &[&[u8]] = if reflow {
            &[
                b"\x1b[?2026h",
                b"\x1b[?47h",
                b"\x1b[?1047h",
                b"\x1b[?1049h",
                b"\x1b[?7l",
            ]
        } else {
            &[b"\x1b[?2026h", b"\x1b[?47h", b"\x1b[?1047h", b"\x1b[?1049h"]
        };
        out.extend(strip(&screen, ignored));
    }
    if reflow && !t.dec_mode(7)? {
        out.extend_from_slice(b"\x1b[?7l");
    }
    let title = t.title()?;
    if !title.is_empty() {
        out.extend_from_slice(format!("\x1b]2;{title}\x1b\\").as_bytes());
    }
    Ok((out, history_lines))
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

    fn dec_mode(self, mode: u16) -> Result<bool, Error> {
        let mut config = GhosttyTerminalModeConfig {
            mode: mode & 0x7FFF,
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

    fn grid_ref(self, tag: GhosttyPointTag, x: u16, y: u32) -> Option<GhosttyGridRef> {
        let point = GhosttyPoint {
            tag,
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

    /// Whether row `y` (in `tag` space) continues a soft wrap from the row above.
    fn continues_wrap(self, tag: GhosttyPointTag, y: u32) -> bool {
        let Some(grid) = self.grid_ref(tag, 0, y) else {
            return false;
        };
        let mut row: GhosttyRow = 0;
        let mut wrapped = false;
        // SAFETY: `grid` is a valid ref until the next mutation (none here); ROW_DATA_WRAP_CONTINUATION writes a bool.
        unsafe {
            ghostty_grid_ref_row(&grid, &mut row) == GhosttyResult_GHOSTTY_SUCCESS
                && ghostty_row_get(
                    row,
                    GhosttyRowData_GHOSTTY_ROW_DATA_WRAP_CONTINUATION,
                    (&raw mut wrapped).cast(),
                ) == GhosttyResult_GHOSTTY_SUCCESS
                && wrapped
        }
    }

    /// The VT sequences recreating `selection` (untrimmed), with `extras`; `unwrap` joins soft-wrapped rows.
    fn format(
        self,
        selection: &GhosttySelection,
        extras: GhosttyFormatterExtras,
        unwrap: bool,
    ) -> Result<Vec<u8>, Error> {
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
        formatter.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_UNWRAP, &unwrap)?;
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
        let mut decoder = ptr::null_mut();
        // SAFETY: NULL selects the default allocator; `snapshot` outlives the decoder, which is freed below.
        let rc =
            unsafe { ghostty_snapshot_decoder_new_buf(ptr::null(), &mut decoder, snapshot.as_ptr(), snapshot.len()) };
        if rc != GhosttyResult_GHOSTTY_SUCCESS || decoder.is_null() {
            return None;
        }
        let no_images: u64 = 0;
        // SAFETY: the decoder is live and not yet decoding; the option takes a uint64_t pointer to a local. Failing
        // to set it only keeps images the copy never paints.
        let _ = unsafe {
            ghostty_snapshot_decoder_set(
                decoder,
                GhosttySnapshotDecoderOption_GHOSTTY_SNAPSHOT_DECODER_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                (&raw const no_images).cast(),
            )
        };
        let mut raw = ptr::null_mut();
        // SAFETY: the decoder is live and `raw` is a valid out pointer; on success `raw` is caller-owned.
        let rc = unsafe { ghostty_snapshot_decoder_decode(decoder, &mut raw) };
        // SAFETY: the decoder is live and freed exactly once; the decoded terminal does not borrow it.
        unsafe { ghostty_snapshot_decoder_free(decoder) };
        if rc != GhosttyResult_GHOSTTY_SUCCESS || raw.is_null() {
            return None;
        }
        let primary = Restored(raw);
        // SAFETY: `raw` is live and registers no callbacks; the bytes are readable for their length.
        unsafe { ghostty_terminal_vt_write(raw, TO_PRIMARY.as_ptr(), TO_PRIMARY.len()) };
        (!primary.view().alt_screen().ok()?).then_some(primary)
    }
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
