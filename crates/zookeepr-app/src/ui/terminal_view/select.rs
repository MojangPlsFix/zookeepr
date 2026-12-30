//! What a press selects beyond the cells under it: a second click a whole path or address (AC-TERM-33), a third the whole
//! output of a command (AC-TERM-34); and the copy of what was selected, at once where the user wants it (AC-TERM-32).

use gpui::Context;
use zookeepr_vt::{
    Error,
    text::{Gesture, Pos, Selection},
};

use super::{TerminalEvent, TerminalView, report};
use crate::ui::{clipboard, window::AppConfig};
use crate::vm::{file_links, links};

/// The first and the last cell of a selected unit, as screen cells: good until the terminal takes output, which may drop rows
/// of the history. What is kept of it is the terminal's selection.
pub(super) type Unit = ((u16, u32), (u16, u32));

/// The marks of commands (OSC 133) that came.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Marks {
    came: bool,
    /// While an agent had the terminal, which marks its own messages so: they stand there after it too.
    agents: bool,
}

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

    /// Looks for marks in output that the mirror takes.
    pub(super) fn note_marks(&mut self, output: &[u8]) {
        let agents = !self.marks.agents && self.target().harness.is_some();
        if (agents || !self.marks.came) && has_marks(output) {
            self.marks.came = true;
            self.marks.agents |= agents;
        }
    }

    /// An agent marks its own messages like prompts: there it is the line, and behind it where the shell marks nothing.
    fn output_at(&self, row: u32) -> Result<Option<Unit>, Error> {
        let target = self.target();
        if target.harness.is_some() || self.marks.agents && !target.marks {
            return Ok(None);
        }
        let rows = self.term.output_rows(row, self.marks.came)?;
        Ok(rows.map(|(first, last)| ((0, first), (self.grid.0 - 1, last))))
    }

    /// The selected output of a command goes on with it: what is copied is what stands there then.
    pub(super) fn grow_output(&mut self) -> Result<(), Error> {
        if !self.output {
            return Ok(());
        }
        let Some(selected) = self.term.selection()? else {
            self.output = false;
            return Ok(());
        };
        if let Some(unit) = self.output_at(selected.end.1)?
            && unit.0.1 <= selected.start.1
            && unit.1.1 > selected.end.1
        {
            self.select_unit(unit)?;
        }
        Ok(())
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
        report(self.grow_output());
        match self.term.selection_format_alloc() {
            Ok(Some(text)) if !text.is_empty() => {
                let (lines, bytes) = (text.lines().count(), text.len());
                // GPUI has a primary selection on Linux only.
                #[cfg(target_os = "linux")]
                cx.write_to_primary(gpui::ClipboardItem::new_string(text.clone()));
                let copied = clipboard::copy(text, cx);
                // Never the text: how much of it there was tells whether a part is missing.
                let selected = self.term.selection().ok().flatten();
                let rows = selected.map_or(0, |at| at.start.1.abs_diff(at.end.1) + 1);
                let held = self.term.scrollbar().map_or(0, |at| at.total);
                tracing::info!(rows, lines, bytes, held, copied, "copied from a terminal");
                cx.emit(TerminalEvent::Copied(copied));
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

/// Whether a shell marks its commands in `bytes` (OSC 133).
fn has_marks(bytes: &[u8]) -> bool {
    let mut rest = bytes;
    while let Some(at) = rest.iter().position(|byte| *byte == 0x1b) {
        rest = &rest[at + 1..];
        if rest.starts_with(b"]133;") {
            return true;
        }
    }
    false
}

/// Whether `at` is in `selected`, from left to right and from top to bottom.
pub(super) fn holds(selected: &Selection, at: (u16, u32)) -> bool {
    let place = |(x, y): (u16, u32)| (y, x);
    (place(selected.start)..=place(selected.end)).contains(&place(at))
}
