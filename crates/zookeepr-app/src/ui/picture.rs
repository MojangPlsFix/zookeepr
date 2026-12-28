//! A picture the user chose as an icon. GPUI samples a big one with a few of its pixels, so it is scaled down once, when it
//! is loaded and off the UI thread, to the device pixels it takes; the result is kept like any image of GPUI's.

use std::path::Path;
use std::sync::Arc;

use gpui::{App, Asset, ImageAssetLoader, ImageCacheError, Img, RenderImage, Resource, Styled as _, Window, img, px};
use image::imageops::{FilterType, resize};
use image::{Frame, RgbaImage};

/// The picture at `path`, at most `size` px wide and high and in the middle of that square.
pub fn picture(path: &str, size: f32) -> Img {
    let path: Arc<Path> = Path::new(path).into();
    let source = move |window: &mut Window, cx: &mut App| {
        let device = (size * window.scale_factor()).round().max(1.0) as u32;
        window.use_asset::<Picture>(&(path.clone(), device), cx)
    };
    img(source).size(px(size)).flex_none()
}

/// A picture file at a width and height in device pixels.
enum Picture {}

impl Asset for Picture {
    type Source = (Arc<Path>, u32);
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load((path, size): Self::Source, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let whole = ImageAssetLoader::load(Resource::Path(path.clone()), cx);
        async move {
            let whole = whole.await.inspect_err(|e| {
                tracing::warn!(detail = %path.display(), "a picture chosen as an icon cannot be shown: {e}");
            })?;
            Ok(small(&whole, size).map_or(whole, |small| Arc::new(RenderImage::new([Frame::new(small)]))))
        }
    }
}

/// `whole` within `size` px; `None` when it is no bigger.
fn small(whole: &RenderImage, size: u32) -> Option<RgbaImage> {
    let whole_size = whole.size(0);
    let (width, height) = (
        whole_size.width.0.try_into().ok()?,
        whole_size.height.0.try_into().ok()?,
    );
    if width <= size && height <= size {
        return None;
    }
    let pixels = RgbaImage::from_raw(width, height, whole.as_bytes(0)?.to_vec())?;
    Some(scaled_down(pixels, size))
}

/// `pixels`, wider or higher than `size` px, scaled to fit in it.
fn scaled_down(mut pixels: RgbaImage, size: u32) -> RgbaImage {
    let (width, height) = pixels.dimensions();
    let longest = width.max(height);
    // By their alpha, else what stands behind transparent pixels bleeds into the edges.
    for pixel in pixels.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let side = |of: u32| ((f64::from(of) * f64::from(size) / f64::from(longest)).round() as u32).max(1);
    let mut small = resize(&pixels, side(width), side(height), FilterType::Lanczos3);
    for pixel in small.pixels_mut() {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = (u32::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .map_or(0, |channel| channel.min(255) as u8);
        }
    }
    small
}

/// The widest and highest a picture's file may be, in px, and what reading one may take of the memory.
const SIDE_MAX: u32 = 16_384;
/// 40 megapixels in the reader; twice that and what it is scaled down with is the most in all.
const PIXELS_MAX: u64 = 40_000_000;
const ALLOC_MAX: u64 = 4 * PIXELS_MAX;
/// A bigger one is shown scaled down to this.
const SHOWN_MAX: u32 = 2_048;

/// A picture made as wide as it is drawn.
pub struct Made {
    pub image: Arc<RenderImage>,
    /// Its own size.
    pub size: (f32, f32),
    /// Its lines would be lost on the page.
    pub ground: bool,
    /// It has more pictures, which [`crate::ui::animation`] plays.
    pub moves: bool,
}

/// The first picture of a picture file, whoever wrote it; `None` when it is none or beyond the limits. It takes its time.
pub fn decode(file: &[u8]) -> Option<Arc<RenderImage>> {
    let pixels = read(file)?;
    let longest = pixels.width().max(pixels.height());
    Some(render(if longest > SHOWN_MAX {
        scaled_down(pixels, SHOWN_MAX)
    } else {
        pixels
    }))
}

/// [`decode`], at most `width` px wide.
pub fn decode_to(file: &[u8], width: u32) -> Option<Made> {
    let mut pixels = read(file)?;
    let (wide, high) = pixels.dimensions();
    let fit = f64::from(width.max(1)) / f64::from(wide);
    let longest = (f64::from(wide.max(high)) * fit.min(1.0)).round().max(1.0) as u32;
    if longest.min(SHOWN_MAX) < wide.max(high) {
        pixels = scaled_down(pixels, longest.min(SHOWN_MAX));
    }
    let on_black: Vec<u8> = pixels
        .pixels()
        .flat_map(|pixel| {
            let of = |channel: u8| (u32::from(channel) * u32::from(pixel[3]) / 255) as u8;
            [of(pixel[0]), of(pixel[1]), of(pixel[2]), pixel[3]]
        })
        .collect();
    Some(Made {
        size: (wide as f32, high as f32),
        ground: crate::svg::lost(&on_black),
        image: render(pixels),
        moves: crate::ui::animation::moves(file),
    })
}

/// The SVG `drawing` as a picture.
pub fn drawn(drawing: crate::svg::Drawing) -> Option<Made> {
    let pixels = RgbaImage::from_raw(drawing.width, drawing.height, drawing.pixels)?;
    Some(Made {
        image: Arc::new(RenderImage::new([Frame::new(pixels)])),
        size: drawing.size,
        ground: drawing.ground,
        moves: false,
    })
}

fn render(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // GPUI's are BGRA.
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

fn read(file: &[u8]) -> Option<RgbaImage> {
    let open = || {
        image::ImageReader::new(std::io::Cursor::new(file))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = open()?.into_dimensions().ok()?;
    if u64::from(width) * u64::from(height) > PIXELS_MAX {
        return None;
    }
    let mut reader = open()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(SIDE_MAX);
    limits.max_image_height = Some(SIDE_MAX);
    limits.max_alloc = Some(ALLOC_MAX);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn a_big_picture_keeps_its_shape_and_all_of_its_pixels_count() {
        // Stripes one pixel wide: sampled, one colour would be left.
        let stripes = RgbaImage::from_fn(256, 128, |x, _| {
            if x % 2 == 0 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 0, 0, 255])
            }
        });
        let small = scaled_down(stripes, 16);
        assert_eq!(small.dimensions(), (16, 8));
        for pixel in small.pixels() {
            assert!(pixel[0].abs_diff(128) <= 4 && pixel[3] == 255, "{pixel:?}");
        }
        // As thin as it is, something of it stays.
        let line = scaled_down(RgbaImage::from_pixel(1000, 2, Rgba([9, 9, 9, 255])), 24);
        assert_eq!(line.dimensions(), (24, 1));
    }

    #[test]
    fn a_picture_of_a_file_is_decoded_and_a_huge_one_scaled_down() {
        let file = |width, height| {
            let mut file = std::io::Cursor::new(Vec::new());
            let pixels = RgbaImage::from_pixel(width, height, Rgba([200, 100, 50, 255]));
            pixels.write_to(&mut file, image::ImageFormat::Png).expect("png");
            file.into_inner()
        };
        let shown = decode(&file(3, 2)).expect("decoded");
        assert_eq!(shown.as_bytes(0).expect("pixels")[..4], [50, 100, 200, 255]);
        assert_eq!(decode(&file(4_096, 8)).expect("decoded").size(0).width.0, 2_048);
        assert!(decode(&file(20_000, 1)).is_none());
        assert!(decode(b"no picture").is_none());
    }

    #[test]
    fn a_picture_is_made_as_wide_as_it_is_drawn_and_says_whether_it_needs_a_ground() {
        let file = |color: [u8; 4]| {
            let mut file = std::io::Cursor::new(Vec::new());
            let pixels = RgbaImage::from_fn(400, 100, |x, _| if x < 100 { Rgba(color) } else { Rgba([0; 4]) });
            pixels.write_to(&mut file, image::ImageFormat::Png).expect("png");
            file.into_inner()
        };
        let of = |file: &[u8], width| {
            let made = decode_to(file, width).expect("decoded");
            (
                made.image.size(0).width.0,
                made.image.size(0).height.0,
                made.size,
                made.ground,
            )
        };
        assert_eq!(of(&file([0, 0, 0, 255]), 40), (40, 10, (400.0, 100.0), true));
        assert_eq!(
            of(&file([240, 240, 240, 255]), 1_000),
            (400, 100, (400.0, 100.0), false)
        );
    }

    fn whole(width: u32, height: u32) -> RenderImage {
        RenderImage::new([Frame::new(RgbaImage::new(width, height))])
    }

    #[test]
    fn one_that_fits_stays_as_it_is() {
        for (width, height) in [(16, 16), (3, 16), (1, 1)] {
            assert!(small(&whole(width, height), 16).is_none());
        }
        assert_eq!(small(&whole(17, 1), 16).expect("smaller").dimensions(), (16, 1));
    }

    #[test]
    fn what_is_transparent_gives_no_colour() {
        // White on green that nobody sees.
        let shape = RgbaImage::from_fn(200, 200, |x, _| {
            if x < 95 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([0, 255, 0, 0])
            }
        });
        let small = scaled_down(shape, 20);
        for pixel in small.pixels().filter(|pixel| pixel[3] > 0) {
            assert!(pixel[0].abs_diff(pixel[1]) <= 2, "{pixel:?}");
        }
        assert!(small.pixels().any(|pixel| (1..255).contains(&pixel[3])), "a soft edge");
    }

    /// Its size is refused by its head, before anything of it is read.
    #[test]
    fn a_picture_of_too_many_pixels_is_refused_by_its_head() {
        let mut png = std::io::Cursor::new(Vec::new());
        whole_pixels(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("a png");
        let small = png.into_inner();
        assert!(decode(&small).is_some());
        let sized = |width: u32, height: u32| {
            let mut file = small.clone();
            file[16..20].copy_from_slice(&width.to_be_bytes());
            file[20..24].copy_from_slice(&height.to_be_bytes());
            let mut crc = u32::MAX;
            for byte in &file[12..29] {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
                }
            }
            file[29..33].copy_from_slice(&(!crc).to_be_bytes());
            file
        };
        let dimensions = |file: &[u8]| {
            let reader = image::ImageReader::new(std::io::Cursor::new(file));
            reader.with_guessed_format().expect("read").into_dimensions().ok()
        };
        let big = sized(12_000, 10_000);
        assert_eq!(dimensions(&big), Some((12_000, 10_000)));
        assert!(decode(&big).is_none());
    }

    fn whole_pixels(width: u32, height: u32) -> RgbaImage {
        RgbaImage::new(width, height)
    }
}
