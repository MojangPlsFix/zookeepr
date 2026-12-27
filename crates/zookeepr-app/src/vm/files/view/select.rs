//! What is selected in the code view, and what copying it gives.

use std::ops::Range;

use super::{CodeView, Pos, Selected, Selection, Spot};
use crate::vm::files::doc::{Doc, Side};

impl CodeView {
    /// The place at byte `byte` of row `row` of block `block`, on `side` where the two stand beside each other.
    pub fn pos(&self, block: usize, row: usize, side: Side, byte: usize) -> Option<Pos> {
        let block = self.blocks.get(block)?;
        let doc = block.doc.as_ref()?;
        let line = Doc::line_of(*block.rows.get(row)?, side)?;
        let of = &doc.lines[line as usize];
        let old = of.new == 0 || (self.split && side == Side::Old);
        let text = doc.text(line);
        Some(Pos {
            spot: Spot {
                key: block.key.clone(),
                side: if old { Side::Old } else { Side::New },
                number: if old { of.old } else { of.new },
            },
            byte: text.floor_char_boundary(byte.min(text.len())),
        })
    }

    /// Begins a selection at `pos`.
    pub fn press(&mut self, pos: Pos) {
        self.selection = Some(Selection {
            from: pos.clone(),
            to: pos,
        });
    }

    /// The selection goes on to `pos`.
    pub fn extend(&mut self, pos: Pos) {
        if let Some(selection) = &mut self.selection {
            selection.to = pos;
        }
    }

    /// The word at `pos`, or its whole line.
    pub fn select(&mut self, pos: &Pos, line: bool) {
        let Some((at, row)) = self.resolve(&pos.spot) else {
            return;
        };
        let Some(text) = self.text_of(at, row, pos.spot.side).map(str::to_owned) else {
            return;
        };
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let (from, to) = if line {
            (0, text.len())
        } else {
            let same = |c: char, of: Option<char>| {
                of.is_some_and(|of| word(of) == word(c) && of.is_whitespace() == c.is_whitespace())
            };
            let of = text[pos.byte..].chars().next();
            let before = text[..pos.byte].char_indices().rev().take_while(|(_, c)| same(*c, of));
            let after = text[pos.byte..].char_indices().take_while(|(_, c)| same(*c, of));
            let from = before.last().map_or(pos.byte, |(at, _)| at);
            (
                from,
                after.last().map_or(pos.byte, |(at, c)| pos.byte + at + c.len_utf8()),
            )
        };
        let at = |byte| Pos {
            spot: pos.spot.clone(),
            byte,
        };
        self.selection = Some(Selection {
            from: at(from),
            to: at(to),
        });
    }

    /// Everything of the file in front.
    pub fn select_all(&mut self) {
        let Some(block) = self.blocks.get(self.at) else { return };
        let shows = |row: &usize| Doc::line_of(block.rows[*row], Side::New).is_some();
        let Some((first, last)) = (0..block.rows.len())
            .find(shows)
            .zip((0..block.rows.len()).rev().find(shows))
        else {
            return;
        };
        if let (Some(from), Some(to)) = (
            self.pos(self.at, first, Side::New, 0),
            self.pos(self.at, last, Side::New, usize::MAX),
        ) {
            self.selection = Some(Selection { from, to });
        }
    }

    /// Takes the selection away; false when there was none.
    pub fn deselect(&mut self) -> bool {
        self.selection
            .take()
            .is_some_and(|selection| selection.from != selection.to)
    }

    /// Where the selection is now, while both its ends are shown.
    pub fn selected(&self) -> Option<Selected> {
        let selection = self
            .selection
            .as_ref()
            .filter(|selection| selection.from != selection.to)?;
        let end = |pos: &Pos| self.resolve(&pos.spot).map(|(block, row)| (block, row, pos.byte));
        let (from, to) = (end(&selection.from)?, end(&selection.to)?);
        Some(Selected {
            first: from.min(to),
            last: from.max(to),
            side: selection.from.spot.side,
        })
    }

    pub(super) fn text_of(&self, block: usize, row: usize, side: Side) -> Option<&str> {
        let block = self.blocks.get(block)?;
        Some(block.doc.as_ref()?.text(Doc::line_of(*block.rows.get(row)?, side)?))
    }

    /// The bytes of row `row` of block `block` that `selected` covers on `side`; `None` when it does not reach it.
    pub fn covers(&self, selected: &Selected, block: usize, row: usize, side: Side) -> Option<Range<usize>> {
        let here = (block, row);
        let (first, last) = ((selected.first.0, selected.first.1), (selected.last.0, selected.last.1));
        if here < first || here > last || (self.split && side != selected.side) {
            return None;
        }
        let len = self.text_of(block, row, side)?.len();
        let from = if here == first { selected.first.2 } else { 0 };
        let to = if here == last { selected.last.2 } else { len };
        Some(from.min(len)..to.min(len))
    }

    /// The selected code as it stands in the files, without numbers and signs.
    pub fn copy(&self) -> Option<String> {
        let selected = self.selected()?;
        let side = if self.split { selected.side } else { Side::New };
        let mut lines = Vec::new();
        for at in selected.first.0..=selected.last.0 {
            let first = if at == selected.first.0 { selected.first.1 } else { 0 };
            for row in first..self.blocks[at].rows.len() {
                if (at, row) > (selected.last.0, selected.last.1) {
                    break;
                }
                if let Some(range) = self.covers(&selected, at, row, side)
                    && let Some(text) = self.text_of(at, row, side)
                {
                    lines.push(text.get(range).unwrap_or_default());
                }
            }
        }
        Some(lines.join("\n"))
    }
}
