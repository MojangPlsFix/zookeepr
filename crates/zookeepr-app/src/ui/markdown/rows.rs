//! The rows of a table: how wide its columns are, and what stands in its cells.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{SharedString, px};

use super::block::{Base, Place, Shaper, rect};
use super::line::Places;
use super::scene::{Boxed, Laid};
use super::{Shown, look};
use crate::ui::theme;
use crate::vm::markdown::table::widths;
use crate::vm::markdown::{Align, Block, Kind};

/// The bytes of a cell that say how wide its column is: one that goes on fills any room, and all those of a table are measured at
/// once.
const MEASURED: usize = 512;

impl Shaper<'_> {
    /// How wide the columns of table `table` are in `room`.
    fn columns(&mut self, table: u32, room: f32) -> Rc<[f32]> {
        if let Some(known) = self.tables.get(&table) {
            return Rc::clone(known);
        }
        let page = Arc::clone(&self.page);
        let around = 2.0 * self.px(look::CELL_X);
        let (mut natural, mut least) = (Vec::new(), Vec::new());
        for column in &page.tables[table as usize].columns {
            let (mut whole, mut word) = (0.0f32, 0.0f32);
            for (at, cell) in &column.cells {
                let block = &page.blocks[*at as usize];
                let Some(cell) = block.cells.get(*cell as usize) else {
                    continue;
                };
                let (from, to) = (cell.start as usize, cell.end as usize);
                let range = from..block.text.floor_char_boundary(to.min(from + MEASURED));
                let base = self.base(block);
                let runs = self.runs(block, &range, &base);
                let text = SharedString::from(block.text[range].to_owned());
                let system = self.window.text_system();
                let lines = system
                    .shape_text(text, px(base.size), &runs, None, None)
                    .unwrap_or_default();
                for line in &lines {
                    let (layout, places) = (&line.unwrapped_layout, Places::of(&line.unwrapped_layout));
                    whole = whole.max(f32::from(layout.width));
                    let mut from = 0;
                    for part in line.text.split(' ') {
                        let to = from + part.len();
                        word = word.max(places.x(to) - places.x(from));
                        from = to + 1;
                    }
                }
                for (before, picture) in &block.pictures {
                    if (cell.start..=cell.end).contains(before)
                        && let Shown::Ready { size, .. } = (self.look.picture)(picture)
                    {
                        let (wide, _) = self.picture_size(picture, size, f32::MAX);
                        whole = whole.max(wide);
                        word = word.max(wide.min(self.px(look::WIDTH) / 8.0));
                    }
                }
            }
            // Rounded up, or its last word would not fit.
            natural.push(whole.ceil() + around + 1.0);
            // An address or a sum may be cut; a word is not.
            least.push(word.min(self.px(look::WIDTH) / 4.0).ceil() + around + 1.0);
        }
        let widths: Rc<[f32]> = widths(&natural, &least, room).into();
        self.tables.insert(table, Rc::clone(&widths));
        widths
    }

    pub(super) fn table_row(&mut self, laid: &mut Laid, block: &Block, base: &Base, place: Place) -> f32 {
        let Kind::Row { table, head, last } = block.kind else {
            return 0.0;
        };
        let widths = self.columns(table, place.width);
        let (around, above) = (self.px(look::CELL_X), self.px(look::CELL_Y));
        let page = Arc::clone(&self.page);
        let table = &page.tables[table as usize];
        let (mut x, mut high) = (place.x, base.line);
        for (at, cell) in block.cells.iter().enumerate() {
            let width = widths.get(at).copied().unwrap_or(0.0);
            let place = Place {
                x: x + around,
                y: place.y + above,
                width: (width - 2.0 * around).max(1.0),
                align: table.columns.get(at).map_or(Align::Left, |column| column.align),
            };
            if cell.start < cell.end || block.pictures.iter().any(|(before, _)| *before == cell.start) {
                let height = self.flow(laid, block, cell.start as usize..cell.end as usize, base, place);
                high = high.max(height);
            }
            x += width;
        }
        let height = high + 2.0 * above;
        let line = crate::vm::metrics::hairline(self.window.scale_factor());
        let whole: f32 = widths.iter().sum();
        if !last {
            laid.boxes.push(Boxed {
                bounds: rect(place.x, place.y + height - line, whole.min(place.width), line),
                fill: Some(if head { theme::LINE_STRONG } else { theme::LINE }.into()),
                line: None,
                round: 0.0,
                inside: false,
            });
        }
        self.widen(laid, table.first as usize, place.x, place.width, whole);
        height
    }
}
