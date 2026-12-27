//! The cells a link can span: one logical line around a cell, and the address a cell carries (OSC 8).
//!
//! Which text is an address, and what a link may open, is the app's to decide; this only reads.

use crate::terminal::{CellWidth, Error, Terminal, check, graphemes, width};
use crate::text::Pos;
use ghostty_vt_sys::*;
use std::ptr;

/// A cell of a [`Line`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineCell {
    pub x: u16,
    /// Row of the screen and the scrollback together.
    pub y: u32,
    pub width: CellWidth,
    /// The grapheme cluster, whether or not it can be seen ([`crate::render::Cell`] knows); empty for a blank cell.
    pub text: String,
}

/// What the program wrote as one line, without the cells that only pad a wide character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub cells: Vec<LineCell>,
    /// The cell asked for (the wide character, for its second cell).
    pub at: usize,
}

impl Terminal {
    /// The line through screen cell `at`, its soft-wrapped rows joined, at most `rows` rows above and below; `None`
    /// outside the grid.
    pub fn line_around(&self, at: (u16, u32), rows: u32) -> Result<Option<Line>, Error> {
        let (cols, _) = self.size()?;
        if at.0 >= cols || self.cell_ref(at).is_none() {
            return Ok(None);
        }
        let mut first = at.1;
        while first > 0 && at.1 - first < rows && self.row_flag(first, WRAP_CONTINUATION)? {
            first -= 1;
        }
        let mut last = at.1;
        // Below a scroll region a line wraps on the last row itself, and no row follows.
        while last - at.1 < rows && self.row_flag(last, WRAP)? && self.cell_ref((0, last + 1)).is_some() {
            last += 1;
        }
        let mut line = Line {
            cells: Vec::new(),
            at: 0,
        };
        for y in first..=last {
            for x in 0..cols {
                let Some(grid) = self.cell_ref((x, y)) else {
                    return Ok(None);
                };
                let width = width(&grid)?;
                if matches!(width, CellWidth::Narrow | CellWidth::Wide) {
                    let text = graphemes(&grid)?.into_iter().filter_map(char::from_u32).collect();
                    line.cells.push(LineCell { x, y, width, text });
                }
                if (x, y) == at {
                    line.at = line.cells.len().saturating_sub(1);
                }
            }
        }
        Ok(Some(line))
    }

    /// The OSC 8 address of screen cell `at`, if it has one that is UTF-8 and at most `max` bytes long.
    pub fn hyperlink(&self, at: (u16, u32), max: usize) -> Result<Option<String>, Error> {
        let Some(grid) = self.cell_ref(at) else { return Ok(None) };
        let mut len = 0usize;
        // SAFETY: `grid` is a current ref; a NULL buffer of length 0 is the documented size query.
        let rc = unsafe { ghostty_grid_ref_hyperlink_uri(&grid, ptr::null_mut(), 0, &mut len) };
        if rc != GhosttyResult_GHOSTTY_OUT_OF_SPACE {
            // Success is the answer of a cell without a link.
            return check("ghostty_grid_ref_hyperlink_uri", rc).map(|()| None);
        }
        if len > max {
            return Ok(None);
        }
        let mut uri = vec![0u8; len];
        // SAFETY: `grid` is still current (`&self` excludes a change) and `uri` is writable for its length.
        check("ghostty_grid_ref_hyperlink_uri", unsafe {
            ghostty_grid_ref_hyperlink_uri(&grid, uri.as_mut_ptr(), uri.len(), &mut len)
        })?;
        uri.truncate(len);
        Ok(String::from_utf8(uri).ok())
    }

    fn cell_ref(&self, (x, y): (u16, u32)) -> Option<GhosttyGridRef> {
        self.grid_ref(Pos::screen(x, y)).ok()
    }

    fn row_flag(&self, y: u32, flag: GhosttyRowData) -> Result<bool, Error> {
        let Some(grid) = self.cell_ref((0, y)) else {
            return Ok(false);
        };
        let mut row: GhosttyRow = 0;
        // SAFETY: `grid` is a current ref and `row` a valid out pointer.
        check("ghostty_grid_ref_row", unsafe { ghostty_grid_ref_row(&grid, &mut row) })?;
        let mut on = false;
        // SAFETY: both flags this module asks for write a bool.
        check("ghostty_row_get", unsafe {
            ghostty_row_get(row, flag, (&raw mut on).cast())
        })?;
        Ok(on)
    }
}

const WRAP: GhosttyRowData = GhosttyRowData_GHOSTTY_ROW_DATA_WRAP;
const WRAP_CONTINUATION: GhosttyRowData = GhosttyRowData_GHOSTTY_ROW_DATA_WRAP_CONTINUATION;
