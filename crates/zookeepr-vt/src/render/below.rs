//! The row below the viewport, for a view that stands between two rows and shows a part of one more.

use ghostty_vt_sys::*;

use super::pictures::Stamps;
use super::{Frame, RenderState, Row};
use crate::terminal::{Error, Terminal, check};
use crate::text::Scroll;

impl RenderState {
    /// The first row under the last frame, in its colours; `None` before a frame and where nothing is below. It keeps the
    /// cells of `before`, the one read last, while they are the same. Read right after that frame: the terminal is moved down
    /// a row and back, and a state of its own captures it, so the next frame is told of every change as before.
    pub fn row_below(&self, term: &mut Terminal, before: Option<&Row>) -> Result<Option<Row>, Error> {
        let Some(last) = &self.last else { return Ok(None) };
        if term.scrollbar()?.at_bottom() {
            return Ok(None);
        }
        let mut state = RenderState::new()?;
        term.move_viewport(Scroll::Delta(1))?;
        let read = state.last_row(term, last, &self.stamps);
        term.move_viewport(Scroll::Delta(-1))?;
        let row = read?;
        Ok(match before {
            Some(before) if row.id == before.id && row.cells == before.cells => Some(Row {
                dirty: false,
                cells: before.cells.clone(),
                ..row
            }),
            _ => Some(row),
        })
    }

    /// The last row of what `term` shows, as `frame` is coloured, with the pictures of `stamps` that begin there, as a view a
    /// row further up places them.
    fn last_row(&mut self, term: &mut Terminal, frame: &Frame, stamps: &Stamps) -> Result<Row, Error> {
        // SAFETY: both handles are live and `term` is exclusively borrowed.
        check("ghostty_render_state_update", unsafe {
            ghostty_render_state_update(self.state, term.raw_terminal())
        })?;
        let mut rows_it = self.rows_it;
        self.state_get(
            GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
            &mut rows_it,
        )?;
        for _ in &frame.rows {
            // SAFETY: `rows_it` was populated by the render state above, which is not updated while it is read.
            unsafe { ghostty_render_state_row_iterator_next(self.rows_it) };
        }
        let (cells, placeholders) = self.read_cells(&frame.colors)?;
        let mut begins = Vec::new();
        if !stamps.is_empty() {
            self.at_cells(Some(stamps), &mut begins)?;
            begins.retain_mut(|picture| {
                picture.cells[1] += 1;
                picture.area[1] += 1.0;
                usize::try_from(picture.cells[1]) == Ok(frame.rows.len())
            });
        }
        Ok(Row {
            id: self.row_id(),
            dirty: true,
            cells,
            placeholders,
            begins,
        })
    }

    /// Puts `row`, the one below the viewport, under the last row of `frame`, with its part of the pictures the text places
    /// and those that begin there.
    pub fn add_below(&self, frame: &mut Frame, row: Row) {
        if row.placeholders.is_some() || !row.begins.is_empty() {
            let mut pictures = frame.pictures.to_vec();
            self.in_text(frame.rows.len(), &row, &mut pictures);
            pictures.extend_from_slice(&row.begins);
            pictures.sort_by_key(|picture| picture.z);
            frame.pictures = pictures.into();
        }
        frame.rows.push(row);
    }
}
