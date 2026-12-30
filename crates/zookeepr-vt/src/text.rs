//! Plain-text read, selection and scrollback viewport (M1.T4).
//!
//! - [`Terminal::read_text`]: the last N lines of scrollback plus screen as plain text, for `terminal read`. Wrapped
//!   rows are joined into the line the program wrote and trailing blanks are trimmed, so one logical line counts once.
//! - Selection: [`Terminal::select`] turns a press/drag between two cells into a cell, word or line selection and
//!   installs it as the terminal's own selection (tracked by libghostty, so it follows scrollback);
//!   [`Terminal::select_all`], [`Terminal::selection`], [`Terminal::clear_selection`] and
//!   [`Terminal::selection_format_alloc`] (the text a copy puts on the clipboard).
//! - Viewport: [`Terminal::scroll_viewport`] and [`Terminal::scrollbar`].
//!
//! Click counting, timing and drag autoscroll are UI policy: the app maps a click count with
//! [`Gesture::for_click_count`] and calls [`Terminal::select`] with the press cell as `anchor` and the pointer cell
//! as `to`. Nothing here depends on the viewport position except cells given in [`Space::Viewport`] coordinates.

use crate::placeholder::blanked;
use crate::terminal::{Error, Terminal, check};
use crate::wraps::Rows;
use ghostty_vt_sys::*;
use std::ptr;

/// The coordinate system of a [`Pos`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// Row 0 is the top of the active area (where the cursor moves).
    Active,
    /// Row 0 is the top of what the viewport shows now (changes when scrolled).
    Viewport,
    /// Row 0 is the top of the scrollback; scrollback and active area together.
    Screen,
}

/// A cell address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    pub space: Space,
    pub x: u16,
    pub y: u32,
}

impl Pos {
    pub const fn active(x: u16, y: u32) -> Pos {
        Pos {
            space: Space::Active,
            x,
            y,
        }
    }

    pub const fn viewport(x: u16, y: u32) -> Pos {
        Pos {
            space: Space::Viewport,
            x,
            y,
        }
    }

    pub const fn screen(x: u16, y: u32) -> Pos {
        Pos {
            space: Space::Screen,
            x,
            y,
        }
    }

    pub(crate) fn point(self) -> GhosttyPoint {
        GhosttyPoint {
            tag: space_tag(self.space),
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x: self.x, y: self.y },
            },
        }
    }
}

/// What a press-and-drag selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// The cells between the two ends (single click).
    Cell,
    /// Whole words at both ends and everything between (double click).
    Word,
    /// Whole lines at both ends and everything between (triple click).
    Line,
}

impl Gesture {
    /// Single click selects cells, a double click words, three or more lines.
    pub const fn for_click_count(clicks: u8) -> Gesture {
        match clicks {
            0 | 1 => Gesture::Cell,
            2 => Gesture::Word,
            _ => Gesture::Line,
        }
    }
}

/// The terminal's selection. Ends are `(x, y)` in [`Space::Screen`] rows and keep the direction of the gesture:
/// `start` is after `end` when the user dragged up or left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start: (u16, u32),
    pub end: (u16, u32),
    /// A block of cells with `start` and `end` at opposite corners, instead of text flowing between them.
    pub rectangle: bool,
}

/// A viewport scroll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    /// The top of the scrollback.
    Top,
    /// The active area (follow output again).
    Bottom,
    /// By rows; up is negative. Clamped to the scrollable area.
    Delta(isize),
    /// Make this row of the scrollable area (0 = top of the scrollback) the first visible row. Clamped, so it
    /// round-trips with [`Scrollbar::offset`].
    Row(usize),
    /// By shell prompts (OSC 133), relative to the viewport top; negative is backwards. A no-op without prompt marks.
    Prompt(isize),
}

/// The viewport within the scrollable area, in rows (libghostty `GhosttyTerminalScrollbar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrollbar {
    /// Scrollback plus active rows.
    pub total: u64,
    /// The first visible row, from the top of the scrollback.
    pub offset: u64,
    /// Visible rows.
    pub len: u64,
}

impl Scrollbar {
    /// The largest `offset`: the viewport resting on the active area.
    pub const fn max_offset(&self) -> u64 {
        self.total.saturating_sub(self.len)
    }

    pub const fn at_bottom(&self) -> bool {
        self.offset >= self.max_offset()
    }
}

/// Pure decisions, kept apart from the FFI calls that use them.
mod logic {
    /// Lines in `text`: 0 when empty, otherwise one more than the newlines.
    pub fn line_count(text: &str) -> usize {
        if text.is_empty() {
            0
        } else {
            text.bytes().filter(|&b| b == b'\n').count() + 1
        }
    }

    /// The last `n` lines of `text` (all of it when shorter), without a leading or added newline.
    pub fn tail_lines(text: &str, n: usize) -> &str {
        if n == 0 {
            return "";
        }
        let mut seen = 0;
        for (i, b) in text.bytes().enumerate().rev() {
            if b == b'\n' {
                seen += 1;
                if seen == n {
                    return &text[i + 1..];
                }
            }
        }
        text
    }

    /// The first screen row the next read attempt starts at, given the previous window of `window` rows.
    pub fn first_row(total_rows: usize, window: usize) -> usize {
        total_rows.saturating_sub(window)
    }

    /// Whether the drag runs forward: `to` is not before `anchor` in `(x, y)` reading order.
    pub fn is_forward(anchor: (u16, u32), to: (u16, u32)) -> bool {
        (anchor.1, anchor.0) <= (to.1, to.0)
    }

    /// Joins the unit (word or line) at the anchor and the unit at the pointer, as `(start, end)` with the gesture's
    /// direction: `anchor_unit` and `to_unit` are each `(first cell, last cell)`.
    pub fn span<T: Copy>(forward: bool, anchor_unit: (T, T), to_unit: (T, T)) -> (T, T) {
        if forward {
            (anchor_unit.0, to_unit.1)
        } else {
            (anchor_unit.1, to_unit.0)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tail_lines_keeps_the_last_n() {
            assert_eq!(tail_lines("a\nb\nc", 2), "b\nc");
            assert_eq!(tail_lines("a\nb\nc", 3), "a\nb\nc");
            assert_eq!(tail_lines("a\nb\nc", 9), "a\nb\nc");
            assert_eq!(tail_lines("a\nb\nc", 1), "c");
            assert_eq!(tail_lines("a\nb\nc", 0), "");
            assert_eq!(tail_lines("", 3), "");
            assert_eq!(tail_lines("a\n\nc", 2), "\nc");
        }

        #[test]
        fn line_count_counts_lines() {
            assert_eq!(line_count(""), 0);
            assert_eq!(line_count("a"), 1);
            assert_eq!(line_count("a\nb"), 2);
            assert_eq!(line_count("a\n\nb"), 3);
        }

        #[test]
        fn direction_and_span() {
            assert!(is_forward((5, 2), (5, 2)));
            assert!(is_forward((5, 2), (0, 3)));
            assert!(is_forward((5, 2), (6, 2)));
            assert!(!is_forward((5, 2), (4, 2)));
            assert!(!is_forward((0, 3), (79, 2)));
            assert_eq!(span(true, (1, 3), (7, 9)), (1, 9));
            assert_eq!(span(false, (4, 6), (0, 2)), (6, 0));
        }

        #[test]
        fn first_row_saturates() {
            assert_eq!(first_row(100, 30), 70);
            assert_eq!(first_row(10, 30), 0);
            assert_eq!(first_row(10, usize::MAX), 0);
        }
    }
}

/// A libghostty formatter, freed on drop.
struct Formatter(GhosttyFormatter);

impl Formatter {
    /// A plain-text formatter over `terminal`'s active screen that joins wrapped rows and trims trailing blanks.
    fn plain(terminal: GhosttyTerminal) -> Result<Formatter, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: NULL selects the default allocator, `terminal` is live and `raw` is a valid out pointer.
        check("ghostty_formatter_terminal_new", unsafe {
            ghostty_formatter_terminal_new(ptr::null(), &mut raw, terminal)
        })?;
        let f = Formatter(raw);
        f.set(
            GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_EMIT,
            &GhosttyFormatterFormat_GHOSTTY_FORMATTER_FORMAT_PLAIN,
        )?;
        f.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_UNWRAP, &true)?;
        f.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_TRIM, &true)?;
        Ok(f)
    }

    fn set<T>(&self, option: GhosttyFormatterOption, value: &T) -> Result<(), Error> {
        // SAFETY: the formatter is live and every caller passes the value type formatter.h documents for `option`;
        // the formatter copies it.
        check("ghostty_formatter_set", unsafe {
            ghostty_formatter_set(self.0, option, (value as *const T).cast())
        })
    }

    fn format(&self) -> Result<String, Error> {
        let mut out: *mut u8 = ptr::null_mut();
        let mut len = 0usize;
        // SAFETY: the formatter is live; NULL selects the default allocator and both out pointers are valid.
        check("ghostty_formatter_format_alloc", unsafe {
            ghostty_formatter_format_alloc(self.0, ptr::null(), &mut out, &mut len)
        })?;
        if out.is_null() {
            return Ok(String::new());
        }
        // SAFETY: on success `out` holds `len` initialized bytes, until freed below.
        let text = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(out, len) }).into_owned();
        // SAFETY: `out`/`len` came from `format_alloc` with the default allocator and are freed exactly once.
        unsafe { ghostty_free(ptr::null(), out, len) };
        Ok(blanked(text))
    }
}

impl Drop for Formatter {
    fn drop(&mut self) {
        // SAFETY: the formatter is live and freed exactly once, here.
        unsafe { ghostty_formatter_free(self.0) };
    }
}

fn blank_ref() -> GhosttyGridRef {
    GhosttyGridRef {
        node: ptr::null_mut(),
        x: 0,
        y: 0,
    }
}

pub(crate) fn blank_selection() -> GhosttySelection {
    GhosttySelection {
        start: blank_ref(),
        end: blank_ref(),
        rectangle: false,
    }
}

fn space_tag(space: Space) -> GhosttyPointTag {
    match space {
        Space::Active => GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE,
        Space::Viewport => GhosttyPointTag_GHOSTTY_POINT_TAG_VIEWPORT,
        Space::Screen => GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN,
    }
}

/// The outcome of a libghostty call that may have "nothing there" as a normal answer.
pub(crate) fn optional(op: &'static str, code: GhosttyResult) -> Result<bool, Error> {
    if code == GhosttyResult_GHOSTTY_NO_VALUE {
        return Ok(false);
    }
    check(op, code).map(|()| true)
}

impl Terminal {
    /// The last `last_n` lines of scrollback plus screen as plain text, joined with `\n`, for `terminal read`.
    ///
    /// A line is what the program wrote: rows the terminal wrapped are joined, so a long line counts once and is
    /// not cut at the column width. Trailing blanks on each line and blank lines at the end are dropped. Neither the
    /// viewport position nor the terminal size is read or changed.
    pub fn read_text(&self, last_n: usize) -> Result<String, Error> {
        if last_n == 0 {
            return Ok(String::new());
        }
        let (_, rows) = self.size()?;
        let total = self.scrollback_rows()?.saturating_add(usize::from(rows));
        // Start with the last `last_n` screen rows plus the active area (which may end in blank rows) and widen
        // until more than `last_n` lines come back: the first line of a partial window may be cut mid-line, and is
        // dropped by the tail.
        let mut window = last_n.saturating_add(usize::from(rows));
        loop {
            let first = logic::first_row(total, window);
            let text = self.text_from(first)?;
            if first == 0 || logic::line_count(&text) > last_n {
                return Ok(logic::tail_lines(&text, last_n).to_owned());
            }
            window = window.saturating_mul(2);
        }
    }

    /// Plain text of the screen from row `first` (a [`Space::Screen`] row) to its end, rows joined as by
    /// [`Terminal::read_text`]; all of it for 0.
    pub fn text_from(&self, first: usize) -> Result<String, Error> {
        let (cols, rows) = self.size()?;
        let last = self
            .scrollback_rows()?
            .saturating_add(usize::from(rows))
            .saturating_sub(1);
        let grid = Rows {
            terminal: self.raw_terminal(),
            cols,
        };
        let mut text = String::new();
        // As for a paint: at a cell left empty for the next row's wide character that one would come twice.
        let end = cols.saturating_sub(1);
        for (from, to) in grid.parts_under_blanks(to_row(first), to_row(last)) {
            let f = Formatter::plain(self.raw_terminal())?;
            let sel = GhosttySelection {
                start: self.grid_ref(Pos::screen(0, from))?,
                end: self.grid_ref(Pos::screen(end - u16::from(grid.spacer(end, to)), to))?,
                rectangle: false,
            };
            f.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_SELECTION, &sel)?;
            text.push_str(&f.format()?);
            if to < to_row(last) {
                // The empty rows at its end are left out.
                let blanks = (from..=to).rev().take_while(|&y| grid.blank(y)).count();
                let line = usize::from(blanks <= (to - from) as usize);
                text.extend(std::iter::repeat_n('\n', blanks + line));
            }
        }
        Ok(text)
    }

    pub(crate) fn grid_ref(&self, pos: Pos) -> Result<GhosttyGridRef, Error> {
        let mut out = blank_ref();
        // SAFETY: the terminal is live and `out` is a valid out pointer.
        check("ghostty_terminal_grid_ref", unsafe {
            ghostty_terminal_grid_ref(self.raw_terminal(), pos.point(), &mut out)
        })?;
        Ok(out)
    }

    /// `(x, y)` of `grid` in screen rows. The ref must be current (no terminal mutation since it was made).
    pub(crate) fn screen_pos(&self, grid: &GhosttyGridRef) -> Result<(u16, u32), Error> {
        let mut out = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the terminal is live, `grid` came from it and `out` is a valid out pointer.
        check("ghostty_terminal_point_from_grid_ref", unsafe {
            ghostty_terminal_point_from_grid_ref(
                self.raw_terminal(),
                grid,
                GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN,
                &mut out,
            )
        })?;
        Ok((out.x, out.y))
    }

    /// The first word found searching from `start` toward `end` (inclusive), or `None` when there is none. With
    /// `start == end` that is the word around the cell.
    fn word_between(
        &self,
        start: GhosttyGridRef,
        end: GhosttyGridRef,
    ) -> Result<Option<(GhosttyGridRef, GhosttyGridRef)>, Error> {
        let options = GhosttyTerminalSelectWordBetweenOptions {
            size: size_of::<GhosttyTerminalSelectWordBetweenOptions>(),
            start,
            end,
            boundary_codepoints: ptr::null(),
            boundary_codepoints_len: 0,
        };
        let mut sel = blank_selection();
        // SAFETY: the terminal is live; `options` is sized and holds current refs, with NULL/0 for the default
        // boundary set; `sel` is a valid out pointer.
        let rc = unsafe { ghostty_terminal_select_word_between(self.raw_terminal(), &options, &mut sel) };
        Ok(optional("ghostty_terminal_select_word_between", rc)?.then_some((sel.start, sel.end)))
    }

    /// The line around `at`, or `None` when it has no selectable content.
    fn line_at(&self, at: GhosttyGridRef) -> Result<Option<(GhosttyGridRef, GhosttyGridRef)>, Error> {
        let options = GhosttyTerminalSelectLineOptions {
            size: size_of::<GhosttyTerminalSelectLineOptions>(),
            ref_: at,
            whitespace: ptr::null(),
            whitespace_len: 0,
            semantic_prompt_boundary: true,
        };
        let mut sel = blank_selection();
        // SAFETY: the terminal is live; `options` is sized and holds a current ref, with NULL/0 for default
        // whitespace; `sel` is a valid out pointer.
        let rc = unsafe { ghostty_terminal_select_line(self.raw_terminal(), &options, &mut sel) };
        Ok(optional("ghostty_terminal_select_line", rc)?.then_some((sel.start, sel.end)))
    }

    /// Selects between `anchor` (where the press landed) and `to` (where the pointer is now) as `gesture` says, and
    /// makes it the terminal's selection. `rectangle` makes a [`Gesture::Cell`] selection a block. Returns `false`
    /// and leaves the selection alone when there is nothing to select (a word or line gesture on blank cells).
    ///
    /// A word or line gesture covers the whole unit at each end, so `anchor == to` is a double or triple click.
    pub fn select(&mut self, gesture: Gesture, anchor: Pos, to: Pos, rectangle: bool) -> Result<bool, Error> {
        let a = self.grid_ref(anchor)?;
        let t = self.grid_ref(to)?;
        let (start, end) = match gesture {
            Gesture::Cell => (a, t),
            Gesture::Word => {
                let (wa, wt) = (self.word_between(a, t)?, self.word_between(t, a)?);
                if wa.is_none() && wt.is_none() {
                    return Ok(false);
                }
                self.join(a, t, wa, wt)?
            }
            Gesture::Line => {
                let (la, lt) = (self.line_at(a)?, self.line_at(t)?);
                if la.is_none() && lt.is_none() {
                    return Ok(false);
                }
                self.join(a, t, la, lt)?
            }
        };
        let sel = GhosttySelection {
            start,
            end,
            rectangle: rectangle && gesture == Gesture::Cell,
        };
        self.install(Some(&sel))?;
        Ok(true)
    }

    /// The ends of the span from the unit at `a` to the unit at `t`; a missing unit stands for its single cell.
    fn join(
        &self,
        a: GhosttyGridRef,
        t: GhosttyGridRef,
        unit_a: Option<(GhosttyGridRef, GhosttyGridRef)>,
        unit_t: Option<(GhosttyGridRef, GhosttyGridRef)>,
    ) -> Result<(GhosttyGridRef, GhosttyGridRef), Error> {
        let forward = logic::is_forward(self.screen_pos(&a)?, self.screen_pos(&t)?);
        Ok(logic::span(forward, unit_a.unwrap_or((a, a)), unit_t.unwrap_or((t, t))))
    }

    /// Selects everything: scrollback and screen. `false` (selection untouched) when there is no content.
    pub fn select_all(&mut self) -> Result<bool, Error> {
        let mut sel = blank_selection();
        // SAFETY: the terminal is live and `sel` is a valid out pointer.
        let rc = unsafe { ghostty_terminal_select_all(self.raw_terminal(), &mut sel) };
        if !optional("ghostty_terminal_select_all", rc)? {
            return Ok(false);
        }
        self.install(Some(&sel))?;
        Ok(true)
    }

    pub fn clear_selection(&mut self) -> Result<(), Error> {
        self.install(None)
    }

    fn install(&mut self, selection: Option<&GhosttySelection>) -> Result<(), Error> {
        if let Some(sel) = selection {
            let (start, end) = (self.screen_pos(&sel.start)?, self.screen_pos(&sel.end)?);
            let (x, y) = if logic::is_forward(start, end) { end } else { start };
            self.put(&self.selected, Pos::screen(x, y))?;
        }
        let value = selection.map_or(ptr::null(), |s| (s as *const GhosttySelection).cast());
        // SAFETY: the terminal is live; OPT_SELECTION takes a GhosttySelection pointer (copied and tracked by the
        // terminal) or NULL to clear, and the refs in `selection` are current.
        check("ghostty_terminal_set(SELECTION)", unsafe {
            ghostty_terminal_set(
                self.raw_terminal(),
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SELECTION,
                value,
            )
        })
    }

    /// The selection, while any of its text is there: libghostty leaves one that fell out of the history whole as the
    /// first cell of what is left.
    fn raw_selection(&self) -> Result<Option<GhosttySelection>, Error> {
        if self.selected.lost() {
            return Ok(None);
        }
        let mut sel = blank_selection();
        // SAFETY: the terminal is live; DATA_SELECTION writes a GhosttySelection.
        let rc = unsafe {
            ghostty_terminal_get(
                self.raw_terminal(),
                GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_SELECTION,
                (&raw mut sel).cast(),
            )
        };
        Ok(optional("ghostty_terminal_get(SELECTION)", rc)?.then_some(sel))
    }

    /// The terminal's selection, if any.
    pub fn selection(&self) -> Result<Option<Selection>, Error> {
        let Some(sel) = self.raw_selection()? else {
            return Ok(None);
        };
        Ok(Some(Selection {
            start: self.screen_pos(&sel.start)?,
            end: self.screen_pos(&sel.end)?,
            rectangle: sel.rectangle,
        }))
    }

    /// The text of the terminal's selection as a copy puts it on the clipboard (wrapped rows joined, trailing
    /// blanks trimmed), or `None` without a selection.
    pub fn selection_format_alloc(&self) -> Result<Option<String>, Error> {
        let Some(sel) = self.raw_selection()? else {
            return Ok(None);
        };
        let f = Formatter::plain(self.raw_terminal())?;
        f.set(GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_SELECTION, &sel)?;
        f.format().map(Some)
    }

    /// Scrolls the viewport. It never leaves the scrollable area, and the alternate screen has no scrollback to
    /// scroll into.
    pub fn scroll_viewport(&mut self, scroll: Scroll) -> Result<(), Error> {
        self.changed();
        self.move_viewport(scroll)
    }

    /// [`Terminal::scroll_viewport`] without word to a search, which reads what the viewport shows.
    pub(crate) fn move_viewport(&mut self, scroll: Scroll) -> Result<(), Error> {
        let zero = GhosttyTerminalScrollViewportValue { _padding: [0; 2] };
        let (tag, value) = match scroll {
            Scroll::Top => (
                GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP,
                zero,
            ),
            Scroll::Bottom => (
                GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM,
                zero,
            ),
            Scroll::Delta(delta) => (
                GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA,
                GhosttyTerminalScrollViewportValue { delta },
            ),
            Scroll::Row(row) => (
                GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
                GhosttyTerminalScrollViewportValue { row },
            ),
            Scroll::Prompt(delta_prompt) => (
                GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA_PROMPT,
                GhosttyTerminalScrollViewportValue { delta_prompt },
            ),
        };
        // SAFETY: the terminal is live; the union field set matches `tag`.
        check("ghostty_terminal_scroll_viewport", unsafe {
            ghostty_terminal_scroll_viewport(self.raw_terminal(), GhosttyTerminalScrollViewport { tag, value })
        })
    }

    /// Where the viewport sits in the scrollable area. Cheap enough to poll once per frame.
    pub fn scrollbar(&self) -> Result<Scrollbar, Error> {
        let mut bar = GhosttyTerminalScrollbar {
            total: 0,
            offset: 0,
            len: 0,
        };
        // SAFETY: the terminal is live; DATA_SCROLLBAR writes a GhosttyTerminalScrollbar.
        check("ghostty_terminal_get(SCROLLBAR)", unsafe {
            ghostty_terminal_get(
                self.raw_terminal(),
                GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                (&raw mut bar).cast(),
            )
        })?;
        Ok(Scrollbar {
            total: bar.total,
            offset: bar.offset,
            len: bar.len,
        })
    }
}

/// A screen row as the `u32` libghostty points use; rows beyond it cannot exist (scrollback is capped).
fn to_row(row: usize) -> u32 {
    u32::try_from(row).unwrap_or(u32::MAX)
}
