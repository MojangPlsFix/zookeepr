//! Which rows go on with the line of the row above, for text that is written out row by row.
//!
//! The formatter of libghostty-vt 1.1.0 joins every row that the terminal marked as going on. A program may have erased or
//! overwritten a part since: then the joined text is not what stands there. Empty cells at the start of the second row are
//! passed over while the cursor still waits at the end of the first, and a second row under an empty one takes along the
//! empty cells of an earlier row. So such rows are formatted apart ([`Rows::parts`]).

// bindgen names C enum values `<Enum>_<VARIANT>`.
#![allow(non_upper_case_globals)]

use ghostty_vt_sys::*;

/// The rows of a live terminal's active screen, from the top of its scrollback.
#[derive(Clone, Copy)]
pub(crate) struct Rows {
    pub terminal: GhosttyTerminal,
    pub cols: u16,
}

impl Rows {
    fn grid(self, x: u16, y: u32) -> Option<GhosttyGridRef> {
        let point = GhosttyPoint {
            tag: GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x, y },
            },
        };
        let mut grid = GhosttyGridRef {
            node: std::ptr::null_mut(),
            x: 0,
            y: 0,
        };
        // SAFETY: the terminal is live and `grid` is a valid out pointer.
        let rc = unsafe { ghostty_terminal_grid_ref(self.terminal, point, &mut grid) };
        (rc == GhosttyResult_GHOSTTY_SUCCESS).then_some(grid)
    }

    fn flag(self, y: u32, flag: GhosttyRowData) -> bool {
        let Some(grid) = self.grid(0, y) else { return false };
        let (mut row, mut on): (GhosttyRow, bool) = (0, false);
        // SAFETY: `grid` is a valid ref until the next mutation (none here); both flags asked for write a bool.
        unsafe {
            ghostty_grid_ref_row(&grid, &mut row) == GhosttyResult_GHOSTTY_SUCCESS
                && ghostty_row_get(row, flag, (&raw mut on).cast()) == GhosttyResult_GHOSTTY_SUCCESS
                && on
        }
    }

    /// Whether a shell marked row `y` as one of its prompt (OSC 133), and as one that goes on with it.
    pub fn prompt(self, y: u32) -> Option<bool> {
        let grid = self.grid(0, y)?;
        let (mut row, mut kind): (GhosttyRow, GhosttyRowSemanticPrompt) = (0, 0);
        // SAFETY: `grid` is a valid ref until the next mutation (none here); SEMANTIC_PROMPT writes a
        // GhosttyRowSemanticPrompt.
        let read = unsafe {
            ghostty_grid_ref_row(&grid, &mut row) == GhosttyResult_GHOSTTY_SUCCESS
                && ghostty_row_get(
                    row,
                    GhosttyRowData_GHOSTTY_ROW_DATA_SEMANTIC_PROMPT,
                    (&raw mut kind).cast(),
                ) == GhosttyResult_GHOSTTY_SUCCESS
        };
        match kind {
            GhosttyRowSemanticPrompt_GHOSTTY_ROW_SEMANTIC_PROMPT if read => Some(false),
            GhosttyRowSemanticPrompt_GHOSTTY_ROW_SEMANTIC_PROMPT_CONTINUATION if read => Some(true),
            _ => None,
        }
    }

    /// Whether a cell of row `y` shows text that was typed at a prompt. A blank does not count: a shell erases what
    /// it takes out of the line by writing blanks over it.
    pub fn typed(self, y: u32) -> bool {
        (0..self.cols).any(|x| self.typed_at(x, y).is_some_and(|c| c != ' '))
    }

    /// The character that was typed at a prompt into the cell, the first of one that has several.
    pub fn typed_at(self, x: u16, y: u32) -> Option<char> {
        let grid = self.grid(x, y)?;
        let (mut cell, mut code): (GhosttyCell, u32) = (0, 0);
        let mut content = GhosttyCellSemanticContent_GHOSTTY_CELL_SEMANTIC_OUTPUT;
        // SAFETY: `grid` is a valid ref until the next mutation (none here); CODEPOINT writes a uint32_t,
        // SEMANTIC_CONTENT a GhosttyCellSemanticContent. A cell that cannot be read stays an empty one.
        unsafe {
            if ghostty_grid_ref_cell(&grid, &mut cell) == GhosttyResult_GHOSTTY_SUCCESS {
                ghostty_cell_get(
                    cell,
                    GhosttyCellData_GHOSTTY_CELL_DATA_CODEPOINT,
                    (&raw mut code).cast(),
                );
                ghostty_cell_get(
                    cell,
                    GhosttyCellData_GHOSTTY_CELL_DATA_SEMANTIC_CONTENT,
                    (&raw mut content).cast(),
                );
            }
        }
        let typed = code != 0 && content == GhosttyCellSemanticContent_GHOSTTY_CELL_SEMANTIC_INPUT;
        char::from_u32(code).filter(|_| typed)
    }

    /// Whether the cell holds text, and which part of a wide character it is.
    fn cell(self, x: u16, y: u32) -> (bool, GhosttyCellWide) {
        let (mut cell, mut text): (GhosttyCell, bool) = (0, false);
        let mut wide = GhosttyCellWide_GHOSTTY_CELL_WIDE_NARROW;
        if let Some(grid) = self.grid(x, y) {
            // SAFETY: `grid` is a valid ref until the next mutation (none here); HAS_TEXT writes a bool, WIDE a
            // GhosttyCellWide. A cell that cannot be read stays an empty one.
            unsafe {
                if ghostty_grid_ref_cell(&grid, &mut cell) == GhosttyResult_GHOSTTY_SUCCESS {
                    ghostty_cell_get(cell, GhosttyCellData_GHOSTTY_CELL_DATA_HAS_TEXT, (&raw mut text).cast());
                    ghostty_cell_get(cell, GhosttyCellData_GHOSTTY_CELL_DATA_WIDE, (&raw mut wide).cast());
                }
            }
        }
        (text, wide)
    }

    fn marked(self, y: u32) -> (bool, bool) {
        let above = y > 0 && self.flag(y - 1, GhosttyRowData_GHOSTTY_ROW_DATA_WRAP);
        (above, self.flag(y, GhosttyRowData_GHOSTTY_ROW_DATA_WRAP_CONTINUATION))
    }

    /// Whether row `y` may go on with the line above: that one was wrapped, or is full, as before the first character here.
    pub fn follows(self, y: u32) -> bool {
        self.marked(y).0 || y > 0 && self.cell(self.cols - 1, y - 1).0
    }

    /// Whether row `y` goes on with the line above without a gap.
    pub fn joins(self, y: u32) -> bool {
        if self.marked(y) != (true, true) {
            return false;
        }
        let (text, wide) = self.cell(0, y);
        let last = self.cols - 1;
        // A cell left empty for a wide character is no gap before one.
        let spacer = self.spacer(last, y - 1);
        let filled = |(text, wide)| text || wide == GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_TAIL;
        text && filled(self.cell(last - u16::from(spacer), y - 1))
            && (!spacer || wide == GhosttyCellWide_GHOSTTY_CELL_WIDE_WIDE)
    }

    /// Whether the cell was left empty at the end of a row for a wide character that did not fit.
    pub fn spacer(self, x: u16, y: u32) -> bool {
        x > 0 && self.cell(x, y).1 == GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_HEAD
    }

    /// Whether row `y` has no text.
    pub fn blank(self, y: u32) -> bool {
        !(0..self.cols).any(|x| self.cell(x, y).0)
    }

    /// `from..=to` in parts, the rows of each only joined where they [`Rows::joins`].
    pub fn parts(self, from: u32, to: u32) -> Vec<(u32, u32)> {
        self.split(from, to, |y| self.marked(y) != (false, false) && !self.joins(y))
    }

    /// `from..=to` in parts at the rows that go on with a row without text.
    pub fn parts_under_blanks(self, from: u32, to: u32) -> Vec<(u32, u32)> {
        self.split(from, to, |y| self.marked(y).1 && self.blank(y - 1))
    }

    fn split(self, mut from: u32, to: u32, apart: impl Fn(u32) -> bool) -> Vec<(u32, u32)> {
        let mut parts = Vec::new();
        for y in from + 1..=to {
            if apart(y) {
                parts.push((from, y - 1));
                from = y;
            }
        }
        parts.push((from, to));
        parts
    }
}
