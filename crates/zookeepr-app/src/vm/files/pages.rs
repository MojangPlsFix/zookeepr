//! Where the pages of a document stand, one below the other, and how far they are scrolled. The place is a page and the part
//! of it that is above, so that another width, another zoom or the document written anew leaves him where he reads.

/// Around the pages, and between two.
pub const AROUND: f32 = 24.0;
pub const BETWEEN: f32 = 16.0;
/// Logical px of a point at 100 %, where there is room: A4 is 893 px wide then.
pub const FULL: f32 = 1.5;
const ZOOMS: [f32; 12] = [0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
const WHOLE: usize = 4;

/// A page in sight, from the left and the top of the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug)]
pub struct Pages {
    /// Of each page, in points.
    sizes: Vec<(f32, f32)>,
    room: (f32, f32),
    zoom: usize,
    /// The page at the top of the view, and which part of it and of the space below it is above.
    at: usize,
    part: f64,
    /// How far they are scrolled to the right, where they are wider than the view.
    left: f32,
    /// Where each page begins, and the end; the widest.
    tops: Vec<f64>,
    widest: f32,
}

impl Default for Pages {
    fn default() -> Pages {
        Pages {
            sizes: Vec::new(),
            room: (0.0, 0.0),
            zoom: WHOLE,
            at: 0,
            part: 0.0,
            left: 0.0,
            tops: Vec::new(),
            widest: 0.0,
        }
    }
}

impl Pages {
    pub fn count(&self) -> usize {
        self.sizes.len()
    }

    /// The document has pages of these sizes now. He stays on the page he reads, or on the last.
    pub fn read(&mut self, sizes: Vec<(f32, f32)>) {
        let first = self.sizes.is_empty();
        self.sizes = sizes;
        if self.at >= self.sizes.len() {
            (self.at, self.part) = (self.sizes.len().saturating_sub(1), 0.0);
        }
        self.add_up();
        if first {
            self.scroll_to(0.0);
        }
    }

    fn size(&self, page: usize) -> (f32, f32) {
        let (width, height) = self.sizes[page];
        let fits = FULL.min((self.room.0 - 2.0 * AROUND).max(1.0) / width);
        let scale = fits * ZOOMS[self.zoom];
        (width * scale, height * scale)
    }

    fn add_up(&mut self) {
        // The space above the first page is no part of it.
        let above = (self.part < 0.0).then(|| self.position());
        let mut top = f64::from(AROUND);
        self.tops.clear();
        self.widest = 0.0;
        for page in 0..self.sizes.len() {
            let (width, height) = self.size(page);
            self.tops.push(top);
            top += f64::from(height + BETWEEN);
            self.widest = self.widest.max(width);
        }
        self.tops.push(top);
        if let Some(above) = above {
            self.scroll_to(above);
        }
    }

    /// The view is `width` by `height` px.
    pub fn set_room(&mut self, width: f32, height: f32) {
        let before = std::mem::replace(&mut self.room, (width, height));
        if before.0 != width {
            self.add_up();
        }
        self.hold();
    }

    /// Nothing is scrolled beyond an end.
    fn hold(&mut self) {
        self.scroll_to(self.position());
        self.scroll_left(0.0);
    }

    // The scroll.

    /// How far they are scrolled.
    pub fn position(&self) -> f64 {
        match (self.tops.get(self.at), self.tops.get(self.at + 1)) {
            (Some(top), Some(next)) => top + self.part * (next - top),
            _ => 0.0,
        }
    }

    /// How far they can be scrolled.
    pub fn furthest(&self) -> f64 {
        let end = self.tops.last().map_or(0.0, |end| end + f64::from(AROUND - BETWEEN));
        (end - f64::from(self.room.1)).max(0.0)
    }

    pub fn height(&self) -> f32 {
        self.room.1
    }

    pub fn scroll_to(&mut self, position: f64) {
        if self.sizes.is_empty() {
            return;
        }
        let to = position.clamp(0.0, self.furthest());
        self.at = self.tops[..self.sizes.len()]
            .partition_point(|top| *top <= to)
            .saturating_sub(1);
        let (top, next) = (self.tops[self.at], self.tops[self.at + 1]);
        // Above the first page it is less than nothing.
        self.part = (to - top) / (next - top);
    }

    pub fn scroll_by(&mut self, delta: f32) {
        self.scroll_to(self.position() + f64::from(delta));
    }

    pub fn scroll_left(&mut self, delta: f32) {
        let most = (self.widest + 2.0 * AROUND - self.room.0).max(0.0) / 2.0;
        self.left = (self.left + delta).clamp(-most, most);
    }

    /// The page he reads, counted from 1: the one in the middle of the view, the last one at the end.
    pub fn current(&self) -> usize {
        let position = self.position();
        if position >= self.furthest() && position > 0.0 {
            return self.sizes.len();
        }
        let middle = position + f64::from(self.room.1) / 2.0;
        let pages = self.sizes.len();
        self.tops[..pages.min(self.tops.len())]
            .partition_point(|top| *top <= middle)
            .max(1)
    }

    /// The pages in sight.
    pub fn seen(&self) -> Vec<Seen> {
        let mut seen = Vec::new();
        for page in self.at..self.sizes.len() {
            let y = (self.tops[page] - self.position()) as f32;
            if y >= self.room.1 {
                break;
            }
            let (width, height) = self.size(page);
            if y + height > 0.0 {
                let x = (self.room.0 - width) / 2.0 - self.left;
                seen.push(Seen {
                    page,
                    x,
                    y,
                    width,
                    height,
                });
            }
        }
        seen
    }

    /// How wide page `page` is, in px.
    pub fn width(&self, page: usize) -> Option<f32> {
        (page < self.sizes.len()).then(|| self.size(page).0)
    }

    // The zoom.

    /// In percent of what fits.
    pub fn zoom(&self) -> u32 {
        (ZOOMS[self.zoom] * 100.0).round() as u32
    }

    /// Larger by `steps`; what is at `at` in the view stays there.
    pub fn zoom_by(&mut self, steps: i32, at: (f32, f32)) {
        let to = self.zoom.saturating_add_signed(steps as isize).min(ZOOMS.len() - 1);
        self.set_zoom(to, at);
    }

    pub fn zoom_whole(&mut self, at: (f32, f32)) {
        self.set_zoom(WHOLE, at);
    }

    fn set_zoom(&mut self, zoom: usize, (x, y): (f32, f32)) {
        if zoom == self.zoom || self.sizes.is_empty() {
            return;
        }
        let larger = ZOOMS[zoom] / ZOOMS[self.zoom];
        let under = self.position() + f64::from(y);
        let page = self.tops[..self.sizes.len()]
            .partition_point(|top| *top <= under)
            .saturating_sub(1);
        // The space between two pages stays as it is.
        let into = under - self.tops[page];
        let high = f64::from(self.size(page).1);
        self.zoom = zoom;
        self.add_up();
        let into = into.min(high) * f64::from(larger) + (into - high).max(0.0);
        self.scroll_to(self.tops[page] + into - f64::from(y));
        let from_middle = x - self.room.0 / 2.0;
        self.left = (self.left + from_middle) * larger - from_middle;
        self.scroll_left(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (600.0, 800.0);

    fn pages(sizes: Vec<(f32, f32)>, room: (f32, f32)) -> Pages {
        let mut pages = Pages::default();
        pages.read(sizes);
        pages.set_room(room.0, room.1);
        pages
    }

    #[test]
    fn a_page_is_as_wide_as_the_room_and_no_wider_than_it_reads_well() {
        let of = |room: f32, size| {
            let seen = pages(vec![size], (room, 5_000.0)).seen()[0];
            (seen.x, seen.y, seen.width, seen.height)
        };
        assert_eq!(of(2_000.0, A4), (550.0, 24.0, 900.0, 1_200.0));
        assert_eq!(of(648.0, A4), (24.0, 24.0, 600.0, 800.0));
        assert_eq!(of(2_000.0, (100.0, 50.0)).2, 150.0, "a small one is not blown up");
        assert!(of(10.0, A4).2 > 0.0);
    }

    #[test]
    fn only_pages_in_sight_are_drawn_and_the_number_is_of_the_one_in_the_middle() {
        // Each is 800 high and 16 from the next.
        let mut pages = pages(vec![A4; 500], (648.0, 600.0));
        let seen = |pages: &Pages| pages.seen().iter().map(|seen| (seen.page, seen.y)).collect::<Vec<_>>();
        assert_eq!((seen(&pages), pages.current()), (vec![(0, 24.0)], 1));
        pages.scroll_by(500.0);
        assert_eq!((seen(&pages), pages.current()), (vec![(0, -476.0), (1, 340.0)], 1));
        pages.scroll_by(100.0);
        assert_eq!((seen(&pages), pages.current()), (vec![(0, -576.0), (1, 240.0)], 2));
        // Between two pages.
        pages.scroll_to(24.0 + 808.0);
        assert_eq!(seen(&pages), [(1, 8.0)]);
        pages.scroll_to(f64::MAX);
        assert_eq!(pages.position(), 24.0 + 500.0 * 816.0 + 8.0 - 600.0);
        assert_eq!((seen(&pages), pages.current()), (vec![(499, -224.0)], 500));
        pages.scroll_to(-9.0);
        assert_eq!((pages.position(), pages.current()), (0.0, 1));
        assert_eq!(Pages::default().seen(), []);
    }

    /// An agent builds the document again.
    #[test]
    fn he_stays_where_he_reads() {
        let mut pages = pages(vec![A4; 10], (648.0, 600.0));
        pages.scroll_to(24.0 + 3.0 * 816.0 + 204.0);
        pages.read(vec![A4; 5]);
        assert_eq!((pages.current(), pages.seen()[0].y), (4, -204.0));
        // As wide as before in half the room: the same part of the page.
        pages.set_room(348.0, 600.0);
        assert_eq!((pages.seen()[0].page, pages.seen()[0].height), (3, 400.0));
        assert_eq!(pages.seen()[0].y, -104.0);
        pages.read(vec![A4; 2]);
        assert_eq!(pages.current(), 2);
        pages.read(Vec::new());
        assert_eq!((pages.seen(), pages.position()), (vec![], 0.0));
    }

    #[test]
    fn a_zoom_keeps_what_is_under_the_pointer() {
        let mut pages = pages(vec![A4; 10], (648.0, 600.0));
        pages.scroll_to(24.0 + 816.0);
        // 150 px right of the middle and 200 px down in the second page.
        pages.zoom_by(3, (474.0, 200.0));
        assert_eq!((pages.zoom(), pages.width(0)), (150, Some(900.0)));
        let seen = pages.seen()[0];
        assert_eq!((seen.page, seen.y), (1, -100.0));
        assert!((seen.x - (474.0 - 675.0)).abs() < 0.01, "{seen:?}");
        pages.scroll_left(1e6);
        assert_eq!(pages.seen()[0].x, 648.0 - 24.0 - 900.0);
        pages.zoom_whole((474.0, 200.0));
        assert_eq!((pages.zoom(), pages.seen()[0].x), (100, 24.0));
        pages.zoom_by(99, (0.0, 0.0));
        assert_eq!(pages.zoom(), 300);
        pages.zoom_by(-99, (0.0, 0.0));
        assert_eq!(pages.zoom(), 50);
    }
}
