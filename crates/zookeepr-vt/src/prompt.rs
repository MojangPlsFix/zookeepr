//! What a shell's marks (OSC 133) say about the place of the cursor.

use crate::wraps::Rows;
use crate::{Error, Terminal};

/// The most rows of one prompt and what is typed at it that are walked.
const PROMPT_ROWS: u32 = 64;

impl Terminal {
    /// Where the cursor stands in a prompt that a shell marked, on the main screen: whether no cell of what is typed
    /// there holds text. `None` anywhere else: a command runs, a program draws, or the shell marks nothing.
    ///
    /// Only cells printed after a live `OSC 133;B` count as typed ones; a repaint keeps the marks of the rows alone.
    pub fn prompt_input_empty(&self) -> Result<Option<bool>, Error> {
        let Some(top) = self.prompt_top()? else {
            return Ok(None);
        };
        let (cols, rows) = self.size()?;
        let rows_of = Rows {
            terminal: self.raw_terminal(),
            cols,
        };
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let end = history.saturating_add(u32::from(rows));
        Ok(Some(!(top..end).any(|y| rows_of.typed(y))))
    }

    /// The first row, counted from the start of the history, of the marked prompt the cursor stands in; `None` where
    /// [`Terminal::prompt_input_empty`] is.
    pub fn prompt_top(&self) -> Result<Option<u32>, Error> {
        if self.is_alt_screen()? {
            return Ok(None);
        }
        let rows_of = Rows {
            terminal: self.raw_terminal(),
            cols: self.size()?.0,
        };
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let cursor = history.saturating_add(u32::from(self.cursor()?.1));
        let mut at = cursor;
        // Up to the row that starts the prompt: what goes on with it is marked so, or holds typed text.
        loop {
            match rows_of.prompt(at) {
                Some(false) => return Ok(Some(at)),
                Some(true) => {}
                None if rows_of.typed(at) => {}
                None => return Ok(None),
            }
            if at == 0 || cursor - at >= PROMPT_ROWS {
                return Ok(None);
            }
            at -= 1;
        }
    }

    /// Whether the cursor stands in the one line that is typed at a marked prompt, over as many rows as that takes. A shell
    /// that marks no start of a command (cmd) leaves the output below it to look typed: that is in lines of its own.
    pub fn in_typed_line(&self) -> Result<bool, Error> {
        let Some(top) = self.prompt_top()? else {
            return Ok(false);
        };
        let rows_of = Rows {
            terminal: self.raw_terminal(),
            cols: self.size()?.0,
        };
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let cursor = history.saturating_add(u32::from(self.cursor()?.1));
        let first = (top..=cursor).find(|&y| rows_of.typed(y)).unwrap_or(cursor);
        Ok((first + 1..=cursor).all(|y| rows_of.follows(y)))
    }

    /// What was typed at the last prompt above the cursor, whose command has begun, at most `max` characters: its rows in one
    /// line. `None` where a program draws, or no marked prompt with text stands near.
    pub fn typed_line(&self, max: usize) -> Result<Option<String>, Error> {
        if self.is_alt_screen()? {
            return Ok(None);
        }
        let cols = self.size()?.0;
        let rows_of = Rows {
            terminal: self.raw_terminal(),
            cols,
        };
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let cursor = history.saturating_add(u32::from(self.cursor()?.1));
        let near = cursor.saturating_sub(PROMPT_ROWS)..=cursor;
        let Some(last) = near.clone().rev().find(|&y| rows_of.typed(y)) else {
            return Ok(None);
        };
        // Up to the row its prompt starts in.
        let first = near.rev().skip_while(|&y| y > last);
        let first = first.take_while(|&y| y == last || rows_of.typed(y) && rows_of.prompt(y + 1) != Some(false));
        let first = first.min().unwrap_or(last);
        let mut line = String::new();
        for y in first..=last {
            if y > first && !rows_of.joins(y) {
                line.push(' ');
            }
            line.extend((0..cols).filter_map(|x| rows_of.typed_at(x, y)));
        }
        let line = line.trim();
        Ok(Some(line.chars().take(max).collect()))
    }

    /// The first and the last row, counted from the start of the history, of the command output around row `at`: what
    /// stands between two prompts a shell marked, less the empty rows at its end. `None` in a prompt or what was typed
    /// there, below the output, on the alternate screen, and without marks, unless the shell is `known` to set them: then
    /// they fell out of the history, and all of it is the output of the command that runs.
    pub fn output_rows(&self, at: u32, known: bool) -> Result<Option<(u32, u32)>, Error> {
        let (cols, rows) = self.size()?;
        let rows_of = Rows {
            terminal: self.raw_terminal(),
            cols,
        };
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let end = history.saturating_add(u32::from(rows));
        let prompt = |y: &u32| rows_of.prompt(*y).is_some();
        if self.is_alt_screen()? || at >= end || prompt(&at) {
            return Ok(None);
        }
        let above = (0..at).rev().find(prompt);
        let below = (at..end).find(prompt);
        if above.is_none() && below.is_none() && !known {
            return Ok(None);
        }
        let mut first = above.map_or(0, |prompt| prompt + 1);
        // A long command goes on below its prompt's row, marked or, after a repaint, only as the same line.
        while above.is_some() && first <= at && (rows_of.joins(first) || rows_of.typed(first)) {
            first += 1;
        }
        let last = (first..below.unwrap_or(end)).rev().find(|y| !rows_of.blank(*y));
        Ok(last
            .filter(|last| (first..=*last).contains(&at))
            .map(|last| (first, last)))
    }

    /// Whether a shell marked a prompt on the screen shown or in its scrollback.
    pub fn has_prompts(&self) -> Result<bool, Error> {
        let (cols, rows) = self.size()?;
        let rows_of = Rows {
            terminal: self.raw_terminal(),
            cols,
        };
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        let end = history.saturating_add(u32::from(rows));
        // The latest prompt is near the end.
        Ok((0..end).rev().any(|y| rows_of.prompt(y).is_some()))
    }
}
