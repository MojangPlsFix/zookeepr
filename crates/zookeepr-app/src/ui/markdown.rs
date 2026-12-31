//! Draws a Markdown page ([`crate::vm::markdown`]): what is in sight is laid out in the frame that paints it ([`Drawing`]),
//! and that layout says what is under the pointer until the next one ([`Scene`]). It knows nothing of files: pictures are
//! what it is given, and a link is what is written in the text.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{RenderImage, Window};

use crate::ui::theme::{self, Color};
use crate::vm::markdown::view::{Room, View};
use crate::vm::markdown::{Page, Picture};
use crate::vm::syntax::Ink;

mod block;
mod diagram;
mod line;
mod paint;
mod rows;
mod scene;

pub use line::Places;
pub use scene::{Named, Scene, Under};

/// Lengths of a page at 100 % (`ui-spec [metrics.markdown]`), all of which go along with the size of the text.
pub mod look {
    /// The text and its line.
    pub const TEXT: f32 = 13.0;
    pub const LINE: f32 = 20.0;
    /// Headings, from the first level to the sixth.
    pub const HEADINGS: [f32; 6] = [18.0, 16.0, 14.0, 13.0, 13.0, 13.0];
    /// A line of text is no longer than that.
    pub const WIDTH: f32 = 680.0;
    /// Beside the text, above it and below the last block.
    pub const MARGIN: f32 = 24.0;
    pub const TOP: f32 = 24.0;
    pub const BOTTOM: f32 = 48.0;
    /// Between two blocks, and between two items of a list without empty lines.
    pub const GAP: f32 = 12.0;
    pub const GAP_TIGHT: f32 = 4.0;
    /// Above a heading, and below it.
    pub const GAP_HEADING: f32 = 24.0;
    pub const GAP_BELOW: f32 = 8.0;
    /// What the text of an item and of a quote is moved to the right, and the line beside a quote.
    pub const ITEM: f32 = 20.0;
    pub const QUOTE: f32 = 16.0;
    pub const BAR: f32 = 2.0;
    /// Around the code, the text of a cell, and a picture on a ground.
    pub const CODE: f32 = 12.0;
    pub const CELL_X: f32 = 12.0;
    pub const CELL_Y: f32 = 4.0;
    pub const GROUND: f32 = 16.0;
    /// Between two pictures, and the box of a task.
    pub const PICTURE_GAP: f32 = 8.0;
    pub const TASK: f32 = 12.0;
    /// The dot of an item.
    pub const BULLET: f32 = 5.0;
    /// A diagram wider than the text is made smaller down to this part of its size, and scrolled to the side from there.
    pub const DIAGRAM: f32 = 0.75;
}

/// Behind a picture whose dark lines would be lost on the page.
pub const GROUND: Color = theme::FG_STRONG;

/// The sizes a page is drawn in: the terminal's, whose zoom it follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub scale: f32,
    /// The code: its size, the advance of a character and the height of a line.
    pub code: f32,
    pub advance: f32,
    pub code_line: f32,
}

/// What there is of a picture.
#[derive(Clone, Debug)]
pub enum Shown {
    /// It is on its way.
    Waiting,
    /// There is none: its text stands for it.
    Missing,
    Ready {
        image: Arc<RenderImage>,
        /// Its own size, whatever it was scaled to.
        size: (f32, f32),
        /// It is to stand on [`GROUND`].
        ground: bool,
        /// Its file, when it moves ([`crate::ui::animation`]).
        moving: Option<Arc<[u8]>>,
    },
}

/// What a page is drawn with.
pub struct Look<'a> {
    pub sizes: Sizes,
    pub picture: &'a dyn Fn(&Picture) -> Shown,
    /// The drawing of the diagram of this number, and what is wrong with its text as it is now.
    pub diagram: &'a dyn Fn(u32) -> (Shown, Option<String>),
    pub ink: fn(Ink) -> Color,
    /// Behind what is looked for.
    pub found: Color,
    /// The link under the pointer.
    pub hovered: Option<u32>,
}

/// What is kept from one frame to the next.
#[derive(Clone, Default)]
pub struct Drawing {
    /// The widths of the columns of the tables that were in sight, of this page at this width.
    tables: HashMap<u32, Rc<[f32]>>,
    of: Option<(Arc<Page>, Room)>,
    /// How many pictures were there: the room of one says how wide its column is.
    ready: usize,
}

impl Drawing {
    /// Lays out what `view` shows in `width` × `height` px.
    pub fn lay_out(&mut self, view: &mut View, (width, height): (f32, f32), look: &Look<'_>, window: &Window) -> Scene {
        let room = Room {
            width,
            height,
            text: look.sizes.code,
        };
        let page = Arc::clone(view.page());
        let same = |(before, at): &(Arc<Page>, Room)| {
            Arc::ptr_eq(before, &page) && (at.width, at.text) == (room.width, room.text)
        };
        if !self.of.as_ref().is_some_and(same) {
            self.tables.clear();
            self.of = Some((Arc::clone(&page), room));
        }
        let mut shaper = block::Shaper::new(&page, view, room, look, &mut self.tables, window);
        let seen = view.lay_out(room, &mut shaper);
        let mut scene = shaper.scene(view, seen);
        // What was found in wide code is scrolled to, to the side too.
        if let Some(hit) = view.take_aside()
            && let Some((first, delta, most)) = scene.aside(hit)
        {
            view.scroll_left(first, delta, most);
            let mut shaper = block::Shaper::new(&page, view, room, look, &mut self.tables, window);
            let seen = view.lay_out(room, &mut shaper);
            scene = shaper.scene(view, seen);
        }
        if scene.ready != self.ready {
            self.tables.clear();
            self.ready = scene.ready;
        }
        scene
    }
}

#[cfg(test)]
mod tests {
    use super::look;

    #[test]
    fn the_lengths_are_those_of_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("TOML");
        let table = spec["metrics"]["markdown"].as_table().expect("a table");
        let number = |value: &toml::Value| {
            let whole = value.as_integer().map(|n| n as f64);
            whole.or(value.as_float()).expect("a number") as f32
        };
        let lengths = [
            ("text", look::TEXT),
            ("line", look::LINE),
            ("width", look::WIDTH),
            ("margin", look::MARGIN),
            ("top", look::TOP),
            ("bottom", look::BOTTOM),
            ("gap", look::GAP),
            ("gap_tight", look::GAP_TIGHT),
            ("gap_heading", look::GAP_HEADING),
            ("gap_below", look::GAP_BELOW),
            ("item", look::ITEM),
            ("quote", look::QUOTE),
            ("bar", look::BAR),
            ("code", look::CODE),
            ("cell_x", look::CELL_X),
            ("cell_y", look::CELL_Y),
            ("ground", look::GROUND),
            ("picture_gap", look::PICTURE_GAP),
            ("task", look::TASK),
            ("bullet", look::BULLET),
            ("diagram", look::DIAGRAM),
        ];
        for (name, length) in lengths {
            assert_eq!(number(&table[name]), length, "{name}");
        }
        let headings: Vec<f32> = table["headings"]
            .as_array()
            .expect("headings")
            .iter()
            .map(number)
            .collect();
        assert_eq!(headings, look::HEADINGS);
        assert_eq!(table.len(), lengths.len() + 1);
    }
}
