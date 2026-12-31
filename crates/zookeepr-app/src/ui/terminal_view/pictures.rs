//! The pictures of a frame: which the view needs and how large, and where they are drawn.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Bounds, Context, Entity, Subscription, point, px, size};
use zookeepr_vt::render::Frame;

use super::{Cells, TerminalView};
use crate::ui::pictures::{Drawn, PictureStore};
use crate::vm::pictures::{Place, Want, place};

/// Where a view's pictures come from.
pub struct Source {
    store: Entity<PictureStore>,
    env: usize,
    /// The terminal's id, once it has one.
    terminal: Rc<RefCell<String>>,
    /// The last frame had pictures, and how many of them were there to draw.
    shown: bool,
    drawn: usize,
    _made: Subscription,
}

impl TerminalView {
    /// Terminal `terminal` (its tab's id, as it is then) of environment `env` shows its pictures from `store`.
    pub fn set_pictures(
        &mut self,
        store: Entity<PictureStore>,
        env: usize,
        terminal: Rc<RefCell<String>>,
        cx: &mut Context<Self>,
    ) {
        let made = cx.observe(&store, |this, _, cx| {
            if this.visible && this.pictures.as_ref().is_some_and(|source| source.shown) {
                cx.notify();
            }
        });
        self.pictures = Some(Source {
            store,
            env,
            terminal,
            shown: false,
            drawn: 0,
            _made: made,
        });
    }

    /// How many pictures the last paint drew.
    pub fn pictures_drawn(&self) -> usize {
        self.pictures.as_ref().map_or(0, |source| source.drawn)
    }

    /// The pictures of `frame` that are there, from low to high. What is still on its way stays empty.
    pub(super) fn drawn(&mut self, frame: &Frame, cells: &Cells, scale: f32, cx: &mut Context<Self>) -> Vec<Drawn> {
        let grid = self.shown_grid();
        let Some(source) = &mut self.pictures else {
            return Vec::new();
        };
        source.shown = !frame.pictures.is_empty();
        source.drawn = 0;
        if !source.shown && source.store.read(cx).pixel_bytes() == 0 {
            return Vec::new();
        }
        let cell = (cells.metrics.advance, cells.metrics.height);
        let places: Vec<(usize, Place)> = (frame.pictures.iter().enumerate())
            .filter_map(|(n, picture)| Some((n, place(picture, cell, grid)?)))
            .collect();
        let wants = places.iter().map(|(n, place)| {
            let picture = &frame.pictures[*n];
            Want {
                key: picture.key,
                size: place.size,
                spot: (picture.area.map(f32::to_bits), picture.z),
            }
        });
        let terminal = source.terminal.borrow().clone();
        let images = source
            .store
            .update(cx, |store, cx| store.paint(source.env, &terminal, wants, cx));
        let at = |x: f32, y: f32| self.origin + point(px(x / scale), px(y / scale));
        let drawn = |((n, place), image): (&(usize, Place), Option<_>)| {
            let [left, top, right, bottom] = place.shows.map(|edge| edge as f32);
            let [x, y, width, height] = place.whole;
            Some(Drawn {
                image: image?,
                shows: Bounds::from_corners(at(left, top), at(right, bottom)),
                whole: Bounds::new(at(x, y), size(px(width / scale), px(height / scale))),
                z: frame.pictures[*n].z,
            })
        };
        let drawn: Vec<Drawn> = places.iter().zip(images).filter_map(drawn).collect();
        source.drawn = drawn.len();
        drawn
    }
}
