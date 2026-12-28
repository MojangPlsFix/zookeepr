//! The changed pictures in the code view: one row of their own height in each such file.

use super::CodeView;
use crate::vm::files::block::{Block, Key};
use crate::vm::files::compare::Shows;
use crate::vm::files::doc::Row;

impl CodeView {
    /// What is shown as pictures from now on.
    pub fn set_shows(&mut self, shows: Shows) {
        if self.shows == shows {
            return;
        }
        self.shows = shows;
        self.selection = None;
        self.revision += 1;
        self.keeping(|view| {
            let split = view.split;
            for block in &mut view.blocks {
                block.shows = shows;
                if block.doc.is_some() {
                    block.lay_out(split && !matches!(block.key, Key::Plain(_)));
                }
            }
        });
    }

    /// The blocks in sight that show pictures, each with how far below the view's top its row begins.
    pub fn pictures_in_sight(&self) -> impl Iterator<Item = (&Block, f32)> + '_ {
        self.seen().into_iter().filter_map(|seen| {
            let block = &self.blocks[seen.block];
            let row = seen.rows.clone().find(|row| block.rows[*row] == Row::Pictures)?;
            Some((block, seen.y + block.top(row, self.metrics)))
        })
    }

    /// The rows of pictures are as high as `height` says.
    pub fn measure_pictures(&mut self, heights: &[(Key, f32)]) {
        let differs = |block: &Block| {
            heights
                .iter()
                .any(|(key, height)| block.key == *key && block.pictures.0 != *height)
        };
        if !self.blocks.iter().any(differs) {
            return;
        }
        self.keeping(|view| {
            for block in &mut view.blocks {
                if let Some((_, height)) = heights.iter().find(|(key, _)| *key == block.key) {
                    block.pictures.0 = *height;
                    block.measure_remarks();
                }
            }
        });
    }
}
