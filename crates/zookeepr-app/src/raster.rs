//! Picture files into pixels and back, for the whole app. What `image` reads with is generic: a second place that calls
//! `ImageReader`, `load_from_memory_with_format` or `write_to` is a second copy of every decoder or encoder, 0.5 MB.

use std::io::Cursor;

use image::codecs::bmp::BmpDecoder;
use image::codecs::dds::DdsDecoder;
use image::codecs::farbfeld::FarbfeldDecoder;
use image::codecs::gif::GifDecoder;
use image::codecs::hdr::HdrDecoder;
use image::codecs::ico::IcoDecoder;
use image::codecs::jpeg::JpegDecoder;
use image::codecs::png::{PngDecoder, PngEncoder};
use image::codecs::pnm::PnmDecoder;
use image::codecs::qoi::QoiDecoder;
use image::codecs::tiff::TiffDecoder;
use image::codecs::webp::WebPDecoder;
use image::error::{ImageFormatHint, UnsupportedError};
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageResult, Limits};

/// The decoder of `file`, which has read its head. OpenEXR, which no browser shows either, is none of ours.
fn decoder(file: &[u8], format: ImageFormat, limits: Limits) -> ImageResult<Box<dyn ImageDecoder + '_>> {
    let from = Cursor::new(file);
    Ok(match format {
        ImageFormat::Png => Box::new(PngDecoder::with_limits(from, limits)?),
        ImageFormat::Jpeg => Box::new(JpegDecoder::new(from)?),
        ImageFormat::Gif => Box::new(GifDecoder::new(from)?),
        ImageFormat::WebP => Box::new(WebPDecoder::new(from)?),
        ImageFormat::Bmp => Box::new(BmpDecoder::new(from)?),
        ImageFormat::Tiff => Box::new(TiffDecoder::new(from)?),
        ImageFormat::Ico => Box::new(IcoDecoder::new(from)?),
        ImageFormat::Pnm => Box::new(PnmDecoder::new(from)?),
        ImageFormat::Qoi => Box::new(QoiDecoder::new(from)?),
        ImageFormat::Hdr => Box::new(HdrDecoder::new(from)?),
        ImageFormat::Dds => Box::new(DdsDecoder::new(from)?),
        ImageFormat::Farbfeld => Box::new(FarbfeldDecoder::new(from)?),
        other => {
            return Err(ImageError::Unsupported(UnsupportedError::from(ImageFormatHint::Exact(
                other,
            ))));
        }
    })
}

/// The width and height of `file`, by its head.
pub fn dimensions(file: &[u8], format: ImageFormat) -> ImageResult<(u32, u32)> {
    let limits = Limits::default();
    let mut decoder = decoder(file, format, limits.clone())?;
    decoder.set_limits(limits)?;
    Ok(decoder.dimensions())
}

/// The first picture of `file`, within `limits`.
pub fn decode(file: &[u8], format: ImageFormat, mut limits: Limits) -> ImageResult<DynamicImage> {
    let mut decoder = decoder(file, format, limits.clone())?;
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    DynamicImage::from_decoder(decoder)
}

/// `picture` as a PNG file.
pub fn png(picture: &DynamicImage) -> ImageResult<Vec<u8>> {
    let mut file = Vec::new();
    picture.write_with_encoder(PngEncoder::new(&mut file))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;

    /// One that is missing in [`decoder`] is a picture that no longer shows.
    #[test]
    fn every_format_is_read_and_held_to_its_limits() {
        let pixels = RgbaImage::from_fn(6, 4, |x, y| Rgba([x as u8 * 40, y as u8 * 60, 90, 255]));
        let picture = DynamicImage::ImageRgba8(pixels);
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
            ImageFormat::Bmp,
            ImageFormat::Tiff,
            ImageFormat::Ico,
            ImageFormat::Pnm,
            ImageFormat::Qoi,
            ImageFormat::Hdr,
            ImageFormat::Farbfeld,
        ] {
            let mut file = Cursor::new(Vec::new());
            let written = match format {
                ImageFormat::Hdr => DynamicImage::from(picture.to_rgb32f()).write_to(&mut file, format),
                ImageFormat::Farbfeld => DynamicImage::from(picture.to_rgba16()).write_to(&mut file, format),
                _ => picture.write_to(&mut file, format),
            };
            written.expect("written");
            let file = file.into_inner();
            assert_eq!(image::guess_format(&file).ok(), Some(format));
            assert_eq!(dimensions(&file, format).ok(), Some((6, 4)), "{format:?}");
            let read = decode(&file, format, Limits::default()).expect("read");
            assert_eq!((read.width(), read.height()), (6, 4), "{format:?}");
            let mut narrow = Limits::default();
            narrow.max_image_width = Some(5);
            assert!(decode(&file, format, narrow).is_err(), "{format:?}");
        }
        let back = decode(&png(&picture).expect("a png"), ImageFormat::Png, Limits::default());
        assert_eq!(back.expect("read"), picture);
    }

    /// The one that `image` does not write: 8 × 4 in blocks of DXT1.
    #[test]
    fn a_dds_is_read() {
        let mut head = [0_u32; 32];
        head[..5].copy_from_slice(&[u32::from_le_bytes(*b"DDS "), 124, 0x1007, 4, 8]);
        head[19..22].copy_from_slice(&[32, 4, u32::from_le_bytes(*b"DXT1")]);
        let mut file: Vec<u8> = head.iter().flat_map(|word| word.to_le_bytes()).collect();
        file.extend([0xff; 16]);
        assert_eq!(image::guess_format(&file).ok(), Some(ImageFormat::Dds));
        let read = decode(&file, ImageFormat::Dds, Limits::default()).expect("read");
        assert_eq!((read.width(), read.height()), (8, 4));
    }
}
