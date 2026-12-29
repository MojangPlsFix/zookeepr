//! The row below the viewport, for a view that stands between two rows and shows a part of one more.

use ghostty_vt_sys::*;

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
        let read = state.last_row(term, last);
        term.move_viewport(Scroll::Delta(-1))?;
        let row = read?;
        Ok(match before {
            Some(before) if row.id == before.id && row.cells == before.cells => {
                Some(Row::new(row.id, false, before.cells.clone()))
            }
            _ => Some(row),
        })
    }

    /// The last row of what `term` shows, as `frame` is coloured.
    fn last_row(&mut self, term: &mut Terminal, frame: &Frame) -> Result<Row, Error> {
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
        let (cells, _) = self.read_cells(&frame.colors)?;
        Ok(Row::new(self.row_id(), true, cells))
    }
}
