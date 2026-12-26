//! Where a picture shows: the part of it, its size and the cells it takes, from the numbers a program gives.

use zookeepr_proto::picture::{CELL_PARTS, PICTURE_MAX_CELLS};
use zookeepr_vt::Terminal;

use super::Image;
use super::command::{self, Keys, Refusal};

/// Where and how large a picture shows.
pub(super) struct Spot {
    pub source: [u32; 4],
    pub size: [u32; 2],
    pub offset: [u16; 2],
    pub cols: u32,
    pub rows: u32,
}

impl Spot {
    /// Which of the stamps from number `first` on show at the cursor exactly where this would, at the same `z`; the oldest first.
    pub fn under(&self, vt: &Terminal, first: u32, z: i32) -> Vec<u32> {
        let (Ok((x, y)), Ok(above)) = (vt.cursor(), vt.scrollback_rows()) else {
            return Vec::new();
        };
        let at = (x, above as u32 + u32::from(y));
        let shown = vt.stamps_from(first).unwrap_or_default().into_iter();
        let same = shown.filter(|(placed, stamp)| {
            (placed.at, placed.z) == (Some(at), z) && (stamp.size, stamp.offset) == (self.size, self.offset)
        });
        same.map(|(placed, _)| placed.image).collect()
    }

    /// What moves the cursor from the picture's first cell to the right of its last row, or below it at the edge.
    pub fn past(&self, vt: &Terminal) -> Vec<u8> {
        let (Ok((x, y)), Ok((cols, rows))) = (vt.cursor(), vt.size()) else {
            return Vec::new();
        };
        let column = u32::from(x) + self.cols;
        let (column, below) = if column < u32::from(cols) { (column, 0) } else { (0, 1) };
        // Of one taller than the screen at most a screen's rows scroll, as in kitty.
        let most = u32::from(rows - 1 - y) + u32::from(rows);
        let down = (self.rows - 1 + below).min(most);
        format!("{}\x1b[{}G", "\x1bD".repeat(down as usize), column + 1).into_bytes()
    }

    pub fn of(keys: &Keys, image: &Image, cell: (u16, u16), in_text: bool) -> Result<Spot, Refusal> {
        // The part of `side` pixels that shows.
        let part = |from: u8, len: u8, side: u32| {
            let from = keys.get(from).min(side);
            let len = keys.given(len).filter(|&len| len > 0).unwrap_or(side);
            (from, len.min(side - from))
        };
        let (x, width) = part(b'x', b'w', image.width);
        let (y, height) = part(b'y', b'h', image.height);
        let (x, y, width, height) = if in_text {
            // Its cells say which piece shows.
            (0, 0, image.width, image.height)
        } else {
            (x, y, width, height)
        };
        if width == 0 || height == 0 {
            return Err(command::NOTHING_SHOWS);
        }
        let (cell_w, cell_h) = (u64::from(cell.0), u64::from(cell.1));
        let (left, top) = if in_text {
            (0, 0)
        } else {
            let within = |key, side: u64| u64::from(keys.get(key)).min(side - 1);
            (within(b'X', cell_w), within(b'Y', cell_h))
        };
        let (cols, rows) = (u64::from(keys.get(b'c')), u64::from(keys.get(b'r')));
        let (wide, high) = (u64::from(width), u64::from(height));
        let (box_w, box_h) = (
            (cols * cell_w).saturating_sub(left).max(1),
            (rows * cell_h).saturating_sub(top).max(1),
        );
        let (shown_w, shown_h) = match (cols, rows) {
            (0, 0) => (wide, high),
            (_, 0) => (box_w, (box_w * high / wide).max(1)),
            (0, _) => ((box_h * wide / high).max(1), box_h),
            _ => (box_w, box_h),
        };
        let (cols, rows) = ((shown_w + left).div_ceil(cell_w), (shown_h + top).div_ceil(cell_h));
        if cols.max(rows) > u64::from(PICTURE_MAX_CELLS) {
            return Err(command::TOO_LARGE);
        }
        // At most a few thousand cells: it fits.
        let parts = |len: u64, cell: u64| (len * u64::from(CELL_PARTS) / cell) as u32;
        Ok(Spot {
            source: [x, y, width, height],
            size: [parts(shown_w, cell_w), parts(shown_h, cell_h)],
            offset: [parts(left, cell_w) as u16, parts(top, cell_h) as u16],
            cols: cols as u32,
            rows: rows as u32,
        })
    }
}
