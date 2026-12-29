//! Paints a [`Scene`].

use std::ops::Range;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Pixels, TransformationMatrix, Window, fill, point, px, quad,
};

use super::GROUND;
use super::line::{Line, text_align};
use super::scene::{Laid, Scene};
use crate::ui::animation::{self, Moving};
use crate::ui::theme;

impl Scene {
    /// Paints it in `bounds`.
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for ((_, y, laid), selected) in self.blocks.iter().zip(&self.selected) {
                let origin = bounds.origin + point(px(self.x), px(*y));
                #[cfg(feature = "ui-test")]
                self.record(laid, origin, window, cx);
                paint_block(laid, origin, selected.clone(), window, cx);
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
            if let Some(first) = laid.lines.iter().find_map(|line| line.boxes(&range).first().copied()) {
                record(cx, window, format!("page.text.link:{link}"), moved(first));
            }
        }
    }
}

fn paint_block(
    laid: &Laid,
    origin: gpui::Point<Pixels>,
    selected: Option<Range<usize>>,
    window: &mut Window,
    cx: &mut App,
) {
    paint_boxes(laid, false, origin, window);
    paint_lines(&laid.marks, origin, window, cx);
    let Some(wide) = laid.wide else {
        paint_boxes(laid, true, origin, window);
        return paint_inside(laid, origin, selected, window, cx);
    };
    let seen = Bounds::from_corners(
        point(origin.x + px(wide.from), origin.y),
        point(origin.x + px(wide.to), origin.y + px(laid.height)),
    );
    // What stands before it in a list is not scrolled.
    window.with_content_mask(Some(ContentMask { bounds: seen }), |window| {
        let origin = origin - point(px(wide.left), px(0.0));
        paint_boxes(laid, true, origin, window);
        paint_inside(laid, origin, selected, window, cx);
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

fn paint_inside(
    laid: &Laid,
    origin: gpui::Point<Pixels>,
    selected: Option<Range<usize>>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(selected) = &selected {
        for bounds in laid.lines.iter().flat_map(|line| line.boxes(selected)) {
            let bounds = Bounds::new(origin + bounds.origin, bounds.size);
            window.paint_quad(fill(bounds, theme::INPUT_SELECTION));
        }
    }
    paint_lines(&laid.lines, origin, window, cx);
    for (bounds, path, color) in &laid.icons {
        let bounds = Bounds::new(origin + bounds.origin, bounds.size);
        let whole = TransformationMatrix::unit();
        if let Err(err) = window.paint_svg(bounds, path.clone(), None, whole, (*color).into(), cx) {
            tracing::debug!("a mark was not painted: {err:#}");
        }
    }
    for picture in &laid.pictures {
        if picture.text.is_some() && selected.as_ref().is_some_and(|selected| !selected.is_empty()) {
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
    }
}
