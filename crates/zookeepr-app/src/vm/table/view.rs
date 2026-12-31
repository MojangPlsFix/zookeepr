//! What of a table is in sight and selected: the head stays at the top while the rows below it scroll, and a selection
//! is a rectangle of cells, as in a spreadsheet.

use std::ops::Range;
use std::sync::Arc;

use super::Table;
use crate::vm::needle::{Hits, Needle};

/// A cell by its row, 0 the head, and its column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
}

/// The lengths a table is drawn in, in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lengths {
    pub row: f32,
    /// A character, and the room on each side of a cell's text.
    pub advance: f32,
    pub pad: f32,
    /// Beside the table.
    pub margin: f32,
}

#[derive(Clone, Debug)]
pub struct TableView {
    table: Arc<Table>,
    lengths: Lengths,
    width: f32,
    height: f32,
    /// Where each column begins, and the end of the last one.
    lefts: Vec<f32>,
    /// How far the rows are scrolled down and the columns to the right.
    top: f64,
    left: f32,
    /// From where it began to where the pointer is.
    selection: Option<(Cell, Cell)>,
    /// The line to have below the head once the lengths are known.
    going: Option<u32>,
    needle: Option<Needle>,
    /// The cells, by row and column, that read as what is looked for.
    hits: Hits<(usize, usize)>,
    /// The one to be in sight once the lengths are known.
    coming: Option<(usize, usize)>,
}

impl Default for TableView {
    fn default() -> TableView {
        TableView {
            table: Arc::default(),
            lengths: Lengths {
                row: 24.0,
                advance: 8.0,
                pad: 12.0,
                margin: 12.0,
            },
            width: 0.0,
            height: 0.0,
            lefts: vec![0.0],
            top: 0.0,
            left: 0.0,
            selection: None,
            going: None,
            needle: None,
            hits: Hits::default(),
            coming: None,
        }
    }
}

impl TableView {
    pub fn table(&self) -> &Arc<Table> {
        &self.table
    }

    /// The file may have been written: what he reads and has selected stays where it is.
    pub fn read(&mut self, table: Arc<Table>) {
        self.table = table;
        self.place_columns();
        let last = |cell: Cell| Cell {
            row: cell.row.min(self.table.rows().saturating_sub(1)),
            column: cell.column.min(self.table.columns.len().saturating_sub(1)),
        };
        self.selection = self
            .selection
            .map(|(from, to)| (last(from), last(to)))
            .filter(|_| self.table.rows() > 0);
        let first = self.hits.all().is_empty();
        self.hits.set(self.find(), self.hits.gone_to());
        // The cell he was on the way to may be gone.
        self.coming = self.coming.and(self.hits.gone_to());
        if first {
            self.coming = self.hits.seek((0, 0));
        }
        if self.height > 0.0 {
            self.clamp();
        }
    }

    pub fn set_size(&mut self, lengths: Lengths, width: f32, height: f32) {
        let same = self.lengths == lengths;
        (self.width, self.height) = (width, height);
        if !same {
            let row = self.top / f64::from(self.lengths.row);
            self.lengths = lengths;
            self.top = row * f64::from(lengths.row);
            self.place_columns();
        }
        if let Some(line) = self.going.take() {
            self.show_line(line);
        }
        if let Some(cell) = self.coming.take() {
            self.bring(cell);
        }
        self.clamp();
    }

    fn place_columns(&mut self) {
        let lengths = self.lengths;
        let mut left = lengths.margin;
        self.lefts.clear();
        self.lefts.push(left);
        for column in &self.table.columns {
            left += (f32::from(column.width) * lengths.advance + 2.0 * lengths.pad).ceil();
            self.lefts.push(left);
        }
    }

    /// The height of all rows, the head's and the line that says the file is cut included.
    fn total(&self) -> f64 {
        let note = usize::from(self.table.cut.is_some());
        (self.table.rows() + note) as f64 * f64::from(self.lengths.row)
    }

    pub fn furthest(&self) -> f64 {
        (self.total() - f64::from(self.height)).max(0.0)
    }

    /// How far the columns can be scrolled to the right.
    pub fn widest(&self) -> f32 {
        (self.lefts.last().copied().unwrap_or(0.0) + self.lengths.margin - self.width).max(0.0)
    }

    fn clamp(&mut self) {
        self.top = self.top.clamp(0.0, self.furthest());
        self.left = self.left.clamp(0.0, self.widest());
    }

    pub fn position(&self) -> f64 {
        self.top
    }

    pub fn left(&self) -> f32 {
        self.left
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn lengths(&self) -> Lengths {
        self.lengths
    }

    pub fn scroll_to(&mut self, top: f64) {
        self.top = top.clamp(0.0, self.furthest());
    }

    pub fn scroll_by(&mut self, delta: f64) {
        self.scroll_to(self.top + delta);
    }

    pub fn scroll_left(&mut self, delta: f32) {
        self.left = (self.left + delta).clamp(0.0, self.widest());
    }

    /// The rows below the head in sight, and the view's own y of each row: `y_of`.
    pub fn rows(&self) -> Range<usize> {
        let row = f64::from(self.lengths.row);
        let first = 1 + (self.top / row) as usize;
        let last = ((self.top + f64::from(self.height)) / row).ceil() as usize + 1;
        first.min(self.table.rows())..last.min(self.table.rows())
    }

    /// The top of `row` from the view's top; the head is at 0.
    pub fn y_of(&self, row: usize) -> f32 {
        if row == 0 {
            return 0.0;
        }
        (row as f64 * f64::from(self.lengths.row) - self.top) as f32
    }

    /// The columns in sight.
    pub fn columns(&self) -> Range<usize> {
        let count = self.table.columns.len();
        let first = self.lefts.partition_point(|left| *left <= self.left).saturating_sub(1);
        let last = self.lefts.partition_point(|left| *left < self.left + self.width);
        first.min(count)..last.min(count)
    }

    /// The left and the width of `column` from the view's left.
    pub fn x_of(&self, column: usize) -> (f32, f32) {
        let (from, to) = (self.lefts[column], self.lefts[column + 1]);
        (from - self.left, to - from)
    }

    /// The line of the source of the first row in sight below the head.
    pub fn line(&self) -> u32 {
        match self.going {
            Some(line) => line,
            None => self.table.line(self.rows().start),
        }
    }

    /// The row of line `line` comes below the head.
    pub fn show_line(&mut self, line: u32) {
        if self.height <= 0.0 || self.table.rows() == 0 {
            self.going = Some(line);
            return;
        }
        let row = self.table.row_of(line).max(1);
        self.scroll_to((row - 1) as f64 * f64::from(self.lengths.row));
    }

    /// The cell at `x`, `y` from the view's top left; the nearest one where there is none. `None` in an empty table.
    pub fn cell_at(&self, x: f32, y: f32) -> Option<Cell> {
        let (rows, columns) = (self.table.rows(), self.table.columns.len());
        if rows == 0 || columns == 0 {
            return None;
        }
        let row = if y < self.lengths.row {
            0
        } else {
            (((f64::from(y) + self.top) / f64::from(self.lengths.row)) as usize).min(rows - 1)
        };
        let column = self
            .lefts
            .partition_point(|left| *left <= x + self.left)
            .saturating_sub(1);
        Some(Cell {
            row,
            column: column.min(columns - 1),
        })
    }

    // What is looked for.

    fn find(&self) -> Vec<(usize, usize)> {
        let Some(needle) = &self.needle else { return Vec::new() };
        let cells = (0..self.table.rows()).flat_map(|row| (0..self.table.count(row)).map(move |column| (row, column)));
        cells
            .filter(|(row, column)| !needle.find(self.table.cell(*row, *column)).is_empty())
            .collect()
    }

    /// Where he is: at the cell he went to, at the first one selected, else at the first row in sight.
    fn stands(&self) -> (usize, usize) {
        let selected = self.selected().map(|(rows, columns)| (rows.start, columns.start));
        // At the top the head is in it.
        let top = if self.top > 0.0 { self.rows().start } else { 0 };
        self.hits.gone_to().or(selected).unwrap_or((top, 0))
    }

    /// Looks for `needle` from now on, and goes to the first cell from where he is.
    pub fn look_for(&mut self, needle: Option<&Needle>) {
        if self.needle.as_ref() != needle {
            let from = self.stands();
            self.needle = needle.cloned();
            self.hits.set(self.find(), None);
            self.coming = self.hits.seek(from);
        }
    }

    pub fn step_hit(&mut self, forward: bool) {
        let here = self.stands();
        self.coming = self.hits.step(forward, here);
    }

    pub fn hits(&self) -> &Hits<(usize, usize)> {
        &self.hits
    }

    /// Whether the cell reads as what is looked for, and whether he went to it.
    pub fn found(&self, row: usize, column: usize) -> (bool, bool) {
        let cell = (row, column);
        let found = self.hits.all().binary_search(&cell).is_ok();
        (found, self.hits.gone_to() == Some(cell))
    }

    /// He is done with it: the cell he went to is selected, so that it is not lost.
    pub fn select_hit(&mut self) {
        if let Some((row, column)) = self.hits.gone_to() {
            self.press(Cell { row, column });
        }
    }

    /// The cell comes in sight, below the head and what covers the rows after it.
    fn bring(&mut self, (row, column): (usize, usize)) {
        let (high, y) = (self.lengths.row, self.y_of(row));
        if row > 0 && (y < 2.0 * high || y + high > self.height) {
            self.scroll_to(row as f64 * f64::from(high) - f64::from(self.height / 2.0));
        }
        let (x, wide) = self.x_of(column);
        if x < 0.0 || x + wide > self.width {
            self.scroll_left(x - (self.width - wide).max(0.0) / 2.0);
        }
    }

    // The selection.

    pub fn press(&mut self, cell: Cell) {
        self.selection = Some((cell, cell));
    }

    pub fn extend(&mut self, cell: Cell) {
        let from = self.selection.map_or(cell, |(from, _)| from);
        self.selection = Some((from, cell));
    }

    pub fn select_all(&mut self) {
        let (rows, columns) = (self.table.rows(), self.table.columns.len());
        if rows > 0 && columns > 0 {
            let end = Cell {
                row: rows - 1,
                column: columns - 1,
            };
            self.selection = Some((Cell { row: 0, column: 0 }, end));
        }
    }

    pub fn deselect(&mut self) {
        self.selection = None;
    }

    /// The selected rows and columns.
    pub fn selected(&self) -> Option<(Range<usize>, Range<usize>)> {
        let (from, to) = self.selection?;
        let rows = from.row.min(to.row)..from.row.max(to.row) + 1;
        let columns = from.column.min(to.column)..from.column.max(to.column) + 1;
        Some((rows, columns))
    }

    /// The text of the selection: of one cell its own, of more the cells with tabs between them, one row on each line, a
    /// cell with a tab, a line break or a quote in quotes, as a spreadsheet pastes it. A row ends with its own last cell:
    /// one wide row makes no megabytes of tabs of all the others.
    pub fn copy(&self) -> Option<String> {
        let (rows, columns) = self.selected()?;
        if rows.len() == 1 && columns.len() == 1 {
            let text = self.table.cell(rows.start, columns.start);
            return (!text.is_empty()).then(|| text.to_owned());
        }
        let mut copied = String::new();
        for (at, row) in rows.enumerate() {
            if at > 0 {
                copied.push('\n');
            }
            let end = columns.end.min(self.table.count(row));
            for (at, column) in (columns.start..end).enumerate() {
                if at > 0 {
                    copied.push('\t');
                }
                let text = self.table.cell(row, column);
                if text.contains(['\t', '\n', '"']) {
                    copied.push('"');
                    copied.push_str(&text.replace('"', "\"\""));
                    copied.push('"');
                } else {
                    copied.push_str(text);
                }
            }
        }
        Some(copied)
    }
}
