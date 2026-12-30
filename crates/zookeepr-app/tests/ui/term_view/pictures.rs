//! Pictures of programs in a terminal view (AC-TERM-23 to AC-TERM-25): the stamps a core sends are fed as output, and a
//! map stands for the core that has the pictures.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AppContext as _, Entity};
use zookeepr_app::ui::pictures::{Ask, PictureStore};
use zookeepr_app::ui::{motion, theme};
use zookeepr_app::vm::keymap::Keymap;
use zookeepr_app::vm::metrics::{TerminalFont, ZoomStep};
use zookeepr_app::vm::pictures::REST_AFTER;
use zookeepr_app::vm::scroll_step::ScrollStep;
use zookeepr_proto::base64;
use zookeepr_proto::picture::{self, CELL_PARTS, PictureFormat, PictureKey, PicturePart, Place, Stamp};

use super::scrolling::finger;
use super::{SMALL, Term, cells, is, rgb};
use crate::harness::{Spec, case, render::Shot, spec::Rgb};

const RED: Rgb = Rgb([255, 0, 0]);
const GREEN: Rgb = Rgb([0, 255, 0]);
const BLUE: Rgb = Rgb([0, 0, 255]);
/// Width, height, and red, green and blue of each pixel.
type Pixels = (u32, u32, Vec<u8>);

const WHITE: Rgb = Rgb([255, 255, 255]);

struct Rig {
    t: Term,
    store: Entity<PictureStore>,
    asks: Rc<RefCell<Vec<Ask>>>,
    core: HashMap<PictureKey, Pixels>,
}

/// Red and green over blue and white, `width` × `height` pixels.
fn quarters(width: u32, height: u32) -> Pixels {
    let of = |x: u32, y: u32| match (x < width / 2, y < height / 2) {
        (true, true) => RED,
        (false, true) => GREEN,
        (true, false) => BLUE,
        (false, false) => WHITE,
    };
    let pixels = (0..height).flat_map(|y| (0..width).flat_map(move |x| of(x, y).0));
    (width, height, pixels.collect())
}

fn key(n: u8) -> PictureKey {
    PictureKey([n; 16])
}

impl Rig {
    fn open(scale: f32, pictures: &[(u8, Pixels)]) -> Rig {
        let mut t = Term::open(scale, SMALL, Keymap::defaults(), false);
        let asks = Rc::<RefCell<Vec<Ask>>>::default();
        let view = t.view.clone();
        let store = t.driver.cx.update(|cx| {
            let store = cx.new(|_| PictureStore::default());
            let heard = Rc::clone(&asks);
            cx.subscribe(&store, move |_, ask: &Ask, _| heard.borrow_mut().push(ask.clone()))
                .detach();
            let tab = Rc::new(RefCell::new("t_00000001".to_owned()));
            view.update(cx, |v, cx| v.set_pictures(store.clone(), 0, tab, cx));
            store
        });
        t.feed("\x1b[?25l");
        let core = pictures.iter().map(|(n, picture)| (key(*n), picture.clone())).collect();
        Rig { t, store, asks, core }
    }

    /// Paints and answers what is asked until nothing is; how many asks there were.
    fn settle(&mut self) -> usize {
        let mut asked = 0;
        loop {
            self.t.driver.capture();
            self.t.driver.cx.run_until_parked();
            let asks = std::mem::take(&mut *self.asks.borrow_mut());
            if asks.is_empty() {
                return asked;
            }
            asked += asks.len();
            for ask in asks {
                let part = self.core.get(&ask.key).map(|(width, height, data)| {
                    let rest = &data[ask.from as usize..];
                    PicturePart {
                        format: PictureFormat::Rgb,
                        width: *width,
                        height: *height,
                        size: data.len() as u32,
                        data: base64::encode(&rest[..rest.len().min(100_000)]),
                    }
                });
                let store = self.store.clone();
                self.t.driver.cx.update(|cx| {
                    store.update(cx, |store, cx| store.arrived(ask.env, ask.key, part.as_ref(), cx));
                });
                self.t.driver.cx.run_until_parked();
            }
        }
    }

    /// Picture `n` as stamp `id`, whole, on `cols` × `rows` cells.
    fn stamp(&self, n: u8, id: u32, cols: u32, rows: u32) -> Vec<u8> {
        let (width, height) = self
            .core
            .get(&key(n))
            .map_or((4, 4), |(width, height, _)| (*width, *height));
        let stamp = Stamp {
            key: key(n),
            width,
            height,
            source: [0, 0, width, height],
            size: [cols * CELL_PARTS, rows * CELL_PARTS],
            offset: [0, 0],
            rows,
        };
        picture::store(id, &stamp.pixels())
    }

    /// Picture `n` at cell (`col`, `row`) of `cols` × `rows` cells.
    fn show(&mut self, n: u8, id: u32, (col, row): (u32, u32), (cols, rows): (u32, u32), z: i32) {
        let mut bytes = self.stamp(n, id, cols, rows);
        bytes.extend(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
        let place = Place::Cursor { z, crop: None };
        bytes.extend(picture::place(id, 1, cols, rows, place));
        self.t.feed_to(0, &bytes);
    }

    /// The middle pixel of cells `(col, row)` … exclusive `(col + cols, row + rows)` is `want`.
    #[track_caller]
    fn middle(&mut self, shot: &Shot, (col, row): (usize, usize), (cols, rows): (usize, usize), want: Rgb) {
        let (x0, y0, x1, _) = cells(&mut self.t, shot, (col, col + cols), row);
        let (_, _, _, y1) = cells(&mut self.t, shot, (col, col + cols), row + rows - 1);
        let (x, y) = ((x0 + x1) / 2, (y0 + y1) / 2);
        assert!(
            is(shot, x, y, want),
            "@{}: ({x}, {y}) is {:?}, not {want:?}",
            shot.scale,
            shot.pixel(x, y)
        );
    }
}

/// AC-TERM-23: a picture fills its cells and no pixel beside them at every scale and after a zoom, is asked for once, and
/// costs a repaint nothing.
#[test]
fn ac_term_23_a_picture_fills_its_cells() {
    case(
        "ac_term_23_a_picture_fills_its_cells",
        Some("AC-TERM-23"),
        "term-view",
        "probe",
        || {
            for &scale in &Spec::get().a11y.scales {
                let mut rig = Rig::open(scale, &[(1, quarters(400, 400))]);
                rig.show(1, 9, (4, 2), (10, 4), 0);
                rig.t.feed("\x1b[3;4H|\x1b[3;15H|");
                // Before it is there its place is empty.
                let shot = rig.t.driver.capture();
                assert_eq!(rig.settle(), 5, "480 kB in parts");
                for zoom in [ZoomStep::DEFAULT, ZoomStep::new(3)] {
                    let view = rig.t.view.clone();
                    rig.t
                        .driver
                        .cx
                        .update(|cx| view.update(cx, |v, cx| v.set_font(TerminalFont::DEFAULT, zoom, cx)));
                    assert_eq!(rig.settle(), 0, "it is asked for once");
                    let after = rig.t.driver.capture();
                    if !shot.backend.has_pixels() {
                        continue;
                    }
                    if zoom == ZoomStep::DEFAULT {
                        rig.middle(&shot, (4, 2), (5, 2), rgb(theme::BG));
                    }
                    for (at, want) in [((4, 2), RED), ((9, 2), GREEN), ((4, 4), BLUE), ((9, 4), WHITE)] {
                        rig.middle(&after, at, (5, 2), want);
                    }
                    let (x0, y0, x1, _) = cells(&mut rig.t, &after, (4, 14), 2);
                    let (_, _, _, y1) = cells(&mut rig.t, &after, (4, 14), 5);
                    for (x, y, want) in [
                        (x0, y0, RED),
                        (x1 - 1, y0, GREEN),
                        (x0, y1 - 1, BLUE),
                        (x1 - 1, y1 - 1, WHITE),
                        (x0 - 1, y1 - 1, rgb(theme::BG)),
                        (x1, y1 - 1, rgb(theme::BG)),
                        (x0, y0 - 1, rgb(theme::BG)),
                        (x0, y1, rgb(theme::BG)),
                    ] {
                        assert!(
                            is(&after, x, y, want),
                            "@{scale}: ({x}, {y}) is {:?}",
                            after.pixel(x, y)
                        );
                    }
                }
                let store = rig.store.clone();
                let bytes = rig.t.driver.cx.update(|cx| store.read(cx).pixel_bytes());
                assert!(bytes <= 402 * 402 * 4, "{bytes} bytes: one size at a time");
                rig.t.feed("\x1b[1;1Hmore");
                assert_eq!(rig.settle(), 0);
                // Off the screen its pixels go after a while.
                rig.t.feed("\x1b[2J");
                rig.settle();
                assert_eq!(rig.t.driver.cx.update(|cx| store.read(cx).pixel_bytes()), bytes);
                rig.t.driver.advance(REST_AFTER);
                assert_eq!(rig.t.driver.cx.update(|cx| store.read(cx).pixel_bytes()), 0);
            }
        },
    );
}

/// AC-TERM-24: pictures go below or above the text and its colours by their z; the selection shows under a picture's text.
#[test]
fn ac_term_24_pictures_and_text_have_an_order() {
    case(
        "ac_term_24_pictures_and_text_have_an_order",
        Some("AC-TERM-24"),
        "term-view",
        "probe",
        || {
            let mut rig = Rig::open(1.0, &[(1, (1, 1, vec![255, 0, 0]))]);
            // A block of text colour over a background colour, and beside it the background alone.
            let text = "\x1b[38;2;0;255;0;48;2;0;0;255m\u{2588}\u{2588}  \x1b[0m";
            for (row, z) in [(0, 1), (1, -1), (2, i32::MIN)] {
                rig.show(1, 10 + row, (0, row), (6, 1), z);
                rig.t.feed(&format!("\x1b[{};1H{text}", row + 1));
            }
            rig.settle();
            let shot = rig.t.driver.capture();
            if !shot.backend.has_pixels() {
                // not-a-skip: what a backend without pixels can show was checked, that all of it was painted
                return;
            }
            for (row, [glyph, colour, empty]) in [[RED, RED, RED], [GREEN, RED, RED], [GREEN, BLUE, RED]]
                .into_iter()
                .enumerate()
            {
                rig.middle(&shot, (0, row), (1, 1), glyph);
                rig.middle(&shot, (3, row), (1, 1), colour);
                rig.middle(&shot, (5, row), (1, 1), empty);
            }
        },
    );
}

/// AC-TERM-25: nothing of a picture leaves the grid, scrolled or not, and one in the text goes with the text.
#[test]
fn ac_term_25_pictures_stay_in_the_grid_and_scroll() {
    case(
        "ac_term_25_pictures_stay_in_the_grid_and_scroll",
        Some("AC-TERM-25"),
        "term-view",
        "probe",
        || {
            let mut rig = Rig::open(1.5, &[(1, quarters(20, 20)), (2, (1, 1, vec![0, 255, 0]))]);
            let view = rig.t.view.clone();
            let grid = |rig: &mut Rig| rig.t.driver.cx.update(|cx| view.read(cx).grid());
            let (cols, rows) = grid(&mut rig);
            let (cols, rows) = (u32::from(cols), u32::from(rows));
            rig.show(1, 9, (cols - 2, rows - 2), (40, 40), 0);
            rig.settle();
            let shot = rig.t.driver.capture();
            let bg = rgb(theme::BG);
            if shot.backend.has_pixels() {
                let (x0, y0, x1, y1) = cells(&mut rig.t, &shot, (cols as usize - 2, cols as usize), rows as usize - 1);
                assert!(is(&shot, x0, y0, RED) && is(&shot, x1 - 1, y1 - 1, RED));
                assert!(is(&shot, x1 + 1, y0, bg) && is(&shot, x0, y1 + 1, bg));
            }

            // One in the text at the top: two of its rows scroll out, and come back with the wheel.
            let mut rig = Rig::open(1.0, &[(1, quarters(20, 20)), (2, (1, 1, vec![0, 255, 0]))]);
            let mut bytes = rig.stamp(1, 7, 4, 4);
            bytes.extend(picture::place(7, 1, 4, 4, Place::Text));
            let marks = ['\u{305}', '\u{30d}', '\u{30e}', '\u{310}'];
            for row in marks {
                let cells: String = marks.iter().map(|col| format!("\u{10EEEE}{row}{col}")).collect();
                bytes.extend(format!("\x1b[38;5;7m{cells}\x1b[0m\r\n").as_bytes());
            }
            bytes.extend("\r\n".repeat(rows as usize - 3).as_bytes());
            rig.t.feed_to(0, &bytes);
            rig.settle();
            let shot = rig.t.driver.capture();
            assert_eq!(
                rig.t.driver.cx.update(|cx| view_text(&rig.t.view, cx)),
                "",
                "no marks are text"
            );
            if !shot.backend.has_pixels() {
                // not-a-skip: what a backend without pixels can show was checked, that all of it was painted
                return;
            }
            // Its shape is kept, in the middle of its cells: as wide as the cells, half as high.
            rig.middle(&shot, (0, 0), (2, 1), BLUE);
            rig.middle(&shot, (2, 0), (2, 1), WHITE);
            rig.middle(&shot, (0, 2), (2, 1), bg);
            rig.t.wheel(9.0);
            let shot = rig.t.driver.capture();
            rig.middle(&shot, (0, 1), (2, 1), RED);
            rig.middle(&shot, (2, 1), (2, 1), GREEN);
            rig.middle(&shot, (0, 2), (2, 1), BLUE);
        },
    );
}

fn view_text(view: &Entity<zookeepr_app::ui::terminal_view::TerminalView>, cx: &gpui::App) -> String {
    view.read(cx).text(99).expect("text").trim().to_owned()
}

/// AC-TERM-31: a picture goes on in the row that the bottom edge cuts, whether the text places it or the cursor did.
#[test]
fn ac_term_31_a_picture_goes_on_in_the_cut_row() {
    begins_in_the_cut_row(Place::Text);
    begins_in_the_cut_row(Place::Cursor { z: 0, crop: None });
}

fn begins_in_the_cut_row(place: Place) {
    let in_text = matches!(place, Place::Text);
    // The text has a row of it above the cut one as well.
    let whole = usize::from(in_text);
    let green: Pixels = (32, 68, GREEN.0.repeat(32 * 68));
    let mut rig = Rig::open(1.0, &[(1, green)]);
    let rows = rig.t.update(|v, _| usize::from(v.grid().1));
    let mut bytes = rig.stamp(1, 7, 4, 4);
    if in_text {
        bytes.extend(picture::place(7, 1, 4, 4, place));
    }
    bytes.extend("\r\n".repeat(rows - whole).as_bytes());
    if !in_text {
        bytes.extend(picture::place(7, 1, 4, 4, place));
    }
    let marks = ['\u{305}', '\u{30d}', '\u{30e}', '\u{310}'];
    for row in marks {
        let cells: String = marks.iter().map(|col| format!("\u{10EEEE}{row}{col}")).collect();
        let cells = if in_text { &*cells } else { "" };
        bytes.extend(format!("\x1b[38;5;7m{cells}\x1b[0m\r\n").as_bytes());
    }
    bytes.extend("\r\n".repeat(rows).as_bytes());
    rig.t.feed_to(0, &bytes);
    rig.t.driver.cx.update(|cx| motion::set_test_slides(cx, true));
    rig.t.update(|v, cx| v.scroll_step(ScrollStep::Top, cx));
    finger(&mut rig.t, -12.0);
    rig.settle();
    let shot = rig.t.driver.capture();
    if shot.backend.has_pixels() {
        let (x0, y0, _, _) = cells(&mut rig.t, &shot, (1, 3), rows - whole);
        let (_, y1, _, _) = cells(&mut rig.t, &shot, (1, 3), rows);
        for y in y0 + 1..y1 + 11 {
            assert!(is(&shot, x0, y, GREEN), "{y} is {:?}", shot.pixel(x0, y));
        }
    }
}
