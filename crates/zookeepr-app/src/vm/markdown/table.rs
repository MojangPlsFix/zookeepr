//! A table while it is read, from Markdown or from HTML.

use std::ops::Range;

use super::{Align, Column, Table};
use crate::vm::drawn::columns;

/// The longest cells of a column that are measured, and those with pictures.
const LONGEST: usize = 3;
const PICTURED: usize = 6;

#[derive(Debug, Default)]
struct Counted {
    align: Align,
    /// By the columns they take, the longest first.
    longest: Vec<(u32, (u32, u32))>,
    word: (u32, (u32, u32)),
    pictured: Vec<(u32, u32)>,
}

#[derive(Debug, Default)]
pub(super) struct Building {
    /// Its place among the tables of the page.
    pub(super) id: u32,
    /// From HTML: the end of a Markdown block inside of it is none of a cell.
    pub(super) html: bool,
    columns: Vec<Counted>,
    /// The cells of the row that is read, and where the last one began while it is open.
    pub(super) cells: Vec<Range<u32>>,
    pub(super) open: Option<u32>,
    pub(super) head: bool,
    /// The blocks of its first and its last row.
    pub(super) first: Option<usize>,
    pub(super) last: Option<usize>,
}

impl Building {
    pub(super) fn new(id: u32, html: bool, aligns: impl IntoIterator<Item = Align>) -> Building {
        let column = |align| Counted {
            align,
            ..Counted::default()
        };
        Building {
            id,
            html,
            columns: aligns.into_iter().map(column).collect(),
            ..Building::default()
        }
    }

    /// The alignment written over the cell that begins.
    pub(super) fn align(&mut self, align: Align) {
        let at = self.cells.len();
        if self.columns.len() <= at {
            self.columns.resize_with(at + 1, Counted::default);
        }
        self.columns[at].align = align;
    }

    /// Counts the row `cells` of `text`, which becomes block `block`; `pictured` says whether a cell has pictures.
    pub(super) fn count(
        &mut self,
        block: u32,
        text: &str,
        cells: &[Range<u32>],
        pictured: impl Fn(&Range<u32>) -> bool,
    ) {
        if self.columns.len() < cells.len() {
            self.columns.resize_with(cells.len(), Counted::default);
        }
        for ((at, cell), column) in (0..).zip(cells).zip(&mut self.columns) {
            let text = &text[cell.start as usize..cell.end as usize];
            let here = (block, at);
            let wide = text.lines().map(columns).max().unwrap_or(0);
            let place = column.longest.partition_point(|(other, _)| *other >= wide);
            if place < LONGEST {
                column.longest.insert(place, (wide, here));
                column.longest.truncate(LONGEST);
            }
            let word = text.split_whitespace().map(columns).max().unwrap_or(0);
            if word > column.word.0 {
                column.word = (word, here);
            }
            if column.pictured.len() < PICTURED && pictured(cell) {
                column.pictured.push(here);
            }
        }
    }

    pub(super) fn done(self) -> Table {
        let column = |counted: Counted| {
            let mut cells: Vec<(u32, u32)> = counted.longest.into_iter().map(|(_, cell)| cell).collect();
            cells.extend((counted.word.0 > 0).then_some(counted.word.1));
            cells.extend(counted.pictured);
            cells.sort_unstable();
            cells.dedup();
            Column {
                align: counted.align,
                cells,
            }
        };
        Table {
            first: self.first.unwrap_or(0) as u32,
            columns: self.columns.into_iter().map(column).collect(),
        }
    }
}

/// How wide the columns of a table are in `room`: as wide as they are by themselves (`natural`), else smaller, those most
/// that have the most to give, but none narrower than its longest word (`least`): then the table is wider than its room.
pub fn widths(natural: &[f32], least: &[f32], room: f32) -> Vec<f32> {
    let (whole, bare) = (natural.iter().sum::<f32>(), least.iter().sum::<f32>());
    if whole <= room {
        return natural.to_vec();
    }
    let part = ((room - bare) / (whole - bare)).max(0.0);
    let width = |(natural, least): (&f32, &f32)| least + (natural - least) * part;
    natural.iter().zip(least).map(width).collect()
}

#[cfg(test)]
mod tests {
    use super::widths;

    #[test]
    fn a_table_fills_its_room_before_it_goes_beyond() {
        assert_eq!(widths(&[50.0, 100.0], &[20.0, 40.0], 200.0), [50.0, 100.0]);
        assert_eq!(widths(&[50.0, 250.0], &[50.0, 50.0], 200.0), [50.0, 150.0]);
        assert_eq!(widths(&[100.0, 300.0], &[80.0, 90.0], 100.0), [80.0, 90.0]);
        assert_eq!(widths(&[100.0, 100.0], &[100.0, 100.0], 50.0), [100.0, 100.0]);
    }
}
