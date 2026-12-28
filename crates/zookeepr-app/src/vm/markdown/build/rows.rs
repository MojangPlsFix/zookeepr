//! Tables, whose cells are gathered one after the other into the text of their row.

use std::ops::Range;
use std::sync::Arc;

use super::super::table::Building;
use super::super::{Align, CELLS_MAX, Kind, ROW_MAX};
use super::{Builder, CELLS, COLUMNS_MAX, TOO_WIDE};

impl Builder<'_> {
    pub(super) fn open_table(&mut self, html: bool, aligns: impl Iterator<Item = Align>) -> Result<(), &'static str> {
        if self.table.is_none() {
            self.flush()?;
            self.table = Some(Building::new(self.page.tables.len() as u32, html, aligns));
        }
        Ok(())
    }

    pub(super) fn open_row(&mut self, head: bool) {
        if let Some(table) = &mut self.table {
            table.head = head;
        }
    }

    pub(super) fn open_cell(&mut self, align: Option<Align>) {
        self.close_cell();
        if let Some(table) = &mut self.table {
            if let Some(align) = align {
                table.align(align);
            }
            table.open = Some(self.flow.text.len() as u32);
        }
    }

    pub(super) fn close_cell(&mut self) {
        if let Some(table) = &mut self.table
            && let Some(from) = table.open.take()
        {
            let cell = self.flow.end_cell(from);
            table.cells.push(cell);
            self.cells += 1;
        }
    }

    pub(super) fn close_row(&mut self) -> Result<(), &'static str> {
        self.close_cell();
        let Some(mut table) = self.table.take() else {
            return Ok(());
        };
        let cells = std::mem::take(&mut table.cells);
        let flow = std::mem::take(&mut self.flow);
        if cells.is_empty() {
            self.table = Some(table);
            return Ok(());
        }
        if self.cells > CELLS_MAX {
            return Err(CELLS);
        }
        if flow.text.len() > ROW_MAX || cells.len() > COLUMNS_MAX {
            return Err(TOO_WIDE);
        }
        let at = self.page.blocks.len();
        let pictures = &flow.pictures;
        // One right behind the text of a cell is in it: the next one begins after the tab.
        let pictured = |cell: &Range<u32>| {
            pictures
                .iter()
                .any(|(before, _)| (cell.start..=cell.end).contains(before))
        };
        table.count(at as u32, &flow.text, &cells, pictured);
        let (joined, head) = (table.last.is_some(), table.head);
        let text: Arc<str> = flow.text.strip_suffix('\t').unwrap_or(&flow.text).into();
        self.push(
            Kind::Row {
                table: table.id,
                head,
                last: false,
            },
            flow,
        )?;
        if let Some(block) = self.page.blocks.last_mut() {
            (block.text, block.cells, block.joined, block.align) = (text, cells, joined, Align::Left);
        }
        table.last = Some(at);
        table.first = table.first.or(Some(at));
        self.table = Some(table);
        Ok(())
    }

    pub(super) fn close_table(&mut self) -> Result<(), &'static str> {
        self.close_row()?;
        let Some(table) = self.table.take() else { return Ok(()) };
        if let Some(at) = table.last {
            if let Kind::Row { last, .. } = &mut self.page.blocks[at].kind {
                *last = true;
            }
            self.page.tables.push(table.done());
        }
        Ok(())
    }
}
