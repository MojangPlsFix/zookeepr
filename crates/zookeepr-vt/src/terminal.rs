//! One libghostty-vt terminal: creation with zookeepr's fixed options, writes, resize and state readback.
//!
//! Options (D23, D46, PLAN §`zookeepr-vt` usage), applied in `Terminal::with_scrollback` before any byte is
//! written: continuation tracking ([`CONTINUATION_MAX_BYTES`]), the scrollback limits (`Terminal::new`: the
//! [`SCROLLBACK_MAX_LINES`] / [`SCROLLBACK_MAX_BYTES`] defaults), kitty image storage 0 (until
//! [`Terminal::enable_pictures`]), grapheme clustering
//! (mode 2027) on by default and across RIS, and the "zookeepr-oled" colours.

// bindgen names C enum values `<Enum>_<VARIANT>`; they are matched as patterns here.
#![allow(non_upper_case_globals)]

use crate::anchor::Place;
use crate::callbacks::{self, HookState, Hooks};
use crate::find::Finder;
use crate::graphics::{Split, Stamped};
use ghostty_vt_sys::*;
use std::fmt;
use std::panic::resume_unwind;
use std::ptr;

/// Default physical scrollback lines kept per terminal (D23). libghostty prunes whole pages once the limit is
/// passed, so up to a page's worth fewer may remain.
pub const SCROLLBACK_MAX_LINES: usize = 10_000;
/// Default scrollback memory per terminal (D23), page-granular in libghostty.
pub const SCROLLBACK_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Bytes of an unfinished escape or UTF-8 sequence kept for a repaint (D46). A longer unfinished sequence has no
/// continuation until the stream reaches ground again.
pub const CONTINUATION_MAX_BYTES: usize = 64 * 1024;

/// A libghostty call that failed, with its `GhosttyResult` code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    op: &'static str,
    code: GhosttyResult,
}

impl Error {
    /// The libghostty function that failed.
    pub fn op(&self) -> &'static str {
        self.op
    }

    /// The raw `GhosttyResult`.
    pub fn code(&self) -> i32 {
        self.code
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self.code {
            GhosttyResult_GHOSTTY_OUT_OF_MEMORY => "out of memory",
            GhosttyResult_GHOSTTY_INVALID_VALUE => "invalid value",
            GhosttyResult_GHOSTTY_OUT_OF_SPACE => "out of space",
            GhosttyResult_GHOSTTY_NO_VALUE => "no value",
            GhosttyResult_GHOSTTY_IO_ERROR => "I/O error",
            GhosttyResult_GHOSTTY_LIMIT_EXCEEDED => "limit exceeded",
            GhosttyResult_GHOSTTY_REJECTED => "rejected",
            GhosttyResult_GHOSTTY_UNSUPPORTED => "unsupported",
            _ => "unknown result",
        };
        write!(f, "{} failed: {name} ({})", self.op, self.code)
    }
}

impl std::error::Error for Error {}

pub(crate) fn check(op: &'static str, code: GhosttyResult) -> Result<(), Error> {
    if code == GhosttyResult_GHOSTTY_SUCCESS {
        Ok(())
    } else {
        Err(Error { op, code })
    }
}

/// A terminal mode: a DEC private mode (`CSI ? n h`) or an ANSI mode (`CSI n h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode(pub(crate) GhosttyMode);

impl Mode {
    /// Grapheme clustering (DEC 2027).
    pub const GRAPHEME_CLUSTER: Mode = Mode::dec(2027);
    /// win32-input-mode (DEC 9001), set by ConPTY and Windows programs.
    pub const WIN32_INPUT: Mode = Mode::dec(9001);

    pub const fn dec(value: u16) -> Mode {
        Mode(mode_new(value, false))
    }

    pub const fn ansi(value: u16) -> Mode {
        Mode(mode_new(value, true))
    }
}

/// `ghostty_mode_new` from modes.h, a `static inline` helper bindgen cannot emit: the value in bits 0–14, the ANSI
/// flag in bit 15.
const fn mode_new(value: u16, ansi: bool) -> GhosttyMode {
    (value & 0x7FFF) | ((ansi as u16) << 15)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Rgb {
        Rgb {
            r: (rgb >> 16) as u8,
            g: (rgb >> 8) as u8,
            b: rgb as u8,
        }
    }

    const fn ffi(self) -> GhosttyColorRgb {
        GhosttyColorRgb {
            r: self.r,
            g: self.g,
            b: self.b,
        }
    }
}

/// The default colours a terminal draws with and reports (OSC 4/10/11/12 queries).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// Palette entries 0–15; 16–255 are the standard xterm cube and grey ramp.
    pub ansi: [Rgb; 16],
}

impl Colors {
    /// "zookeepr-oled" (docs/ui/ui-spec.toml `[colors.ansi]`, research/ui-stack.md §5): true black background.
    pub const ZOOKEEPR_OLED: Colors = Colors {
        foreground: Rgb::hex(0xd0d0d0),
        background: Rgb::hex(0x000000),
        cursor: Rgb::hex(0xd0d0d0),
        ansi: [
            Rgb::hex(0x1e1e1e),
            Rgb::hex(0xe06c75),
            Rgb::hex(0x98c379),
            Rgb::hex(0xe5c07b),
            Rgb::hex(0x61afef),
            Rgb::hex(0xc678dd),
            Rgb::hex(0x56b6c2),
            Rgb::hex(0xd0d0d0),
            Rgb::hex(0x6b6b6b),
            Rgb::hex(0xff8b8b),
            Rgb::hex(0xb5e08f),
            Rgb::hex(0xf5d59a),
            Rgb::hex(0x8cc4ff),
            Rgb::hex(0xdda0f0),
            Rgb::hex(0x7fd3dc),
            Rgb::hex(0xf0f0f0),
        ],
    };
}

impl Default for Colors {
    fn default() -> Colors {
        Colors::ZOOKEEPR_OLED
    }
}

/// The full 256-entry palette for `ansi`: xterm's 6×6×6 cube (16–231) and grey ramp (232–255) above it.
fn palette(ansi: &[Rgb; 16]) -> [GhosttyColorRgb; 256] {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let mut out = [GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = match i {
            0..16 => ansi[i].ffi(),
            16..232 => {
                let c = i - 16;
                GhosttyColorRgb {
                    r: LEVELS[c / 36],
                    g: LEVELS[c / 6 % 6],
                    b: LEVELS[c % 6],
                }
            }
            _ => {
                let v = 8 + 10 * (i - 232) as u8;
                GhosttyColorRgb { r: v, g: v, b: v }
            }
        };
    }
    out
}

/// A cell's colour as the program set it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// The terminal default (foreground or background).
    Default,
    Palette(u8),
    Rgb(Rgb),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellWidth {
    Narrow,
    /// The first cell of a two-column character.
    Wide,
    /// The second cell of a two-column character (no text of its own).
    SpacerTail,
    /// The last column of a row whose wide character wrapped to the next row.
    SpacerHead,
}

/// One cell of the active area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The grapheme cluster; empty for a blank cell.
    pub text: String,
    pub width: CellWidth,
    pub fg: Color,
    pub bg: Color,
    /// Written dim, as programs write what is a hint and no text of the user's.
    pub faint: bool,
}

/// Memory held by a terminal's screens (`GHOSTTY_TERMINAL_DATA_MEMORY_USAGE`), primary plus alternate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryUsage {
    /// Physical bytes of grid pages (screen and scrollback); the figure to budget against.
    pub resident_bytes: u64,
    /// Bytes of stored Kitty graphics images.
    pub image_bytes: u64,
}

/// One libghostty-vt terminal and its hooks. Not `Sync`: every call, including reads, must be serialized.
pub struct Terminal {
    raw: GhosttyTerminal,
    /// Owned (from `Box::into_raw`), registered as userdata; freed after `raw` in `Drop`.
    state: *mut HookState,
    /// The search in progress (`find.rs`).
    pub(crate) finder: Option<Finder>,
    /// Where the output stands in a graphics command; None while pictures are off (`graphics.rs`).
    pub(crate) split: Option<Split>,
    /// What came in of stamps: on the main screen and on the alternate one.
    pub(crate) stamped: [Stamped; 2],
    pub(crate) anchor: Place,
    /// The last cell of the selection.
    pub(crate) selected: Place,
}

// SAFETY: libghostty keeps no thread-affine state in a terminal or its search (no thread-locals, no thread handles); it
// only asks that calls on one terminal are serialized, which `&mut self` / `!Sync` guarantee. The hook state holds only `Send`
// closures and a `Send` panic payload, so moving both to another thread is sound.
unsafe impl Send for Terminal {}

impl Terminal {
    /// A `cols`×`rows` terminal with zookeepr's options, the default scrollback limits and the given hooks, ready
    /// for its first PTY byte.
    pub fn new(cols: u16, rows: u16, hooks: Hooks) -> Result<Terminal, Error> {
        Terminal::with_scrollback(cols, rows, hooks, SCROLLBACK_MAX_LINES, SCROLLBACK_MAX_BYTES)
    }

    /// [`Terminal::new`] keeping at most `max_lines` physical scrollback lines in at most `max_bytes` (both
    /// page-granular, D23).
    pub fn with_scrollback(
        cols: u16,
        rows: u16,
        hooks: Hooks,
        max_lines: usize,
        max_bytes: usize,
    ) -> Result<Terminal, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: NULL selects the default allocator and `raw` is a valid out pointer.
        check("ghostty_terminal_new", unsafe {
            ghostty_terminal_new(ptr::null(), &mut raw, cols, rows)
        })?;
        if raw.is_null() {
            return Err(Error {
                op: "ghostty_terminal_new",
                code: GhosttyResult_GHOSTTY_OUT_OF_MEMORY,
            });
        }
        let state = Box::into_raw(Box::new(HookState::new(hooks)));
        // From here `Drop` frees both, also when configuring fails.
        let mut terminal = Terminal {
            raw,
            state,
            finder: None,
            split: None,
            stamped: Default::default(),
            anchor: Default::default(),
            selected: Default::default(),
        };
        terminal.configure(max_lines, max_bytes)?;
        Ok(terminal)
    }

    fn configure(&mut self, max_lines: usize, max_bytes: usize) -> Result<(), Error> {
        // Continuation tracking first: it only covers bytes written after it is on (terminal.h).
        self.set_size_t(
            GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES,
            CONTINUATION_MAX_BYTES,
        )?;
        self.set_size_t(
            GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
            max_lines,
        )?;
        self.set_size_t(
            GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
            max_bytes,
        )?;
        let no_images: u64 = 0;
        // SAFETY: `raw` is live; the option takes a uint64_t pointer to a local.
        let rc = unsafe {
            ghostty_terminal_set(
                self.raw,
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                (&raw const no_images).cast(),
            )
        };
        // UNSUPPORTED: the library was built without Kitty graphics, which is just as off.
        if rc != GhosttyResult_GHOSTTY_UNSUPPORTED {
            check("ghostty_terminal_set(KITTY_IMAGE_STORAGE_LIMIT)", rc)?;
        }
        let cluster = GhosttyTerminalModeConfig {
            mode: Mode::GRAPHEME_CLUSTER.0,
            value: true,
        };
        // SAFETY: `raw` is live; MODE_DEFAULT takes a GhosttyTerminalModeConfig pointer to a local.
        check("ghostty_terminal_set(MODE_DEFAULT)", unsafe {
            ghostty_terminal_set(
                self.raw,
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_MODE_DEFAULT,
                (&raw const cluster).cast(),
            )
        })?;
        self.set_colors(&Colors::ZOOKEEPR_OLED)?;
        // SAFETY: `raw` is live and `state` is the uniquely owned hook state, freed only after `raw` in `Drop`.
        unsafe { callbacks::register(self.raw, self.state) }
    }

    fn set_size_t(&mut self, option: GhosttyTerminalOption, value: usize) -> Result<(), Error> {
        // SAFETY: `raw` is live; the size options take a size_t pointer to a local.
        check("ghostty_terminal_set", unsafe {
            ghostty_terminal_set(self.raw, option, (&raw const value).cast())
        })
    }

    /// Whether a resize may bring rows back out of the scrollback (libghostty's default: a taller screen with the
    /// cursor on its last row, a wider one whose text needs fewer rows). Off for a program behind a console host
    /// (ConPTY), whose screen has no scrollback to bring back: the rows are added below, and the cursor and every
    /// line stay where the host has them. Survives a full reset.
    pub fn set_resize_pulls_scrollback(&mut self, on: bool) -> Result<(), Error> {
        // SAFETY: `raw` is live; the option takes a bool pointer to a local.
        check("ghostty_terminal_set(RESIZE_PULL_SCROLLBACK)", unsafe {
            ghostty_terminal_set(
                self.raw,
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_RESIZE_PULL_SCROLLBACK,
                (&raw const on).cast(),
            )
        })
    }

    /// Sets the default foreground, background, cursor and palette.
    pub fn set_colors(&mut self, colors: &Colors) -> Result<(), Error> {
        for (option, rgb) in [
            (
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
                colors.foreground,
            ),
            (
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
                colors.background,
            ),
            (GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, colors.cursor),
        ] {
            let rgb = rgb.ffi();
            // SAFETY: `raw` is live; the colour options take a GhosttyColorRgb pointer to a local.
            check("ghostty_terminal_set(COLOR)", unsafe {
                ghostty_terminal_set(self.raw, option, (&raw const rgb).cast())
            })?;
        }
        let palette = palette(&colors.ansi);
        // SAFETY: `raw` is live; COLOR_PALETTE takes a pointer to exactly 256 GhosttyColorRgb values.
        check("ghostty_terminal_set(COLOR_PALETTE)", unsafe {
            ghostty_terminal_set(
                self.raw,
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                palette.as_ptr().cast(),
            )
        })
    }

    /// Parses PTY output. Hooks run during the call; a panicking hook resumes here once libghostty has returned
    /// (the terminal stays valid, and the rest of `bytes` is still parsed, with hooks skipped).
    pub fn write(&mut self, bytes: &[u8]) {
        if self.split.is_some() {
            self.write_stamps(bytes);
        } else {
            self.write_raw(bytes);
        }
        self.wrote();
    }

    /// Gives libghostty `bytes` as they are.
    pub(crate) fn write_raw(&mut self, bytes: &[u8]) {
        // SAFETY: `raw` is live and `bytes` is readable for its length; hooks reach the state through userdata while
        // this function holds no reference to it.
        unsafe { ghostty_terminal_vt_write(self.raw, bytes.as_ptr(), bytes.len()) };
    }

    /// After a write.
    pub(crate) fn wrote(&mut self) {
        self.changed();
        self.resume_hook_panic();
    }

    /// Resizes the grid (reflowing the primary screen) and records the cell size in pixels for size reports.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_width_px: u32, cell_height_px: u32) -> Result<(), Error> {
        // SAFETY: `raw` is live; a resize may run hooks (mode 2048 size reports), as in `write`.
        let rc = unsafe { ghostty_terminal_resize(self.raw, cols, rows, cell_width_px, cell_height_px) };
        self.changed();
        self.resume_hook_panic();
        check("ghostty_terminal_resize", rc)
    }

    /// What a search last read is out of date.
    pub(crate) fn changed(&mut self) {
        if let Some(finder) = &mut self.finder {
            finder.stale = true;
        }
    }

    fn resume_hook_panic(&mut self) {
        // SAFETY: libghostty has returned, so no hook runs; `&mut self` makes this the only reference to the state.
        if let Some(payload) = unsafe { &mut *self.state }.take_panic() {
            resume_unwind(payload);
        }
    }

    pub(crate) fn get<T>(&self, data: GhosttyTerminalData, out: &mut T) -> Result<(), Error> {
        // SAFETY: `raw` is live; every caller passes the output type terminal.h documents for `data`.
        check("ghostty_terminal_get", unsafe {
            ghostty_terminal_get(self.raw, data, (out as *mut T).cast())
        })
    }

    /// `(cols, rows)`.
    pub fn size(&self) -> Result<(u16, u16), Error> {
        let (mut cols, mut rows) = (0u16, 0u16);
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_COLS, &mut cols)?;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_ROWS, &mut rows)?;
        Ok((cols, rows))
    }

    /// The cursor's `(x, y)` in the active area.
    pub fn cursor(&self) -> Result<(u16, u16), Error> {
        let (mut x, mut y) = (0u16, 0u16);
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_CURSOR_X, &mut x)?;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_CURSOR_Y, &mut y)?;
        Ok((x, y))
    }

    /// The window title (OSC 0/2), empty when unset.
    pub fn title(&self) -> Result<String, Error> {
        let mut s = GhosttyString {
            ptr: ptr::null(),
            len: 0,
        };
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_TITLE, &mut s)?;
        if s.ptr.is_null() || s.len == 0 {
            return Ok(String::new());
        }
        // SAFETY: on success `s` borrows terminal-owned bytes valid until the next mutation, which `&self` excludes.
        Ok(String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(s.ptr, s.len) }).into_owned())
    }

    /// The current value of a mode, read from libghostty's own mode state (mode 9001 included, D46).
    pub fn mode(&self, mode: Mode) -> Result<bool, Error> {
        let mut config = GhosttyTerminalModeConfig {
            mode: mode.0,
            value: false,
        };
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_MODE, &mut config)?;
        Ok(config.value)
    }

    /// Whether the parser is between sequences (no unfinished escape or UTF-8 sequence).
    pub fn is_ground(&self) -> Result<bool, Error> {
        let mut ground = false;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_VT_GROUND, &mut ground)?;
        Ok(ground)
    }

    /// The bytes that recreate the unfinished sequence at the end of the last write (empty at ground), or `None`
    /// when they are unavailable because the sequence outgrew [`CONTINUATION_MAX_BYTES`].
    pub fn continuation(&self) -> Option<Vec<u8>> {
        let mut needed = 0usize;
        // SAFETY: `raw` is live; a NULL buffer of length 0 is the documented size query.
        let rc = unsafe { ghostty_terminal_continuation_buf(self.raw, ptr::null_mut(), 0, &mut needed) };
        match rc {
            GhosttyResult_GHOSTTY_SUCCESS => return Some(Vec::new()),
            GhosttyResult_GHOSTTY_OUT_OF_SPACE => {}
            _ => return None,
        }
        let mut buf = vec![0u8; needed];
        let mut written = 0usize;
        // SAFETY: `raw` is live and `buf` is writable for its length.
        let rc = unsafe { ghostty_terminal_continuation_buf(self.raw, buf.as_mut_ptr(), buf.len(), &mut written) };
        (rc == GhosttyResult_GHOSTTY_SUCCESS).then(|| {
            buf.truncate(written);
            buf
        })
    }

    /// Rows of scrollback above the active area.
    pub fn scrollback_rows(&self) -> Result<usize, Error> {
        let mut rows = 0usize;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS, &mut rows)?;
        Ok(rows)
    }

    pub fn memory_usage(&self) -> Result<MemoryUsage, Error> {
        let mut usage = GhosttyTerminalMemoryUsage {
            size: size_of::<GhosttyTerminalMemoryUsage>(),
            compression_supported: false,
            primary_pages: 0,
            primary_virtual_bytes: 0,
            primary_resident_bytes: 0,
            primary_compressed_pages: 0,
            primary_compressed_bytes: 0,
            primary_image_bytes: 0,
            alternate_pages: 0,
            alternate_virtual_bytes: 0,
            alternate_resident_bytes: 0,
            alternate_compressed_pages: 0,
            alternate_compressed_bytes: 0,
            alternate_image_bytes: 0,
        };
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_MEMORY_USAGE, &mut usage)?;
        Ok(MemoryUsage {
            resident_bytes: usage.primary_resident_bytes + usage.alternate_resident_bytes,
            image_bytes: usage.primary_image_bytes + usage.alternate_image_bytes,
        })
    }

    /// A number that changes when the terminal did something after which compressing its scrollback is worthwhile
    /// again.
    pub fn compression_activity(&self) -> Result<u64, Error> {
        let mut activity = 0;
        // SAFETY: `raw` is this terminal's and `activity` a valid out pointer.
        check("ghostty_terminal_compression_activity", unsafe {
            ghostty_terminal_compression_activity(self.raw, &mut activity)
        })?;
        Ok(activity)
    }

    /// One bounded step of compressing the scrollback, which reading it undoes by itself: nothing it holds changes.
    /// Whether another step has something to do.
    pub fn compress_step(&mut self) -> Result<bool, Error> {
        let mut result = GhosttyTerminalCompressionResult_GHOSTTY_TERMINAL_COMPRESSION_RESULT_UNSUPPORTED;
        // SAFETY: `raw` is this terminal's, held exclusively, and `result` a valid out pointer.
        check("ghostty_terminal_compress", unsafe {
            ghostty_terminal_compress(
                self.raw,
                GhosttyTerminalCompressionMode_GHOSTTY_TERMINAL_COMPRESSION_MODE_INCREMENTAL,
                &mut result,
            )
        })?;
        Ok(result == GhosttyTerminalCompressionResult_GHOSTTY_TERMINAL_COMPRESSION_RESULT_PENDING)
    }

    /// The cell at column `x`, row `y` of the active area.
    pub fn cell(&self, x: u16, y: u32) -> Result<Cell, Error> {
        let point = GhosttyPoint {
            tag: GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x, y },
            },
        };
        let mut grid = GhosttyGridRef {
            node: ptr::null_mut(),
            x: 0,
            y: 0,
        };
        // SAFETY: `raw` is live and `grid` is a valid out pointer.
        check("ghostty_terminal_grid_ref", unsafe {
            ghostty_terminal_grid_ref(self.raw, point, &mut grid)
        })?;
        // The grid ref stays valid until the next mutation, which `&self` excludes.
        let width = width(&grid)?;
        let text = graphemes(&grid)?.into_iter().filter_map(char::from_u32).collect();
        let style = style(&grid)?;
        Ok(Cell {
            text,
            width,
            fg: color(style.fg_color),
            bg: color(style.bg_color),
            faint: u32::from(style.flags) & GHOSTTY_STYLE_FLAG_FAINT != 0,
        })
    }
}

impl Terminal {
    /// The libghostty handle, for the encoders in `input.rs`. Valid while `self` is borrowed.
    pub(crate) fn raw_terminal(&self) -> GhosttyTerminal {
        self.raw
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // SAFETY: `raw` is live and freed exactly once, here; freeing runs no callbacks.
        unsafe { ghostty_terminal_free(self.raw) };
        // SAFETY: `state` came from `Box::into_raw` in `new`, and the only other holder (the terminal) is gone.
        drop(unsafe { Box::from_raw(self.state) });
    }
}

/// The width of the cell at `grid`, which must be current.
pub(crate) fn width(grid: &GhosttyGridRef) -> Result<CellWidth, Error> {
    let mut cell: GhosttyCell = 0;
    // SAFETY: `grid` is a valid ref and `cell` a valid out pointer.
    check("ghostty_grid_ref_cell", unsafe {
        ghostty_grid_ref_cell(grid, &mut cell)
    })?;
    let mut wide: GhosttyCellWide = 0;
    // SAFETY: CELL_DATA_WIDE writes a GhosttyCellWide.
    check("ghostty_cell_get(WIDE)", unsafe {
        ghostty_cell_get(cell, GhosttyCellData_GHOSTTY_CELL_DATA_WIDE, (&raw mut wide).cast())
    })?;
    Ok(match wide {
        GhosttyCellWide_GHOSTTY_CELL_WIDE_WIDE => CellWidth::Wide,
        GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_TAIL => CellWidth::SpacerTail,
        GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_HEAD => CellWidth::SpacerHead,
        _ => CellWidth::Narrow,
    })
}

/// The style of the cell at `grid`, which must be current.
/// The default style, for the library to write over.
pub(crate) fn blank_style() -> GhosttyStyle {
    let none = GhosttyStyleColor {
        tag: 0,
        value: GhosttyStyleColorValue { palette: 0 },
    };
    GhosttyStyle {
        fg_color: none,
        bg_color: none,
        underline_color: none,
        flags: 0,
        reserved: 0,
    }
}

fn style(grid: &GhosttyGridRef) -> Result<GhosttyStyle, Error> {
    let mut style = blank_style();
    // SAFETY: `grid` is a valid ref and `style` a valid out pointer.
    check("ghostty_grid_ref_style", unsafe {
        ghostty_grid_ref_style(grid, &mut style)
    })?;
    Ok(style)
}

/// The codepoints of the cell at `grid`.
pub(crate) fn graphemes(grid: &GhosttyGridRef) -> Result<Vec<u32>, Error> {
    let mut buf = vec![0u32; 8];
    let mut written = 0usize;
    // SAFETY: `grid` is a valid ref and `buf` is writable for `buf.len()` codepoints.
    let mut rc = unsafe { ghostty_grid_ref_graphemes(grid, buf.as_mut_ptr(), buf.len(), &mut written) };
    if rc == GhosttyResult_GHOSTTY_OUT_OF_SPACE {
        buf.resize(written, 0);
        // SAFETY: as above, with the size libghostty asked for.
        rc = unsafe { ghostty_grid_ref_graphemes(grid, buf.as_mut_ptr(), buf.len(), &mut written) };
    }
    check("ghostty_grid_ref_graphemes", rc)?;
    buf.truncate(written);
    Ok(buf)
}

fn color(c: GhosttyStyleColor) -> Color {
    match GhosttyStyleColorTag::from(c.tag) {
        // SAFETY: the tag says `palette` is the active union field (style.h).
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_PALETTE => Color::Palette(unsafe { c.value.palette }),
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_RGB => {
            // SAFETY: the tag says `rgb` is the active union field (style.h).
            let rgb = unsafe { c.value.rgb };
            Color::Rgb(Rgb {
                r: rgb.r,
                g: rgb.g,
                b: rgb.b,
            })
        }
        _ => Color::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_pack_like_ghostty_mode_new() {
        assert_eq!(Mode::WIN32_INPUT.0, 9001);
        assert_eq!(Mode::GRAPHEME_CLUSTER.0, 2027);
        assert_eq!(Mode::ansi(4).0, 0x8004);
        assert_eq!(Mode::dec(0xFFFF).0, 0x7FFF);
        assert_eq!(Mode::ansi(0xFFFF).0, 0xFFFF);
    }

    #[test]
    fn palette_extends_ansi_with_the_xterm_cube_and_grey_ramp() {
        let p = palette(&Colors::ZOOKEEPR_OLED.ansi);
        let rgb = |i: usize| (p[i].r, p[i].g, p[i].b);
        assert_eq!(rgb(0), (0x1e, 0x1e, 0x1e));
        assert_eq!(rgb(1), (0xe0, 0x6c, 0x75));
        assert_eq!(rgb(15), (0xf0, 0xf0, 0xf0));
        assert_eq!(rgb(16), (0, 0, 0));
        assert_eq!(rgb(17), (0, 0, 95));
        assert_eq!(rgb(22), (0, 95, 0));
        assert_eq!(rgb(52), (95, 0, 0));
        assert_eq!(rgb(208), (255, 135, 0));
        assert_eq!(rgb(231), (255, 255, 255));
        assert_eq!(rgb(232), (8, 8, 8));
        assert_eq!(rgb(255), (238, 238, 238));
    }

    #[test]
    fn rgb_hex_splits_channels() {
        assert_eq!(
            Rgb::hex(0x123456),
            Rgb {
                r: 0x12,
                g: 0x34,
                b: 0x56
            }
        );
    }

    #[test]
    fn error_names_the_call_and_result() {
        let e = Error {
            op: "ghostty_terminal_resize",
            code: GhosttyResult_GHOSTTY_INVALID_VALUE,
        };
        assert_eq!(e.to_string(), "ghostty_terminal_resize failed: invalid value (-2)");
        assert_eq!((e.op(), e.code()), ("ghostty_terminal_resize", -2));
        assert_eq!(check("x", GhosttyResult_GHOSTTY_SUCCESS), Ok(()));
    }
}
