//! Paints a [`Scene`].

use std::ops::Range;

use gpui::{
    App, BorderStyle, Bounds, Corners, Pixels, Rgba, TransformationMatrix, Window, fill, outline, point, px, quad,
};

use super::GROUND;
use super::line::{Line, text_align};
use super::scene::{Laid, Marks, Scene};
use crate::ui::animation::{self, Moving};
use crate::ui::guard::masked;
use crate::ui::theme;
use crate::vm::markdown::view::Pos;

impl Scene {
    /// Paints it in `bounds`.
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        masked(bounds, window, |window| {
            let marks = self.selected.iter().zip(&self.found);
            for ((_, y, laid), (selected, found)) in self.blocks.iter().zip(marks) {
                let origin = bounds.origin + point(px(self.x), px(*y));
                #[cfg(feature = "ui-test")]
                self.record(laid, origin, window, cx);
                let marks = Marked {
                    selected: selected.as_ref(),
                    found,
                    gone: self.gone,
                    mark: self.mark,
                };
                paint_block(laid, origin, &marks, window, cx);
            }
        });
    }

    /// The pictures in sight that move, where they are when painted in `bounds`: but for those that are a link, which a
    /// click opens.
    pub fn moving(&self, bounds: Bounds<Pixels>) -> impl Iterator<Item = (Moving, Bounds<Pixels>)> + '_ {
        self.blocks.iter().flat_map(move |(_, y, laid)| {
            let slid = laid.wide.map_or(0.0, |wide| wide.left);
            let origin = bounds.origin + point(px(self.x - slid), px(*y));
            laid.pictures
                .iter()
                .filter(|picture| picture.link.is_none())
                .filter_map(move |picture| {
                    let moving = Moving {
                        file: picture.moving.clone()?,
                        still: picture.image.clone(),
                    };
                    Some((moving, Bounds::new(origin + picture.bounds.origin, picture.bounds.size)))
                })
        })
    }

    /// Where the block `laid`, its links and its pictures are, for the UI harness.
    #[cfg(feature = "ui-test")]
    fn record(&self, laid: &Laid, origin: gpui::Point<Pixels>, window: &Window, cx: &mut App) {
        use crate::ui::test_ids::record;
        let index = self
            .blocks
            .iter()
            .position(|(_, _, other)| std::ptr::eq(&**other, laid));
        let Some(index) = index else { return };
        let at = self.blocks[index].0;
        let place = Bounds::new(origin, gpui::size(px(self.width), px(laid.height)));
        record(cx, window, format!("page.text.block:{at}"), place);
        let moved = |bounds: Bounds<Pixels>| Bounds::new(origin + bounds.origin, bounds.size);
        for picture in &laid.pictures {
            record(
                cx,
                window,
                format!("page.text.picture:{}", picture.alt),
                moved(picture.bounds),
            );
        }
        if let Some((wrong, place)) = &laid.wrong {
            record(cx, window, format!("page.text.wrong:{wrong}"), moved(*place));
        }
        for (range, link) in &self.links[index] {
            let range = range.start as usize..range.end as usize;
            // One that is written in two ways has two pieces.
            let mut before = self.links[..=index].iter().flatten();
            if before
                .find(|(_, other)| other == link)
                .is_some_and(|(first, _)| first.start as usize != range.start)
            {
                continue;
            }
            if let Some(first) = laid.boxes_of(&range).next() {
                record(cx, window, format!("page.text.link:{link}"), moved(first));
            }
        }
    }
}

/// What of a block's text is marked.
struct Marked<'a> {
    selected: Option<&'a Range<usize>>,
    found: &'a Marks,
    /// The place he went to, in this block or not.
    gone: Option<Pos>,
    /// Behind what was found.
    mark: Option<Rgba>,
}

fn paint_block(laid: &Laid, origin: gpui::Point<Pixels>, marked: &Marked<'_>, window: &mut Window, cx: &mut App) {
    paint_boxes(laid, false, origin, window);
    paint_lines(&laid.marks, origin, window, cx);
    let Some(wide) = laid.wide else {
        paint_boxes(laid, true, origin, window);
        return paint_inside(laid, origin, marked, window, cx);
    };
    let seen = Bounds::from_corners(
        point(origin.x + px(wide.from), origin.y),
        point(origin.x + px(wide.to), origin.y + px(laid.height)),
    );
    // What stands before it in a list is not scrolled.
    masked(seen, window, |window| {
        let origin = origin - point(px(wide.left), px(0.0));
        paint_boxes(laid, true, origin, window);
        paint_inside(laid, origin, marked, window, cx);
    });
}

fn paint_boxes(laid: &Laid, inside: bool, origin: gpui::Point<Pixels>, window: &mut Window) {
    for of in laid.boxes.iter().filter(|of| of.inside == inside) {
        let bounds = Bounds::new(origin + of.bounds.origin, of.bounds.size);
        let none = gpui::transparent_black();
        let edge = if of.line.is_some() {
            theme::hairline(window)
        } else {
            px(0.0)
        };
        window.paint_quad(quad(
            bounds,
            px(of.round),
            of.fill.map_or(none, Into::into),
            edge,
            of.line.map_or(none, Into::into),
            BorderStyle::Solid,
        ));
    }
}

fn paint_lines(lines: &[Line], origin: gpui::Point<Pixels>, window: &mut Window, cx: &mut App) {
    for line in lines {
        let at = origin + point(px(line.x), px(line.y));
        let room = Bounds::new(at, gpui::size(px(line.width), px(line.height())));
        let align = text_align(line.align);
        if let Err(err) = line.shaped.paint(at, px(line.row), align, Some(room), window, cx) {
            tracing::debug!("a line of text was not painted: {err:#}");
        }
    }
}

fn paint_inside(laid: &Laid, origin: gpui::Point<Pixels>, marked: &Marked<'_>, window: &mut Window, cx: &mut App) {
    let boxes = |range: &Range<usize>| {
        let moved = laid.boxes_of(range).map(|of| Bounds::new(origin + of.origin, of.size));
        moved.collect::<Vec<_>>()
    };
    let (found, gone) = marked.found;
    if let Some(mark) = marked.mark {
        for bounds in found.iter().flat_map(boxes) {
            window.paint_quad(fill(bounds, mark));
        }
    }
    for bounds in marked.selected.into_iter().flat_map(boxes) {
        window.paint_quad(fill(bounds, theme::INPUT_SELECTION));
    }
    paint_lines(&laid.lines, origin, window, cx);
    paint_lines(&laid.instead, origin, window, cx);
    for bounds in gone.iter().flat_map(boxes) {
        window.paint_quad(outline(bounds, theme::FG_STRONG, BorderStyle::Solid));
    }
    for (bounds, path, color) in &laid.icons {
        let bounds = Bounds::new(origin + bounds.origin, bounds.size);
        let whole = TransformationMatrix::unit();
        if let Err(err) = window.paint_svg(bounds, path.clone(), None, whole, (*color).into(), cx) {
            tracing::debug!("a mark was not painted: {err:#}");
        }
    }
    for picture in &laid.pictures {
        if picture.text.is_some() && marked.selected.is_some_and(|selected| !selected.is_empty()) {
            let bounds = Bounds::new(origin + picture.bounds.origin, picture.bounds.size);
            window.paint_quad(fill(bounds, theme::INPUT_SELECTION));
        }
        if let Some(ground) = picture.ground {
            let ground = Bounds::new(origin + ground.origin, ground.size);
            window.paint_quad(fill(ground, GROUND).corner_radii(px(theme::RADIUS_MAX)));
        }
        let bounds = Bounds::new(origin + picture.bounds.origin, picture.bounds.size);
        let round = Corners::default();
        let image = match &picture.moving {
            Some(file) => {
                let moving = Moving {
                    file: file.clone(),
                    still: picture.image.clone(),
                };
                animation::frame(&moving, window, cx)
            }
            None => picture.image.clone(),
        };
        if let Err(err) = window.paint_image(bounds, bounds, round, image, 0, false) {
            tracing::debug!("a picture was not painted: {err:#}");
        }
        // Of a diagram nobody knows where a word of its text is drawn.
        let in_it = |(from, to): (Pos, Pos)| marked.gone.is_some_and(|gone| (from..=to).contains(&gone));
        if picture.text.is_some_and(in_it) {
            window.paint_quad(outline(bounds, theme::FG_STRONG, BorderStyle::Solid));
        }
    }
}
