//! The pictures of a frame: the stamps libghostty tracks and the placeholders of the rows, as what is drawn where.

// bindgen names C enum values `<Enum>_<VARIANT>`.
#![allow(non_upper_case_globals)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use ghostty_vt_sys::*;
use zookeepr_proto::picture::{CELL_PARTS, PictureKey, Stamp};

use super::{RenderState, Row};
use crate::graphics::{self, Placed};
use crate::placeholder::Run;
use crate::terminal::{Error, Terminal, check};

/// A picture, or a part of one, and where it is drawn. Lengths are in cells, from the viewport's top-left cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub key: PictureKey,
    /// The picture's size in pixels.
    pub width: u32,
    pub height: u32,
    /// The part of it that shows, in its pixels: x, y, width, height.
    pub source: [u32; 4],
    /// What that part is drawn into: x, y, width, height.
    pub area: [f32; 4],
    /// Whether it keeps its shape and stands in the middle of `area`; else it fills it.
    pub fit: bool,
    /// The cells it shows in: x, y, width, height. They can lie outside the viewport.
    pub cells: [i32; 4],
    /// Drawn above the text from 0 on, below it before that, and below coloured backgrounds from
    /// [`Picture::BELOW_BACKGROUND`] on down. Pictures are listed from low to high.
    pub z: i32,
}

impl Picture {
    /// The highest `z` that is below the cells' background colours (the protocol's bound).
    pub const BELOW_BACKGROUND: i32 = i32::MIN / 2 - 1;
}

/// The stamps of the captured screen.
#[derive(Default)]
pub(super) struct Stamps {
    /// Of the image storage they were read from; 0 before there was one.
    generation: u64,
    images: HashMap<u32, Stamp>,
    /// Those the text places.
    in_text: Vec<Placed>,
    /// Read again since the last frame.
    changed: bool,
}

impl Stamps {
    pub(super) fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    pub(super) fn read(&mut self, term: &Terminal) -> Result<(), Error> {
        let generation = term.stamps_generation();
        if generation == self.generation {
            return Ok(());
        }
        let mut placed = term.stamps()?;
        self.images = placed
            .iter()
            .filter_map(|placed| {
                let pixels = graphics::pixels(term.raw_terminal(), placed.image)?;
                Some((placed.image, Stamp::read(&pixels)?))
            })
            .collect();
        placed.retain(|placed| placed.in_text);
        self.in_text = placed;
        self.generation = generation;
        self.changed = true;
        Ok(())
    }

    /// The placement a run asks for: its cells' columns and rows.
    fn of_run(&self, run: &Run) -> Option<(&Stamp, [u32; 2])> {
        let placed = self
            .in_text
            .iter()
            .find(|placed| placed.image == run.image && (run.placement == 0 || placed.placement == run.placement))?;
        let inside = run.row < placed.rows && run.col < placed.cols;
        inside.then_some((self.images.get(&run.image)?, [placed.cols, placed.rows]))
    }
}

impl RenderState {
    /// The pictures of the captured screen, whose rows are `rows`.
    pub(super) fn pictures(&mut self, rows: &[Row]) -> Result<Arc<[Picture]>, Error> {
        let mut placements = 0u64;
        self.state_get(
            GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION,
            &mut placements,
        )?;
        let changed = std::mem::take(&mut self.stamps.changed) | (self.placements != placements);
        self.placements = placements;
        let last = self.last.as_ref().map(|last| Arc::clone(&last.pictures));
        if let Some(last) = &last
            && !changed
            && self.stamps.in_text.is_empty()
        {
            return Ok(Arc::clone(last));
        }
        let mut out = Vec::new();
        if !self.stamps.is_empty() {
            self.at_cells(None, &mut out)?;
            for (y, row) in rows.iter().enumerate() {
                self.in_text(y, row, &mut out);
            }
            out.sort_by_key(|picture: &Picture| picture.z);
        }
        Ok(match last {
            Some(last) if *last == *out => last,
            _ => out.into(),
        })
    }

    /// Those placed at a cell, the newest last: it is drawn over the others of its z. libghostty has them in a hash map.
    /// `stamps`: those of another state of the same terminal.
    pub(super) fn at_cells(&mut self, stamps: Option<&Stamps>, out: &mut Vec<Picture>) -> Result<(), Error> {
        let mut found = Vec::new();
        if self.images_it.is_null() {
            // SAFETY: NULL selects the default allocator and the out pointer is valid.
            check("ghostty_render_state_image_iterator_new", unsafe {
                ghostty_render_state_image_iterator_new(ptr::null(), &mut self.images_it)
            })?;
        }
        let mut images_it = self.images_it;
        self.state_get(
            GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR,
            &mut images_it,
        )?;
        // SAFETY: `images_it` was populated by the render state above and the state is not updated while it is read.
        while unsafe { ghostty_render_state_image_iterator_next(self.images_it) } {
            let kind: GhosttyRenderStateKittyPlacementKind =
                self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_KIND)?;
            let id: u32 = self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID)?;
            let Some(stamp) = stamps.unwrap_or(&self.stamps).images.get(&id).filter(|_| {
                kind == GhosttyRenderStateKittyPlacementKind_GHOSTTY_RENDER_STATE_KITTY_PLACEMENT_KIND_FIXED
            }) else {
                continue;
            };
            let col: i32 = self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL)?;
            let row: i32 = self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW)?;
            let cols: u32 = self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_COLS)?;
            let rows: u32 = self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_ROWS)?;
            let from: u32 = self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y)?;
            let parts = |n: u32| n as f32 / CELL_PARTS as f32;
            let picture = Picture {
                key: stamp.key,
                width: stamp.width,
                height: stamp.height,
                source: stamp.source,
                area: [
                    col as f32 + parts(stamp.offset[0].into()),
                    row as f32 - stamp.rows_above(from) as f32 + parts(stamp.offset[1].into()),
                    parts(stamp.size[0]),
                    parts(stamp.size[1]),
                ],
                fit: false,
                cells: [
                    col,
                    row,
                    i32::try_from(cols).unwrap_or(i32::MAX),
                    i32::try_from(rows).unwrap_or(i32::MAX),
                ],
                z: self.image_get(GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_Z)?,
            };
            found.push((id, picture));
        }
        // The core numbers them in the order they came.
        found.sort_by_key(|(id, _)| *id);
        out.extend(found.into_iter().map(|(_, picture)| picture));
        Ok(())
    }

    /// Those the text of `row`, the `y`-th, places. Rows that go on one another are one picture.
    pub(super) fn in_text(&self, y: usize, row: &Row, out: &mut Vec<Picture>) {
        for run in row.placeholders.iter().flat_map(|runs| runs.iter()) {
            let Some((stamp, [cols, lines])) = self.stamps.of_run(run) else {
                continue;
            };
            let (x, y) = (i32::from(run.x), y as i32);
            let picture = Picture {
                key: stamp.key,
                width: stamp.width,
                height: stamp.height,
                source: stamp.source,
                area: [
                    x as f32 - run.col as f32,
                    y as f32 - run.row as f32,
                    cols as f32,
                    lines as f32,
                ],
                fit: true,
                cells: [x, y, u32::from(run.width).min(cols - run.col) as i32, 1],
                z: -1,
            };
            let above = out.iter_mut().rev().find(|above| {
                let [x, y, width, height] = above.cells;
                let goes_on = Picture {
                    cells: [x, y + height, width, 1],
                    ..**above
                };
                goes_on == picture
            });
            match above {
                Some(above) => above.cells[3] += 1,
                None => out.push(picture),
            }
        }
    }

    fn image_get<T: Default>(&self, data: GhosttyRenderStateImageData) -> Result<T, Error> {
        let mut out = T::default();
        // SAFETY: `images_it` is on a placement; every caller asks for the type render.h documents for `data`.
        check("ghostty_render_state_image_get", unsafe {
            ghostty_render_state_image_get(self.images_it, data, (&raw mut out).cast::<c_void>())
        })?;
        Ok(out)
    }
}

/// The number a placeholder's colour stands for: a palette index, or a colour's 24 bits; 0 for none.
pub(super) fn color_number(c: GhosttyStyleColor) -> u32 {
    match GhosttyStyleColorTag::from(c.tag) {
        // SAFETY: the tag says `palette` is the active union field (style.h).
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_PALETTE => u32::from(unsafe { c.value.palette }),
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_RGB => {
            // SAFETY: the tag says `rgb` is the active union field (style.h).
            let GhosttyColorRgb { r, g, b } = unsafe { c.value.rgb };
            u32::from_be_bytes([0, r, g, b])
        }
        _ => 0,
    }
}
