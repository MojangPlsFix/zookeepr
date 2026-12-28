//! One place on the main screen that the terminal remembers: it stays with its row while output scrolls that away and
//! while a resize wraps the rows anew.

use std::cell::Cell;
use std::ptr;

use ghostty_vt_sys::*;

use crate::terminal::{Error, Terminal, check};
use crate::text::{Pos, optional};

/// The handle libghostty tracks the place with; null until one was set. It may outlive its terminal.
#[derive(Debug)]
pub(crate) struct Anchor(Cell<GhosttyTrackedGridRef>);

impl Default for Anchor {
    fn default() -> Anchor {
        Anchor(Cell::new(ptr::null_mut()))
    }
}

impl Drop for Anchor {
    fn drop(&mut self) {
        // SAFETY: the handle is null (allowed) or live, and freed exactly once, here.
        unsafe { ghostty_tracked_grid_ref_free(self.0.get()) };
    }
}

impl Terminal {
    /// Remembers where what is typed now goes, in place of the place remembered before: the first row of the marked prompt
    /// the cursor stands in, else the cursor's row. `false` on the alternate screen, which has no history.
    pub fn anchor_input(&self) -> Result<bool, Error> {
        if self.is_alt_screen()? {
            return Ok(false);
        }
        let row = match self.prompt_top()? {
            Some(row) => row,
            None => self.cursor_row()?,
        };
        self.set_anchor(Pos::screen(0, row))?;
        Ok(true)
    }

    /// Lets the place follow `bytes`, which were just parsed: a program that cleared the screen writes from its top on,
    /// and one may have gone back above the place.
    pub fn follow_anchor(&self, bytes: &[u8]) -> Result<(), Error> {
        if self.is_alt_screen()? {
            return Ok(());
        }
        if clears(bytes) {
            return self.set_anchor(Pos::active(0, 0));
        }
        if self
            .anchor()?
            .is_some_and(|row| self.cursor_row().is_ok_and(|cursor| cursor < row))
        {
            self.anchor_input()?;
        }
        Ok(())
    }

    /// The remembered place's row, counted from the start of the main screen's history. `None`: none was remembered, or
    /// the history no longer reaches back to it.
    pub fn anchor(&self) -> Result<Option<u32>, Error> {
        let handle = self.anchor.0.get();
        if handle.is_null() {
            return Ok(None);
        }
        let mut at = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the handle is live and `at` a valid out pointer.
        let known = optional("ghostty_tracked_grid_ref_point", unsafe {
            ghostty_tracked_grid_ref_point(handle, GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN, &mut at)
        })?;
        Ok(known.then_some(at.y))
    }

    fn cursor_row(&self) -> Result<u32, Error> {
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        Ok(history.saturating_add(u32::from(self.cursor()?.1)))
    }

    fn set_anchor(&self, at: Pos) -> Result<(), Error> {
        let handle = self.anchor.0.get();
        if handle.is_null() {
            let mut new = ptr::null_mut();
            // SAFETY: the terminal is live and `new` a valid out pointer; `Anchor` frees the handle.
            check("ghostty_terminal_grid_ref_track", unsafe {
                ghostty_terminal_grid_ref_track(self.raw_terminal(), at.point(), &mut new)
            })?;
            self.anchor.0.set(new);
            return Ok(());
        }
        // SAFETY: both are live, and the handle was made by this terminal.
        check("ghostty_tracked_grid_ref_set", unsafe {
            ghostty_tracked_grid_ref_set(handle, self.raw_terminal(), at.point())
        })
    }
}

/// Whether `bytes` clear the screen, as `clear` and a shell's Ctrl+L do.
fn clears(bytes: &[u8]) -> bool {
    const CLEARS: [&[u8]; 5] = [b"[2J", b"[3J", b"c", b"[H\x1b[J", b"[1;1H\x1b[J"];
    let mut rest = bytes;
    while let Some(at) = rest.iter().position(|&byte| byte == 0x1b) {
        rest = &rest[at + 1..];
        if CLEARS.iter().any(|clear| rest.starts_with(clear)) {
            return true;
        }
    }
    false
}
