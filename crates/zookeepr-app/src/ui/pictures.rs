//! The pictures of the terminals as GPUI draws them: [`crate::vm::pictures`] with its work done. The root asks the cores
//! ([`Ask`]), a background thread makes the pixels, and what is let go of leaves GPUI's textures too.

use std::sync::Arc;

use gpui::{Bounds, Context, EventEmitter, Pixels, RenderImage, Task};
use image::{Frame, RgbaImage};
use zookeepr_proto::picture::{PictureKey, PicturePart};

use crate::ui::guard::aside;
pub use crate::vm::pictures::Ask;
use crate::vm::pictures::{Pictures, REST_AFTER, Size, Want, decode, framed};

/// A picture in a frame of the grid, in window coordinates.
pub struct Drawn {
    pub image: Arc<RenderImage>,
    /// What of it shows.
    pub shows: Bounds<Pixels>,
    /// Where all of its image would stand.
    pub whole: Bounds<Pixels>,
    /// As [`zookeepr_vt::render::Picture::z`].
    pub z: i32,
}

/// One for all terminals; views that show a picture observe it.
#[derive(Default)]
pub struct PictureStore {
    pictures: Pictures<Arc<RenderImage>>,
    making: Option<Task<()>>,
    /// Runs while pixels are kept that no paint needs.
    rest: Option<Task<()>>,
}

impl EventEmitter<Ask> for PictureStore {}

impl PictureStore {
    /// The pictures a paint of `terminal` in environment `env` needs, from low to high: those that are there. The others follow, and then
    /// the store notifies.
    pub fn paint(
        &mut self,
        env: usize,
        terminal: &str,
        wants: impl DoubleEndedIterator<Item = Want>,
        cx: &mut Context<Self>,
    ) -> Vec<Option<Arc<RenderImage>>> {
        let there = self.pictures.paint(env, terminal, wants);
        self.go_on(cx);
        if self.rest.is_none() && self.pictures.idle() {
            self.rest = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REST_AFTER).await;
                let _ = this.update(cx, |this, cx| {
                    this.rest = None;
                    for gone in this.pictures.rest() {
                        cx.drop_image(gone, None);
                    }
                });
            }));
        }
        there
    }

    /// The core of `env` answered an [`Ask`], or the ask did not reach it (`None`).
    pub fn arrived(&mut self, env: usize, key: PictureKey, part: Option<&PicturePart>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.pictures.arrived(env, key, part, now);
        self.go_on(cx);
    }

    /// The link of `env` ended. What was on its way is asked for again when it is painted again.
    pub fn link_lost(&mut self, env: usize) {
        self.pictures.link_lost(env);
    }

    /// The bytes of pixels kept.
    pub fn pixel_bytes(&self) -> usize {
        self.pictures.pixel_bytes()
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        for ask in self.pictures.asks(cx.background_executor().now()) {
            cx.emit(ask);
        }
        let Some(job) = self.pictures.next_job() else { return };
        self.making = Some(cx.spawn(async move |this, cx| {
            let (file, size) = (Arc::clone(&job.file), job.size);
            let make = move || image(decode(&file, size)?, size);
            let image = aside(cx.background_executor(), "terminal picture", make)
                .await
                .flatten();
            // The window may be gone.
            let _ = this.update(cx, |this, cx| {
                for gone in this.pictures.made(&job, image) {
                    cx.drop_image(gone, None);
                }
                this.go_on(cx);
                cx.notify();
            });
        }));
    }
}

/// `pixels` in GPUI's own order as an image of it.
fn image(pixels: Vec<u8>, size: Size) -> Option<Arc<RenderImage>> {
    let (width, height) = framed(size);
    let pixels = RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
}
