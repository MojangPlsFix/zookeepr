//! What a press selects beyond the cells under it: a second click a whole path or address (AC-TERM-33), a third the whole
//! output of a command (AC-TERM-34); and the copy of what was selected, at once where the user wants it (AC-TERM-32).

use gpui::{ClipboardItem, Context};
use zookeepr_vt::{
    Error,
    text::{Gesture, Pos},
};

use super::{TerminalEvent, TerminalView, report};
use crate::ui::window::AppConfig;
use crate::vm::{file_links, links};

/// The first and the last cell of a selected unit, as screen cells.
pub(super) type Unit = ((u16, u32), (u16, u32));

impl TerminalView {
    /// What the `clicks`-th press on screen cell `at` takes whole; `None`: the word or the line, as the terminal knows them.
    pub(super) fn unit_at(&self, at: (u16, u32), clicks: usize) -> Result<Option<Unit>, Error> {
        match clicks {
            0 | 1 => Ok(None),
            2 => self.path_at(at),
            _ => self.output_at(at.1),
        }
    }

    fn path_at(&self, at: (u16, u32)) -> Result<Option<Unit>, Error> {
        let Some(line) = self.term.line_around(at, links::rows(self.grid.0))? else {
            return Ok(None);
        };
        if let Some(link) = links::from_text(&line, true) {
            let ends = link.reach.first().zip(link.reach.last());
            return Ok(ends.map(|((top, from), (bottom, to))| ((from.start, *top), (to.end - 1, *bottom))));
        }
        let cells = file_links::path(&line).map(|cells| &line.cells[cells]);
        let ends = cells.and_then(|cells| cells.first().zip(cells.last()));
        Ok(ends.map(|(first, last)| ((first.x, first.y), (last.x, last.y))))
    }

    /// An agent marks its own messages like prompts: there it is the line.
    fn output_at(&self, row: u32) -> Result<Option<Unit>, Error> {
        if self.target().harness.is_some() {
            return Ok(None);
        }
        let rows = self.term.output_rows(row)?;
        Ok(rows.map(|(first, last)| ((0, first), (self.grid.0 - 1, last))))
    }

    pub(super) fn select_unit(&mut self, (first, last): Unit) -> Result<(), Error> {
        self.term
            .select(
                Gesture::Cell,
                Pos::screen(first.0, first.1),
                Pos::screen(last.0, last.1),
                false,
            )
            .map(drop)
    }

    /// `edit.copy`: the selection's text to the clipboard (and, on Linux, the primary selection).
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.term.selection_format_alloc() {
            Ok(Some(text)) if !text.is_empty() => {
                // GPUI has a primary selection on Linux only.
                #[cfg(target_os = "linux")]
                cx.write_to_primary(ClipboardItem::new_string(text.clone()));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.emit(TerminalEvent::Copied);
            }
            Ok(_) => {}
            Err(e) => report(Err(e)),
        }
    }

    /// What is selected is about to go.
    pub fn deselect(&mut self, cx: &mut Context<Self>) {
        report(self.term.clear_selection());
        cx.notify();
    }

    /// The mouse has selected something: copied at once with `[terminal] copy_on_select`.
    pub(super) fn selected(&mut self, cx: &mut Context<Self>) {
        let wanted = |config: &AppConfig| config.config().terminal.copy_on_select;
        if cx.try_global::<AppConfig>().is_some_and(wanted) {
            self.copy(cx);
        }
    }
}

/// Whether `at` is in `unit`, from left to right and from top to bottom.
pub(super) fn holds(unit: Unit, at: (u16, u32)) -> bool {
    let place = |(x, y): (u16, u32)| (y, x);
    (place(unit.0)..=place(unit.1)).contains(&place(at))
}
