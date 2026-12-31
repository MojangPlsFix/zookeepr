//! Places that stay with their row while output scrolls that away, while the history drops its oldest rows and while a resize
//! wraps them anew ([`Place`]); and the one on the main screen that the terminal remembers for what is typed there.

use std::cell::Cell;
use std::ptr;

use ghostty_vt_sys::*;

use crate::terminal::{Error, Terminal, check};
use crate::text::{Pos, optional};

/// A cell that stays with its text: a row's number changes whenever the history drops its oldest rows. It may outlive its
/// terminal, and is nowhere then.
#[derive(Debug)]
pub struct Place {
    /// The handle libghostty tracks the place with; null until one was set.
    handle: Cell<GhosttyTrackedGridRef>,
    /// It is on the alternate screen.
    alternate: Cell<bool>,
}

impl Default for Place {
    fn default() -> Place {
        Place {
            handle: Cell::new(ptr::null_mut()),
            alternate: Cell::new(false),
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        // SAFETY: the handle is null (allowed) or live, and freed exactly once, here.
        unsafe { ghostty_tracked_grid_ref_free(self.handle.get()) };
    }
}

impl Place {
    /// Whether one was set and what stood there is gone: the history dropped it, or it was erased with it.
    pub(crate) fn lost(&self) -> bool {
        let handle = self.handle.get();
        // SAFETY: the handle is live.
        !handle.is_null() && !unsafe { ghostty_tracked_grid_ref_has_value(handle) }
    }

    /// The cell as [`Pos::screen`] of its own screen counts it.
    fn at(&self) -> Result<Option<(u16, u32)>, Error> {
        let handle = self.handle.get();
        if handle.is_null() {
            return Ok(None);
        }
        let mut at = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the handle is live and `at` a valid out pointer.
        let known = optional("ghostty_tracked_grid_ref_point", unsafe {
            ghostty_tracked_grid_ref_point(handle, GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN, &mut at)
        })?;
        Ok(known.then_some((at.x, at.y)))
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
        self.put(&self.anchor, Pos::screen(0, row))?;
        Ok(true)
    }

    /// Lets the place follow `bytes`, which were just parsed: a program that cleared the screen writes from its top on,
    /// and one may have gone back above the place.
    pub fn follow_anchor(&self, bytes: &[u8]) -> Result<(), Error> {
        if self.is_alt_screen()? {
            return Ok(());
        }
        if clears(bytes) {
            return self.put(&self.anchor, Pos::active(0, 0));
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
        Ok(self.anchor.at()?.map(|(_, row)| row))
    }

    fn cursor_row(&self) -> Result<u32, Error> {
        let history = u32::try_from(self.scrollback_rows()?).unwrap_or(u32::MAX);
        Ok(history.saturating_add(u32::from(self.cursor()?.1)))
    }

    /// The cell `at`, to be found again with [`Terminal::whereabouts`].
    pub fn track(&self, at: Pos) -> Result<Place, Error> {
        let place = Place::default();
        self.put(&place, at)?;
        Ok(place)
    }

    /// Where `place` of this terminal is now, as [`Pos::screen`] counts it. `None`: what stood there is gone, or the other
    /// screen shows.
    pub fn whereabouts(&self, place: &Place) -> Result<Option<(u16, u32)>, Error> {
        if self.is_alt_screen()? != place.alternate.get() {
            return Ok(None);
        }
        place.at()
    }

    /// Moves `place` to `at`.
    pub(crate) fn put(&self, place: &Place, at: Pos) -> Result<(), Error> {
        let handle = place.handle.get();
        if handle.is_null() {
            let mut new = ptr::null_mut();
            // SAFETY: the terminal is live and `new` a valid out pointer; `Place` frees the handle.
            check("ghostty_terminal_grid_ref_track", unsafe {
                ghostty_terminal_grid_ref_track(self.raw_terminal(), at.point(), &mut new)
            })?;
            place.handle.set(new);
        } else {
            // SAFETY: both are live, and the handle was made by this terminal, whose own places alone are moved.
            check("ghostty_tracked_grid_ref_set", unsafe {
                ghostty_tracked_grid_ref_set(handle, self.raw_terminal(), at.point())
            })?;
        }
        place.alternate.set(self.is_alt_screen()?);
        Ok(())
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
