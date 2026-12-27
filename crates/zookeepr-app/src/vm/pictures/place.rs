//! Where a picture goes: from the cells the VT names to device pixels.

use zookeepr_vt::render::Picture;

use super::Size;

/// The longest side a picture is drawn from; one shown larger is stretched.
pub const TEXTURE_MAX: u32 = 4096;

/// A picture on the grid, in device pixels from its first cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// What of it shows: left, top, right, bottom, within the grid.
    pub shows: [i32; 4],
    /// Where all of it would stand with the border around its pixels ([`super::framed`]): left, top, width, height.
    pub whole: [f32; 4],
    /// The size to draw it from: as it stands, but never more than its own pixels.
    pub size: Size,
}

/// The place of `picture` on a `grid` (columns, rows) of `cell` pixels; `None` where nothing of it shows.
pub fn place(picture: &Picture, cell: Size, grid: (u16, u16)) -> Option<Place> {
    let of = [cell.0 as f32, cell.1 as f32];
    let mut area = [0, 1, 2, 3].map(|n| picture.area[n] * of[n % 2]);
    let source = picture.source.map(|side| side.max(1) as f32);
    if picture.fit {
        let scale = (area[2] / source[2]).min(area[3] / source[3]);
        for n in [0, 1] {
            let side = source[n + 2] * scale;
            area[n] += (area[n + 2] - side) / 2.0;
            area[n + 2] = side;
        }
    }
    // Whole pixels, so that one shown in its own size stays sharp and parts of one meet.
    let edges = [area[0], area[1], area[0] + area[2], area[1] + area[3]].map(|edge| edge.round());
    let side = [(edges[2] - edges[0]).max(1.0), (edges[3] - edges[1]).max(1.0)];
    let cells = [0, 1].map(|n| {
        let from = i64::from(picture.cells[n]).clamp(0, i64::from([grid.0, grid.1][n]));
        let to =
            (i64::from(picture.cells[n]) + i64::from(picture.cells[n + 2])).clamp(0, i64::from([grid.0, grid.1][n]));
        [from as i32 * of[n] as i32, to as i32 * of[n] as i32]
    });
    let shows = [
        cells[0][0].max(edges[0] as i32),
        cells[1][0].max(edges[1] as i32),
        cells[0][1].min((edges[0] + side[0]) as i32),
        cells[1][1].min((edges[1] + side[1]) as i32),
    ];
    if shows[0] >= shows[2] || shows[1] >= shows[3] {
        return None;
    }
    let scale = [side[0] / source[2], side[1] / source[3]];
    let whole = [picture.width as f32 * scale[0], picture.height as f32 * scale[1]];
    let from = [picture.source[0] as f32, picture.source[1] as f32];
    let size = drawn_size((picture.width, picture.height), whole);
    let border = [whole[0] / size.0 as f32, whole[1] / size.1 as f32];
    Some(Place {
        shows,
        whole: [
            edges[0] - from[0] * scale[0] - border[0],
            edges[1] - from[1] * scale[1] - border[1],
            whole[0] + 2.0 * border[0],
            whole[1] + 2.0 * border[1],
        ],
        size,
    })
}

/// The size to scale a picture of `own` pixels to that stands `whole` large.
fn drawn_size(own: Size, whole: [f32; 2]) -> Size {
    let side = |own: u32, whole: f32| (whole.ceil() as u32).clamp(1, own.clamp(1, TEXTURE_MAX));
    (side(own.0, whole[0]), side(own.1, whole[1]))
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::picture::PictureKey;

    use super::*;

    fn picture(size: Size, source: [u32; 4], area: [f32; 4], fit: bool, cells: [i32; 4]) -> Picture {
        Picture {
            key: PictureKey([0; 16]),
            width: size.0,
            height: size.1,
            source,
            area,
            fit,
            cells,
            z: 0,
        }
    }

    const CELL: Size = (10, 20);
    const GRID: (u16, u16) = (80, 24);

    #[test]
    fn one_in_its_own_size_is_not_scaled() {
        let icon = picture((25, 30), [0, 0, 25, 30], [2.5, 1.0, 2.5, 1.5], false, [2, 1, 3, 2]);
        let place = place(&icon, CELL, GRID).expect("shown");
        assert_eq!(place.shows, [25, 20, 50, 50]);
        assert_eq!((place.whole, place.size), ([24.0, 19.0, 27.0, 32.0], (25, 30)));
    }

    #[test]
    fn a_big_one_is_drawn_from_what_it_takes() {
        let photo = |area| picture((4000, 3000), [0, 0, 4000, 3000], area, false, [0, 0, 40, 15]);
        let shown = place(&photo([0.0, 0.0, 40.0, 15.0]), CELL, GRID).expect("shown");
        assert_eq!((shown.shows, shown.size), ([0, 0, 400, 300], (400, 300)));
        // Twice the pixels on a finer display.
        let fine = place(&photo([0.0, 0.0, 40.0, 15.0]), (20, 40), GRID).expect("shown");
        assert_eq!((fine.shows, fine.size), ([0, 0, 800, 600], (800, 600)));
        // Stretched, it has no more pixels than its own, and no more than a texture takes.
        let icon = picture((16, 16), [0, 0, 16, 16], [0.0, 0.0, 10.0, 5.0], false, [0, 0, 10, 5]);
        assert_eq!(place(&icon, CELL, GRID).expect("shown").size, (16, 16));
        let wide = picture(
            (9000, 10),
            [0, 0, 9000, 10],
            [0.0, 0.0, 800.0, 1.0],
            false,
            [0, 0, 800, 1],
        );
        assert_eq!(place(&wide, CELL, GRID).expect("shown").size, (4096, 10));
    }

    #[test]
    fn a_part_shows_in_its_place_of_the_whole() {
        let part = picture((100, 80), [50, 20, 50, 40], [1.0, 1.0, 10.0, 4.0], false, [1, 1, 10, 4]);
        let place = place(&part, CELL, GRID).expect("shown");
        assert_eq!(place.shows, [10, 20, 110, 100]);
        assert_eq!((place.whole, place.size), ([-92.0, -22.0, 204.0, 164.0], (100, 80)));
    }

    #[test]
    fn one_in_text_keeps_its_shape_in_the_middle() {
        // 100 x 80 pixels, and one row of its cells is there.
        let wide = picture((200, 80), [0, 0, 200, 80], [3.0, 2.0, 10.0, 4.0], true, [3, 3, 10, 1]);
        let wide = place(&wide, CELL, GRID).expect("shown");
        assert_eq!((wide.whole, wide.size), ([29.0, 59.0, 102.0, 42.0], (100, 40)));
        assert_eq!(wide.shows, [30, 60, 130, 80]);
        let high = picture((40, 80), [0, 0, 40, 80], [0.0, 0.0, 10.0, 4.0], true, [0, 0, 10, 4]);
        assert_eq!(place(&high, CELL, GRID).expect("shown").whole, [29.0, -1.0, 42.0, 82.0]);
    }

    #[test]
    fn nothing_leaves_the_grid_or_its_cells() {
        let big = |cells| picture((100, 100), [0, 0, 100, 100], [-5.0, -5.0, 200.0, 200.0], false, cells);
        assert_eq!(
            place(&big([-5, -5, 200, 200]), CELL, GRID).expect("shown").shows,
            [0, 0, 800, 480]
        );
        assert_eq!(
            place(&big([2, 3, 4, 1]), CELL, GRID).expect("shown").shows,
            [20, 60, 60, 80]
        );
        for cells in [
            [80, 0, 5, 5],
            [0, 24, 5, 5],
            [-5, 0, 5, 5],
            [0, -9, 5, 9],
            [i32::MAX, 0, i32::MAX, 5],
            [3, 3, 0, 1],
        ] {
            assert_eq!(place(&big(cells), CELL, GRID), None, "{cells:?}");
        }
        // It ends before its cells do.
        let small = picture((5, 5), [0, 0, 5, 5], [1.0, 1.0, 0.5, 0.25], false, [1, 1, 1, 1]);
        assert_eq!(place(&small, CELL, GRID).expect("shown").shows, [10, 20, 15, 25]);
        // Next to nothing is a pixel.
        let speck = picture((5, 5), [0, 0, 5, 5], [1.0, 1.0, 0.001, 0.001], false, [1, 1, 1, 1]);
        assert_eq!(place(&speck, CELL, GRID).expect("shown").shows, [10, 20, 11, 21]);
    }
}
