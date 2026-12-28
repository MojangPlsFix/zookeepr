//! A GIF or WebP that moves. It plays while it is painted and its window is shown; a click stops and starts it; with less
//! motion it stands until he clicks. A picture that does not play arms no timer and has no thread that runs.
//!
//! Frames are decoded one ahead on a thread of their own, which waits until they are taken and ends once nobody will. What
//! is here of a picture lives as long as it is painted frame after frame.

use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Corners, CursorStyle, DispatchPhase, ElementId, Entity, Hitbox, HitboxBehavior, IntoElement,
    MouseButton, MouseDownEvent, Pixels, RenderImage, Styled as _, Task, Window, canvas, point, px, size,
};
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::thumbnail;
use image::{AnimationDecoder, Frame, Frames, ImageDecoder as _, RgbaImage};

/// The pixels a frame of one picture may have, and the frames of all that play at once: past it a picture stands still.
/// Some five frames of each are in memory, four bytes a pixel.
pub const FRAME_MAX: u64 = 4_000_000;
const ALL_MAX: u64 = 8_000_000;
/// What a frame that says no time, or next to none, stays, as browsers have it.
const UNTIMED: Duration = Duration::from_millis(100);
const UNTIMED_UP_TO: Duration = Duration::from_millis(10);

/// The pixels of the frames of the pictures that play.
static PLAYING: AtomicU64 = AtomicU64::new(0);

/// A picture that moves: its file, and its first picture at the size it is drawn in.
#[derive(Clone)]
pub struct Moving {
    pub file: Arc<[u8]>,
    pub still: Arc<RenderImage>,
}

/// The frames of `file` from the first; `None` for what does not move and for a picture beyond [`FRAME_MAX`].
fn frames(file: &[u8]) -> Option<(Frames<'_>, u64)> {
    let within = |(width, height): (u32, u32)| {
        let pixels = u64::from(width) * u64::from(height);
        (pixels <= FRAME_MAX).then_some(pixels)
    };
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(8 * FRAME_MAX);
    if file.starts_with(b"GIF8") {
        let mut gif = GifDecoder::new(Cursor::new(file)).ok()?;
        let pixels = within(gif.dimensions())?;
        gif.set_limits(limits).ok()?;
        return Some((gif.into_frames(), pixels));
    }
    if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        let mut webp = WebPDecoder::new(Cursor::new(file)).ok()?;
        let pixels = within(webp.dimensions())?;
        webp.set_limits(limits).ok()?;
        return webp.has_animation().then(|| (webp.into_frames(), pixels));
    }
    None
}

/// Whether `file` is a picture that moves and may: two frames of it at least, within the limit. It decodes them.
pub fn moves(file: &[u8]) -> bool {
    frames(file).is_some_and(|(frames, _)| frames.take(2).filter(Result::is_ok).count() == 2)
}

/// One frame and how long it stays.
struct Shot {
    image: Arc<RenderImage>,
    stays: Duration,
}

fn shot(frame: Frame, (width, height): (u32, u32)) -> Shot {
    let stays = Duration::from(frame.delay());
    let mut pixels: RgbaImage = frame.into_buffer();
    if pixels.width() > width {
        pixels = thumbnail(&pixels, width, height);
    }
    // GPUI's are BGRA.
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Shot {
        image: Arc::new(RenderImage::new([Frame::new(pixels)])),
        stays: if stays <= UNTIMED_UP_TO { UNTIMED } else { stays },
    }
}

/// Counted in [`PLAYING`] while it lives.
struct Room(u64);

impl Room {
    fn take(pixels: u64) -> Option<Room> {
        let fits = |all: u64| (all + pixels <= ALL_MAX).then_some(all + pixels);
        PLAYING.try_update(Ordering::Relaxed, Ordering::Relaxed, fits).ok()?;
        Some(Room(pixels))
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        PLAYING.fetch_sub(self.0, Ordering::Relaxed);
    }
}

/// Sends the frames of `file` round and round, `size` px at most, until nobody takes them.
fn send(file: &[u8], size: (u32, u32), to: &SyncSender<Shot>) {
    loop {
        let Some((frames, _)) = frames(file) else { return };
        let mut any = false;
        for frame in frames {
            let Ok(frame) = frame else { break };
            any = true;
            if to.send(shot(frame, size)).is_err() {
                return;
            }
        }
        if !any {
            return;
        }
    }
}

type Coming = Arc<Mutex<Receiver<Shot>>>;

fn start(file: &Arc<[u8]>, size: (u32, u32)) -> Option<Coming> {
    let room = Room::take(frames(file)?.1)?;
    let (to, from) = sync_channel(1);
    let file = Arc::clone(file);
    let played = move || {
        let _room = room;
        send(&file, size, &to);
    };
    let thread = std::thread::Builder::new().name("animation".into()).spawn(played);
    thread.ok().map(|_| Arc::new(Mutex::new(from)))
}

#[derive(Default)]
struct Movie {
    coming: Option<Coming>,
    /// The frame on the screen and since when; `None` while it is the first picture.
    shown: Option<(Shot, Instant)>,
    /// What his click said; `None`: as the setting for motion says.
    plays: Option<bool>,
    /// The next frame is on its way.
    next: Option<Task<()>>,
    /// No more frames will come.
    over: bool,
}

impl Movie {
    fn plays(&self, cx: &App) -> bool {
        self.plays.unwrap_or_else(|| !crate::ui::motion::reduced(cx))
    }

    /// Arms the next frame, when it plays and none is on its way.
    fn go_on(&mut self, moving: &Moving, cx: &mut Context<Self>) {
        if self.next.is_some() || self.over {
            return;
        }
        if self.coming.is_none() {
            let still = moving.still.size(0);
            self.coming = start(&moving.file, (still.width.0 as u32, still.height.0 as u32));
        }
        let Some(coming) = self.coming.clone() else { return };
        let now = cx.background_executor().now();
        let wait = self.shown.as_ref().map_or(Duration::ZERO, |(shot, since)| {
            shot.stays.saturating_sub(now.saturating_duration_since(*since))
        });
        self.next = Some(cx.spawn(async move |movie, cx| {
            cx.background_executor().timer(wait).await;
            // Decoded by now, but for a slow one, which is waited for off the UI thread.
            let shot = cx
                .background_executor()
                .spawn(async move { coming.lock().unwrap_or_else(PoisonError::into_inner).recv() })
                .await;
            let _ = movie.update(cx, |movie, cx| {
                movie.next = None;
                match shot {
                    Ok(shot) => {
                        let since = cx.background_executor().now();
                        if let Some((old, _)) = movie.shown.replace((shot, since)) {
                            cx.drop_image(old.image, None);
                        }
                        #[cfg(feature = "ui-test")]
                        {
                            cx.default_global::<Turned>().0 += 1;
                        }
                    }
                    Err(_) => movie.over = true,
                }
                cx.notify();
            });
        }));
    }
}

/// The frames that came up, for the UI harness.
#[cfg(feature = "ui-test")]
#[derive(Default)]
pub struct Turned(pub u64);

#[cfg(feature = "ui-test")]
impl gpui::Global for Turned {}

fn movie(moving: &Moving, window: &mut Window, cx: &mut App) -> Entity<Movie> {
    // Its file says which it is, as long as it is the same one.
    let key = ElementId::NamedInteger("animation".into(), moving.file.as_ptr() as u64);
    window.use_keyed_state(key, cx, |_, cx| {
        cx.on_release(|movie: &mut Movie, cx| {
            if let Some((shot, _)) = movie.shown.take() {
                cx.drop_image(shot.image, None);
            }
        })
        .detach();
        Movie::default()
    })
}

/// The frame of `moving` to paint now; the next one follows while this is called in frame after frame. To be called in a
/// frame's prepaint or paint.
pub fn frame(moving: &Moving, window: &mut Window, cx: &mut App) -> Arc<RenderImage> {
    let movie = movie(moving, window, cx);
    let shown = window.is_visible();
    movie.update(cx, |movie, cx| {
        if shown && movie.plays(cx) {
            movie.go_on(moving, cx);
        } else {
            movie.next = None;
        }
        movie
            .shown
            .as_ref()
            .map_or_else(|| Arc::clone(&moving.still), |(shot, _)| Arc::clone(&shot.image))
    })
}

/// A click on `hitbox` stops and starts `moving`. To be called in a frame's paint.
pub fn clicks(moving: &Moving, hitbox: &Hitbox, window: &mut Window, cx: &mut App) {
    let movie = movie(moving, window, cx);
    window.set_cursor_style(CursorStyle::PointingHand, hitbox);
    let hitbox = hitbox.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left && hitbox.is_hovered(window) {
            movie.update(cx, |movie, cx| {
                movie.plays = Some(!movie.plays(cx));
                movie.next = None;
                cx.notify();
            });
        }
    });
}

/// `moving` in the room of the element, in its own size and in the middle, smaller where there is no room.
pub fn element(moving: Moving) -> impl IntoElement + gpui::Styled {
    let still = moving.still.size(0);
    let (wide, high) = (still.width.0 as f32, still.height.0 as f32);
    let clicked = moving.clone();
    canvas(
        move |bounds: Bounds<Pixels>, window, _| {
            let part = (f32::from(bounds.size.width) / wide)
                .min(f32::from(bounds.size.height) / high)
                .min(1.0);
            let drawn = size(px(wide * part), px(high * part));
            let aside = point(
                (bounds.size.width - drawn.width) / 2.0,
                (bounds.size.height - drawn.height) / 2.0,
            );
            let place = Bounds::new(bounds.origin + aside, drawn);
            (place, window.insert_hitbox(place, HitboxBehavior::Normal))
        },
        move |_, (place, hitbox), window, cx| {
            let image = frame(&moving, window, cx);
            if let Err(err) = window.paint_image(place, place, Corners::default(), image, 0, false) {
                tracing::debug!("a frame was not painted: {err:#}");
            }
            clicks(&clicked, &hitbox, window, cx);
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::codecs::gif::GifEncoder;
    use image::{Delay, Rgba};

    use super::*;

    fn gif(frames: u32, side: u32) -> Vec<u8> {
        let mut file = Cursor::new(Vec::new());
        {
            let mut gif = GifEncoder::new(&mut file);
            for n in 0..frames {
                let pixels = RgbaImage::from_pixel(side, side, Rgba([n as u8 * 100, 0, 0, 255]));
                let frame = Frame::from_parts(pixels, 0, 0, Delay::from_numer_denom_ms(0, 1));
                gif.encode_frame(frame).expect("a frame");
            }
        }
        file.into_inner()
    }

    #[test]
    fn two_frames_move_and_one_does_not() {
        assert!(moves(&gif(2, 4)));
        assert!(!moves(&gif(1, 4)));
        assert!(!moves(b"GIF89a broken") && !moves(b"no picture"));
    }

    /// Its size is in its head: a picture past the limit stands still.
    #[test]
    fn a_picture_past_the_limit_stands() {
        let mut big = gif(2, 4);
        big[6..10].copy_from_slice(&[0xd1, 0x07, 0xd1, 0x07]);
        assert!(!moves(&big), "2001 × 2001");
    }

    #[test]
    fn frames_go_round_in_their_size_and_end_with_their_taker() {
        let file: Arc<[u8]> = gif(2, 8).into();
        let coming = start(&file, (4, 4)).expect("it moves");
        let shot = |coming: &Coming| coming.lock().expect("alone").recv().expect("a frame");
        let reds: Vec<u8> = (0..3)
            .map(|_| {
                let shot = shot(&coming);
                assert_eq!((shot.image.size(0).width.0, shot.stays), (4, UNTIMED));
                shot.image.as_bytes(0).expect("pixels")[2]
            })
            .collect();
        assert_eq!(reds, [0, 100, 0]);
        drop(coming);
        while PLAYING.load(Ordering::Relaxed) > 0 {
            std::thread::yield_now();
        }
    }
}
