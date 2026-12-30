//! What a frame shows of a page, and what is where in it.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Bounds, Pixels, RenderImage, Rgba, SharedString};

use super::line::Line;
use crate::vm::markdown::view::{Hit, Pos};

/// A picture the page wants, as the text names it.
#[derive(Clone, Debug, PartialEq)]
pub enum Named {
    /// As it is written.
    Picture(Arc<str>),
    /// The diagram of this number.
    Diagram(u32),
}

/// A block laid out: everything in it from its top left.
#[derive(Default)]
pub(super) struct Laid {
    pub(super) height: f32,
    pub(super) boxes: Vec<Boxed>,
    /// The text, in its order ([`Laid::boxes_of`]).
    pub(super) lines: Vec<Line>,
    /// What stands for pictures that are not there.
    pub(super) instead: Vec<Line>,
    /// The bullets and numbers before them.
    pub(super) marks: Vec<Line>,
    pub(super) pictures: Vec<Placed>,
    pub(super) icons: Vec<(Bounds<Pixels>, SharedString, Rgba)>,
    /// What is wrong with the diagram it is, and where that is said.
    #[cfg(feature = "ui-test")]
    pub(super) wrong: Option<(String, Bounds<Pixels>)>,
    /// It is wider than its room.
    pub(super) wide: Option<Wide>,
}

impl Laid {
    /// Where the bytes `range` of the block's text are.
    pub(super) fn boxes_of<'a>(&'a self, range: &'a Range<usize>) -> impl Iterator<Item = Bounds<Pixels>> + 'a {
        let first = self.lines.partition_point(|line| line.start + line.len < range.start);
        let lines = self.lines[first..].iter().take_while(|line| line.start <= range.end);
        lines.flat_map(|line| line.boxes(range))
    }
}

/// A filled or outlined box behind the text.
pub(super) struct Boxed {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) fill: Option<Rgba>,
    pub(super) line: Option<Rgba>,
    pub(super) round: f32,
    /// It moves with what is scrolled to the side.
    pub(super) inside: bool,
}

pub(super) struct Placed {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) image: Arc<RenderImage>,
    pub(super) moving: Option<Arc<[u8]>>,
    pub(super) ground: Option<Bounds<Pixels>>,
    pub(super) link: Option<u32>,
    /// The ends of the text it is drawn from.
    pub(super) text: Option<(Pos, Pos)>,
    #[cfg(feature = "ui-test")]
    pub(super) alt: Arc<str>,
}

/// Code or a table that is scrolled to the side.
#[derive(Clone, Copy)]
pub(super) struct Wide {
    /// The first block of it.
    pub(super) first: usize,
    /// What of the page it is seen through, from the block's left.
    pub(super) from: f32,
    pub(super) to: f32,
    /// How far it can be scrolled, and is.
    pub(super) most: f32,
    pub(super) left: f32,
}

/// The blocks in sight, laid out.
#[derive(Default)]
pub struct Scene {
    pub(super) blocks: Vec<(usize, f32, Rc<Laid>)>,
    /// Where the text begins from the left of the page.
    pub(super) x: f32,
    /// The links of each block's text.
    pub(super) links: Vec<Vec<(std::ops::Range<u32>, u32)>>,
    /// What of the text of each block is selected.
    pub(super) selected: Vec<Option<std::ops::Range<usize>>>,
    /// What of it reads as what is looked for, and what of that he went to; what stands behind it.
    pub(super) found: Vec<Marks>,
    /// The place he went to, in sight or not.
    pub(super) gone: Option<Pos>,
    pub(super) mark: Option<Rgba>,
    /// The pictures in sight, with how wide each is drawn once that is known.
    pub wanted: Vec<(Named, Option<f32>)>,
    /// How wide the text is.
    pub width: f32,
    pub(super) ready: usize,
}

/// The bytes of a block that were found, and those he went to.
pub(super) type Marks = (Vec<std::ops::Range<usize>>, Option<std::ops::Range<usize>>);

/// What is under a point.
#[derive(Clone, Debug, PartialEq)]
pub struct Under {
    /// The place in the text nearest to it.
    pub pos: Pos,
    /// The link it is on, by its place in the page.
    pub link: Option<u32>,
    /// The ends of the text of the diagram it is on.
    pub diagram: Option<(Pos, Pos)>,
}

impl Scene {
    /// What is at `x`, `y` from the page's top left; `None` without any text.
    pub fn under(&self, x: f32, y: f32) -> Option<Under> {
        let x = x - self.x;
        if let Some((from, to, below)) = self.diagram(x, y) {
            return Some(Under {
                pos: if below { to } else { from },
                link: None,
                diagram: Some((from, to)),
            });
        }
        let below = self.blocks.partition_point(|(_, top, _)| *top <= y);
        let at = below.saturating_sub(1);
        // One without text, as a line, has no place: the next one with some.
        let texts = |(_, _, laid): &&(usize, f32, Rc<Laid>)| !laid.lines.is_empty();
        let near = self.blocks.get(at).filter(texts);
        let (block, top, laid) = near
            .or_else(|| self.blocks[at.min(self.blocks.len())..].iter().find(texts))
            .or_else(|| self.blocks.iter().rev().find(texts))?;
        let y = y - top;
        if let Some(picture) = self.picture(x, y + top)
            && picture.link.is_some()
        {
            let pos = Pos { block: *block, byte: 0 };
            return Some(Under {
                pos,
                link: picture.link,
                diagram: None,
            });
        }
        let slid = laid.wide.map_or(0.0, |wide| wide.left);
        let far = |line: &&Line| {
            let (down, across) = (line.y - y, line.x - slid - x);
            let down = down.max(-down - line.height()).max(0.0);
            let across = across.max(-across - line.width).max(0.0);
            (down, across)
        };
        let line = laid
            .lines
            .iter()
            .min_by(|a, b| far(a).partial_cmp(&far(b)).unwrap_or(std::cmp::Ordering::Equal))?;
        let (byte, on) = line.byte_at(x + slid, y);
        let index = self.blocks.iter().position(|(other, ..)| other == block)?;
        let on_link = |(range, _): &&(std::ops::Range<u32>, u32)| {
            let range = range.start as usize..range.end as usize;
            let inside = |of: &Bounds<Pixels>| {
                let (left, right) = (f32::from(of.left()), f32::from(of.right()));
                (left..right).contains(&(x + slid)) && (f32::from(of.top())..f32::from(of.bottom())).contains(&y)
            };
            line.boxes(&range).iter().any(inside)
        };
        let link = self.links[index]
            .iter()
            .find(on_link)
            .filter(|_| on)
            .map(|(_, link)| *link);
        Some(Under {
            pos: Pos { block: *block, byte },
            link,
            diagram: None,
        })
    }

    /// The ends of the text of the diagram beside `y`, and whether that is in its lower half.
    fn diagram(&self, x: f32, y: f32) -> Option<(Pos, Pos, bool)> {
        if !(0.0..self.width).contains(&x) {
            return None;
        }
        self.blocks.iter().find_map(|(_, top, laid)| {
            let bounds = laid.pictures.iter().find_map(|of| Some((of.bounds, of.text?)));
            let (bounds, (from, to)) = bounds?;
            let y = y - top - f32::from(bounds.top());
            let high = f32::from(bounds.size.height);
            (0.0..high).contains(&y).then_some((from, to, y > high / 2.0))
        })
    }

    /// The picture at `x` from the text's left, `y` from the page's top.
    fn picture(&self, x: f32, y: f32) -> Option<&Placed> {
        self.blocks.iter().find_map(|(_, top, laid)| {
            let slid = laid.wide.map_or(0.0, |wide| wide.left);
            let at = gpui::point(gpui::px(x + slid), gpui::px(y - top));
            laid.pictures.iter().find(|picture| picture.bounds.contains(&at))
        })
    }

    /// The code or table at `y` that is wider than its room: its first block and how far it can be scrolled.
    pub fn wide(&self, y: f32) -> Option<(usize, f32)> {
        let at = self.blocks.partition_point(|(_, top, _)| *top <= y).checked_sub(1)?;
        let wide = self.blocks[at].2.wide?;
        Some((wide.first, wide.most))
    }

    /// How the code or table with `hit` is to be scrolled for that to be in sight: its first block, by how much, and the most it
    /// can be; `None` when it is.
    pub(super) fn aside(&self, (pos, end): Hit) -> Option<(usize, f32, f32)> {
        let (_, _, laid) = self.blocks.iter().find(|(at, ..)| *at == pos.block)?;
        let wide = laid.wide?;
        let range = pos.byte..end;
        let place = laid.boxes_of(&range).next()?;
        let (from, to) = (
            f32::from(place.left()) - wide.left,
            f32::from(place.right()) - wide.left,
        );
        let middle = (wide.from + wide.to) / 2.0;
        (from < wide.from || to > wide.to).then_some((wide.first, from - middle, wide.most))
    }

    /// All of them in sight.
    pub fn all_wide(&self) -> Vec<(usize, f32)> {
        let mut all: Vec<(usize, f32)> = Vec::new();
        for wide in self.blocks.iter().filter_map(|(_, _, laid)| laid.wide) {
            if all.last().is_none_or(|(first, _)| *first != wide.first) {
                all.push((wide.first, wide.most));
            }
        }
        all
    }
}
