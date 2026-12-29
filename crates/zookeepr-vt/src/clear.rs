//! Taking away the history and what stands above the prompt while the program runs on, as sequences: whoever shows this
//! terminal parses the same bytes and ends up with the same screen.

use ghostty_vt_sys::*;

use crate::terminal::{Error, Mode, Terminal};
use crate::wraps::Rows;

/// `CSI 3 J`: the history alone.
const HISTORY: &str = "\x1b[3J";

/// Where the cursor's column and row are counted from the margins (DECOM).
const ORIGIN: Mode = Mode::dec(6);

/// What stays of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// The prompt a shell marked with what is typed there, else the cursor's line, and all below.
    Prompt,
    /// The row of the cursor and nothing else, at the top: what ConPTY keeps of its own.
    CursorRow,
    /// All of it: a program draws there and counts its rows.
    Screen,
}

/// What [`Terminal::clearing`] found to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clearing {
    pub bytes: String,
    /// The rows of the screen move; else only the history goes.
    pub moves: bool,
}

impl Clearing {
    fn history() -> Clearing {
        Clearing {
            bytes: HISTORY.to_owned(),
            moves: false,
        }
    }
}

impl Terminal {
    /// Whether the last byte ended what it was part of: only then may other bytes come between.
    pub fn at_ground(&self) -> Result<bool, Error> {
        let mut ground = false;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_VT_GROUND, &mut ground)?;
        Ok(ground)
    }

    /// The bytes that delete the history and the screen but for `keep`, to be parsed at a [`Terminal::at_ground`]. `None`
    /// on the alternate screen, whose program draws all of it.
    pub fn clearing(&self, keep: Keep) -> Result<Option<Clearing>, Error> {
        if self.is_alt_screen()? {
            return Ok(None);
        }
        if keep == Keep::Screen || !self.moves_plainly()? {
            return Ok(Some(Clearing::history()));
        }
        let (x, y) = self.cursor()?;
        let top = match keep {
            Keep::Prompt => self.line_top(y)?,
            _ => y,
        };
        let mut bytes = String::from(HISTORY);
        if top > 0 {
            // Lines deleted do not go into the history, as scrolled ones would.
            bytes.push_str(&format!("\x1b[H\x1b[{top}M"));
        }
        if keep == Keep::CursorRow && self.size()?.1 > 1 {
            bytes.push_str("\x1b[2H\x1b[J");
        }
        bytes.push_str(&format!("\x1b[{};{}H", y - top + 1, x + 1));
        Ok(Some(Clearing { bytes, moves: true }))
    }

    /// The first row of the screen that belongs to where the cursor stands in row `y`.
    fn line_top(&self, y: u16) -> Result<u16, Error> {
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let prompt = self.prompt_top()?;
        let rows = Rows {
            terminal: self.raw_terminal(),
            cols: self.size()?.0,
        };
        let mut top = history.saturating_add(u32::from(y));
        while top > history && rows.joins(top) {
            top -= 1;
        }
        let top = prompt.unwrap_or(top).saturating_sub(history);
        Ok(u16::try_from(top).unwrap_or(y).min(y))
    }

    /// Whether the cursor can be moved and rows deleted without a trace: no margins, no origin, no colour that would fill
    /// the new rows, and no character that waits at the end of a full row.
    fn moves_plainly(&self) -> Result<bool, Error> {
        let (mut waits, mut pen) = (false, crate::terminal::blank_style());
        self.get(
            GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_CURSOR_PENDING_WRAP,
            &mut waits,
        )?;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_CURSOR_SGR_STYLE, &mut pen)?;
        let coloured = pen.bg_color.tag != crate::terminal::blank_style().bg_color.tag;
        Ok(!waits && !coloured && !self.mode(ORIGIN)? && !self.has_margins()?)
    }
}
