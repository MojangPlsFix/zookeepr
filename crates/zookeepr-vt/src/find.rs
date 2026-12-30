//! Finding text in the screen and the scrollback, over libghostty's search.
//!
//! The [`Terminal`] owns its search, so no search can outlive its terminal, be used beside another call on it or move
//! to another thread without it. The search refers to cells by page addresses that any write may free: every reference
//! is turned into plain coordinates inside the `&mut self` call that fed the search, and none leaves this module.
//!
//! Work comes in bounded turns. [`Terminal::find`] only sets the text; each [`Terminal::find_step`] reads at most one
//! more page of the scrollback; [`Terminal::found`] reads the screen's pages again, and only after a change
//! (a write, a resize, a scroll). libghostty matches bytes, ASCII letters in either case, across wrapped rows.
//!
//! The alternate screen is all in the viewport, so its matches are the viewport's and the steps among them are ours:
//! libghostty would read the hidden main screen's scrollback with it, and misses a match that ends in the first cell.

use crate::terminal::{Error, Terminal, check};
use crate::text::{Pos, Scroll, optional};
use ghostty_vt_sys::*;
use std::ptr;

/// The most matches a search collects before it leaves the older scrollback unread. Every refresh looks at every match
/// found, so this bounds what a letter that is everywhere costs a frame; a full scrollback has 10,000 lines. Output that
/// brings as many again starts the search over ([`Finder::overflows`]).
pub const FIND_MAX: usize = 50_000;

/// A match in cells of the viewport, `(column, row)` to `(column, row)`, both included, cut to what the viewport shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: (u16, u16),
    pub end: (u16, u16),
}

/// What a search has found so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Matches in the screen and the scrollback read so far.
    pub total: usize,
    /// The match stepped to, counted from the newest (0).
    pub selected: Option<usize>,
    /// Whether the scrollback was read to its top.
    pub complete: bool,
    /// The matches in the viewport, from its top, and in the row below it where that was asked for.
    pub matches: Vec<Match>,
    /// The match stepped to, when the viewport shows it.
    pub current: Option<Match>,
}

impl Found {
    /// Whether [`Terminal::find_step`] has more to do.
    pub fn reading(&self) -> bool {
        !self.complete && self.total < FIND_MAX
    }
}

/// Which way [`Terminal::find_select`] steps; both wrap around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    Older,
    Newer,
}

/// The search of one terminal.
pub(crate) struct Finder {
    raw: GhosttySearch,
    /// The terminal changed since the search was last fed.
    pub(crate) stale: bool,
    /// The matches were read with the row below the viewport.
    below: bool,
    /// Selections read from the search, kept for their allocation. Their references are dead between calls.
    buffer: Vec<GhosttySelection>,
    found: Found,
    needle: String,
    /// The matches found when the scrollback was last read as far as it is.
    settled: usize,
    /// The match stepped to on the alternate screen.
    on_alternate: Option<Match>,
}

impl Finder {
    fn new(terminal: GhosttyTerminal) -> Result<Finder, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: NULL selects the default allocator, `raw` is a valid out pointer and the terminal is live; the caller
        // holds it mutably.
        check("ghostty_search_new", unsafe {
            ghostty_search_new(ptr::null(), &mut raw, terminal)
        })?;
        let finder = Finder {
            raw,
            stale: true,
            below: false,
            buffer: Vec::new(),
            found: Found::default(),
            needle: String::new(),
            settled: 0,
            on_alternate: None,
        };
        let scroll: GhosttySearchScroll = GhosttySearchScroll_GHOSTTY_SEARCH_SCROLL_NONE;
        // SAFETY: the search is live; SELECT_SCROLL takes a GhosttySearchScroll pointer and copies it.
        check("ghostty_search_set(SELECT_SCROLL)", unsafe {
            ghostty_search_set(
                raw,
                GhosttySearchOption_GHOSTTY_SEARCH_OPT_SELECT_SCROLL,
                (&raw const scroll).cast(),
            )
        })?;
        Ok(finder)
    }

    /// Searches for `needle` from the start; the same one again keeps what was found.
    fn set_needle(&mut self, needle: &str) -> Result<(), Error> {
        self.send_needle(needle)?;
        if self.needle != needle {
            needle.clone_into(&mut self.needle);
            self.settled = 0;
            self.on_alternate = None;
        }
        Ok(())
    }

    /// Drops what was found and searches again.
    fn restart(&mut self) -> Result<(), Error> {
        self.send_needle("")?;
        self.settled = 0;
        let needle = std::mem::take(&mut self.needle);
        self.send_needle(&needle)?;
        self.needle = needle;
        Ok(())
    }

    /// Whether output brought more matches than a search may keep: it reads the scrollback up to [`FIND_MAX`], and what
    /// scrolls into it after that adds as many at most.
    fn overflows(&self) -> bool {
        self.found.total > self.settled.max(FIND_MAX) + FIND_MAX
    }

    fn send_needle(&mut self, needle: &str) -> Result<(), Error> {
        let needle = GhosttyString {
            ptr: needle.as_ptr(),
            len: needle.len(),
        };
        // SAFETY: the search and its terminal are live and held mutably by the caller; NEEDLE takes a GhosttyString
        // pointer and copies the bytes.
        check("ghostty_search_set(NEEDLE)", unsafe {
            ghostty_search_set(
                self.raw,
                GhosttySearchOption_GHOSTTY_SEARCH_OPT_NEEDLE,
                (&raw const needle).cast(),
            )
        })?;
        self.stale = true;
        Ok(())
    }

    fn feed(&mut self) -> Result<(), Error> {
        // SAFETY: the search and its terminal are live and held mutably by the caller.
        check("ghostty_search_feed", unsafe { ghostty_search_feed(self.raw) })
    }

    fn get<T>(&self, data: GhosttySearchData, out: &mut T) -> Result<bool, Error> {
        // SAFETY: the search is live; every caller passes the output type search.h documents for `data`.
        optional("ghostty_search_get", unsafe {
            ghostty_search_get(self.raw, data, (out as *mut T).cast())
        })
    }

    fn status(&self) -> Result<GhosttySearchStatus, Error> {
        let mut status = GhosttySearchStatus_GHOSTTY_SEARCH_STATUS_COMPLETE;
        self.get(GhosttySearchData_GHOSTTY_SEARCH_DATA_STATUS, &mut status)?;
        Ok(status)
    }

    fn complete(&self) -> Result<bool, Error> {
        Ok(self.status()? == GhosttySearchStatus_GHOSTTY_SEARCH_STATUS_COMPLETE)
    }

    /// Searches what the last feed copied (one page of each screen at most).
    fn tick(&mut self) -> Result<(), Error> {
        while self.status()? == GhosttySearchStatus_GHOSTTY_SEARCH_STATUS_RUNNING {
            // SAFETY: the search and its terminal are live and held mutably by the caller; a NULL status is allowed.
            check("ghostty_search_tick", unsafe {
                ghostty_search_tick(self.raw, ptr::null_mut())
            })?;
        }
        Ok(())
    }

    /// Reads the counts, which cost nothing to read.
    fn read_counts(&mut self) -> Result<(), Error> {
        let (mut total, mut selected) = (0usize, 0usize);
        self.get(GhosttySearchData_GHOSTTY_SEARCH_DATA_TOTAL_MATCHES, &mut total)?;
        let any = self.get(GhosttySearchData_GHOSTTY_SEARCH_DATA_SELECTED_INDEX, &mut selected)?;
        self.found.total = total;
        self.found.selected = any.then_some(selected);
        self.found.complete = self.complete()?;
        Ok(())
    }

    /// The matches on the viewport's pages into `buffer`. Only right after a feed, before the terminal changes.
    fn read_viewport(&mut self) -> Result<(), Error> {
        loop {
            let mut out = GhosttySelectionBuffer {
                ptr: self.buffer.as_mut_ptr(),
                cap: self.buffer.capacity(),
                len: 0,
            };
            // SAFETY: the search is live; VIEWPORT_MATCHES writes at most `cap` selections to `ptr`, which the vector
            // owns, and says in `len` how many it wrote or needs.
            let rc = unsafe {
                ghostty_search_get(
                    self.raw,
                    GhosttySearchData_GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES,
                    (&raw mut out).cast(),
                )
            };
            if rc == GhosttyResult_GHOSTTY_OUT_OF_SPACE {
                self.buffer.clear();
                self.buffer.reserve(out.len);
                continue;
            }
            check("ghostty_search_get(VIEWPORT_MATCHES)", rc)?;
            // SAFETY: on success the first `len` (at most `cap`) selections are initialized.
            unsafe { self.buffer.set_len(out.len) };
            return Ok(());
        }
    }

    fn selected(&self) -> Result<Option<GhosttySelection>, Error> {
        let mut sel = crate::text::blank_selection();
        let any = self.get(GhosttySearchData_GHOSTTY_SEARCH_DATA_SELECTED_MATCH, &mut sel)?;
        Ok(any.then_some(sel))
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        // SAFETY: the search is live and freed exactly once, here. Its terminal is either held mutably (the search
        // is replaced or stopped) or already freed, which detached the search (search.h).
        unsafe { ghostty_search_free(self.raw) };
    }
}

impl Terminal {
    /// Looks for `text` from now on, in place of the text before; the empty text ends the search and frees it. Reads
    /// nothing yet: [`Terminal::find_step`] and [`Terminal::found`] do.
    pub fn find(&mut self, text: &str) -> Result<(), Error> {
        if text.is_empty() {
            self.finder = None;
            return Ok(());
        }
        let raw = self.raw_terminal();
        let finder = match &mut self.finder {
            Some(finder) => finder,
            none => none.insert(Finder::new(raw)?),
        };
        finder.set_needle(text)
    }

    /// One turn of the search: at most one more page of the scrollback. True while there is more to read ([`FIND_MAX`]).
    pub fn find_step(&mut self) -> Result<bool, Error> {
        if self.shows_alternate()? {
            return Ok(false);
        }
        let Some(finder) = &mut self.finder else {
            return Ok(false);
        };
        finder.feed()?;
        finder.tick()?;
        finder.read_counts()?;
        let reading = finder.found.reading();
        if !reading {
            finder.settled = finder.found.total;
        }
        Ok(reading)
    }

    /// What was found, with the matches in the viewport as it is now; `None` without a search.
    pub fn found(&mut self) -> Result<Option<&Found>, Error> {
        self.found_in_view(false)
    }

    /// [`Terminal::found`] for a view that shows a part of the row `below` the viewport too.
    pub fn found_in_view(&mut self, below: bool) -> Result<Option<&Found>, Error> {
        let (_, rows) = self.size()?;
        let Some(mut finder) = self.finder.take() else {
            return Ok(None);
        };
        finder.stale |= finder.below != below;
        finder.below = below;
        let read = self.refresh(&mut finder, rows);
        let finder = self.finder.insert(finder);
        read.map(|()| Some(&finder.found))
    }

    fn refresh(&mut self, finder: &mut Finder, rows: u16) -> Result<(), Error> {
        let alternate = self.shows_alternate()?;
        let below = finder.below && !self.scrollbar()?.at_bottom();
        let rows = rows.saturating_add(u16::from(below));
        if finder.stale {
            finder.feed()?;
            if !alternate {
                finder.read_counts()?;
                if finder.overflows() {
                    finder.restart()?;
                    finder.feed()?;
                }
            }
            finder.read_viewport()?;
            let shown = |sel: &GhosttySelection| self.in_viewport(sel, rows);
            finder.found.matches.clear();
            finder.found.matches.extend(finder.buffer.iter().filter_map(shown));
            finder.found.current = finder.selected()?.as_ref().and_then(shown);
            if below && self.page(rows - 2)? != self.page(rows - 1)? {
                // The search reads the pages of the viewport alone: what begins in the row below is on the next one.
                self.move_viewport(Scroll::Delta(1))?;
                let read = finder.feed().and_then(|()| finder.read_viewport());
                self.move_viewport(Scroll::Delta(-1))?;
                read?;
                let begins = |sel: &GhosttySelection| self.in_viewport(sel, rows).filter(|m| m.start.1 == rows - 1);
                let there = finder.found.matches.iter().any(|m| m.start.1 == rows - 1);
                if !there {
                    finder.found.matches.extend(finder.buffer.iter().filter_map(begins));
                }
            }
            finder.stale = false;
        }
        if !alternate {
            finder.on_alternate = None;
            return finder.read_counts();
        }
        let matches = &finder.found.matches;
        let selected = finder.on_alternate.and_then(|at| logic::keep(matches, at));
        finder.on_alternate = selected.map(|i| matches[matches.len() - 1 - i]);
        finder.found.total = matches.len();
        finder.found.selected = selected;
        finder.found.current = finder.on_alternate;
        finder.found.complete = true;
        Ok(())
    }

    /// The page that row `y` from the viewport's top is on, to be compared before the terminal changes.
    fn page(&self, y: u16) -> Result<usize, Error> {
        let top = self.scrollbar()?.offset;
        let row = u32::try_from(top.saturating_add(u64::from(y))).unwrap_or(u32::MAX);
        Ok(self.grid_ref(Pos::screen(0, row))?.node as usize)
    }

    /// Whether a full-screen program has the screen.
    fn shows_alternate(&self) -> Result<bool, Error> {
        let mut screen: GhosttyTerminalScreen = GhosttyTerminalScreen_GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        self.get(GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, &mut screen)?;
        Ok(screen == GhosttyTerminalScreen_GHOSTTY_TERMINAL_SCREEN_ALTERNATE)
    }

    fn select_on_alternate(&mut self, toward: Toward) -> Result<Option<(u32, u32)>, Error> {
        let Some(found) = self.found()? else { return Ok(None) };
        let next = logic::step(found.total, found.selected, toward).map(|i| found.matches[found.total - 1 - i]);
        if let Some(finder) = &mut self.finder {
            finder.on_alternate = next;
        }
        Ok(next.map(|m| (u32::from(m.start.1), u32::from(m.end.1))))
    }

    /// Steps to the next match and says where it starts and ends (rows of the screen and scrollback together); `None`
    /// without a match. The viewport stays where it is.
    pub fn find_select(&mut self, toward: Toward) -> Result<Option<(u32, u32)>, Error> {
        if self.shows_alternate()? {
            return self.select_on_alternate(toward);
        }
        let Some(finder) = &mut self.finder else {
            return Ok(None);
        };
        // SAFETY: the search and its terminal are live, held by `&mut self`.
        let rc = unsafe {
            match toward {
                Toward::Older => ghostty_search_select_next(finder.raw),
                Toward::Newer => ghostty_search_select_prev(finder.raw),
            }
        };
        finder.stale = true;
        if !optional("ghostty_search_select", rc)? {
            return Ok(None);
        }
        let Some(sel) = finder.selected()? else { return Ok(None) };
        Ok(Some((self.screen_pos(&sel.start)?.1, self.screen_pos(&sel.end)?.1)))
    }

    /// The part of `sel` a viewport of `rows` rows shows. The search may return matches outside it, on the same pages.
    fn in_viewport(&self, sel: &GhosttySelection, rows: u16) -> Option<Match> {
        let end = self.viewport_pos(&sel.end)?;
        let start = self.viewport_pos(&sel.start).unwrap_or((0, 0));
        logic::cut(start, end, rows)
    }

    /// `(x, y)` of `grid` from the viewport's top, also below its last row; `None` above it.
    fn viewport_pos(&self, grid: &GhosttyGridRef) -> Option<(u16, u32)> {
        let mut out = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the terminal is live, `grid` came from its search in this call and `out` is a valid out pointer. The
        // conversion only compares the reference with the pages of the terminal.
        let rc = unsafe {
            ghostty_terminal_point_from_grid_ref(
                self.raw_terminal(),
                grid,
                GhosttyPointTag_GHOSTTY_POINT_TAG_VIEWPORT,
                &mut out,
            )
        };
        (rc == GhosttyResult_GHOSTTY_SUCCESS).then_some((out.x, out.y))
    }
}

/// Pure decisions, kept apart from the FFI calls that use them.
mod logic {
    use super::{Match, Toward};

    /// The match after `selected` of `total`, both counted from the newest; around the ends.
    pub fn step(total: usize, selected: Option<usize>, toward: Toward) -> Option<usize> {
        let last = total.checked_sub(1)?;
        Some(match (toward, selected) {
            (Toward::Older, Some(i)) if i < last => i + 1,
            (Toward::Older, _) => 0,
            (Toward::Newer, Some(i)) if i > 0 => i - 1,
            (Toward::Newer, _) => last,
        })
    }

    /// Where the match `at` is among `matches` (from the top), counted from the newest; the newest when it is gone.
    pub fn keep(matches: &[Match], at: Match) -> Option<usize> {
        let place = matches.iter().rev().position(|m| *m == at);
        place.or((!matches.is_empty()).then_some(0))
    }

    /// The part of `start..=end` in the first `rows` rows; a cut end reaches the end of the last row.
    pub fn cut(start: (u16, u32), end: (u16, u32), rows: u16) -> Option<Match> {
        let last = rows.checked_sub(1)?;
        let first = u16::try_from(start.1).ok().filter(|y| *y <= last)?;
        let end = match u16::try_from(end.1) {
            Ok(y) if y <= last => (end.0, y),
            _ => (u16::MAX, last),
        };
        Some(Match {
            start: (start.0, first),
            end,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_match_is_cut_to_the_viewport() {
            let m = |start, end| Some(Match { start, end });
            assert_eq!(cut((3, 0), (5, 0), 4), m((3, 0), (5, 0)));
            assert_eq!(cut((3, 3), (5, 3), 4), m((3, 3), (5, 3)));
            assert_eq!(cut((3, 3), (5, 4), 4), m((3, 3), (u16::MAX, 3)));
            assert_eq!(cut((3, 4), (5, 4), 4), None);
            assert_eq!(cut((3, 70_000), (5, 70_000), 4), None);
            assert_eq!(cut((0, 0), (0, 0), 0), None);
        }

        #[test]
        fn steps_go_around_both_ends() {
            use Toward::{Newer, Older};
            for (total, selected, toward, want) in [
                (0, None, Older, None),
                (3, None, Older, Some(0)),
                (3, None, Newer, Some(2)),
                (3, Some(0), Older, Some(1)),
                (3, Some(2), Older, Some(0)),
                (3, Some(1), Newer, Some(0)),
                (3, Some(0), Newer, Some(2)),
            ] {
                assert_eq!(step(total, selected, toward), want, "{total} {selected:?} {toward:?}");
            }
        }
    }
}
