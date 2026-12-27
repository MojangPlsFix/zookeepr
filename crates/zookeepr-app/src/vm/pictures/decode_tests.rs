use std::io::Write as _;

use proptest::prelude::*;

use zookeepr_proto::picture::PICTURE_MAX_SIDE;

use super::*;

/// The pixels of `file` at `to`, without the border, which is right.
fn decode(file: &File, to: Size) -> Option<Vec<u8>> {
    let pixels = super::decode(file, to)?;
    let (width, height) = framed(to);
    assert_eq!(pixels.len(), width as usize * height as usize * 4);
    let at = |x: u32, y: u32| &pixels[(y * width + x) as usize * 4..][..4];
    let mut inner = Vec::new();
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let beside = (x.clamp(1, to.0), y.clamp(1, to.1));
        assert_eq!(at(x, y), at(beside.0, beside.1));
        if beside == (x, y) {
            inner.extend(at(x, y));
        }
    }
    Some(inner)
}

fn file(format: PictureFormat, size: Size, data: Vec<u8>) -> File {
    File { format, size, data }
}

/// A PNG of `data` as it is.
fn png(size: Size, color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size.0, size.1);
    encoder.set_color(color);
    encoder.set_depth(depth);
    encoder
        .write_header()
        .expect("a head")
        .write_image_data(data)
        .expect("pixels");
    out
}

fn zlib(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

/// Each format gives the same two pixels: red, and half transparent blue where it has an alpha.
#[test]
fn every_format_gives_the_same_pixels() {
    use PictureFormat::*;
    let (rgb, rgba) = ([255, 0, 0, 0, 0, 255], [255, 0, 0, 255, 0, 0, 255, 128]);
    let (solid, clear) = ([0, 0, 255, 255, 255, 0, 0, 255], [0, 0, 255, 255, 255, 0, 0, 128]);
    let (eight, sixteen) = (png::BitDepth::Eight, png::BitDepth::Sixteen);
    let wide: Vec<u8> = rgba.iter().flat_map(|b| [*b, *b]).collect();
    for (format, data, want) in [
        (Rgb, rgb.to_vec(), solid),
        (Rgba, rgba.to_vec(), clear),
        (RgbZlib, zlib(&rgb), solid),
        (RgbaZlib, zlib(&rgba), clear),
        (Png, png((2, 1), png::ColorType::Rgb, eight, &rgb), solid),
        (Png, png((2, 1), png::ColorType::Rgba, eight, &rgba), clear),
        (Png, png((2, 1), png::ColorType::Rgba, sixteen, &wide), clear),
    ] {
        assert_eq!(
            decode(&file(format, (2, 1), data), (2, 1)),
            Some(want.to_vec()),
            "{format:?}"
        );
    }
    let grey = png((2, 1), png::ColorType::Grayscale, png::BitDepth::One, &[0b0100_0000]);
    let want = [0, 0, 0, 255, 255, 255, 255, 255];
    assert_eq!(decode(&file(Png, (2, 1), grey), (2, 1)), Some(want.to_vec()));
    let grey = png((2, 1), png::ColorType::GrayscaleAlpha, eight, &[9, 200, 7, 0]);
    let want = [9, 9, 9, 200, 0, 0, 0, 0];
    assert_eq!(decode(&file(Png, (2, 1), grey), (2, 1)), Some(want.to_vec()));
}

/// An interlaced PNG of 8 × 8 grey pixels, one value each pass, by hand: the encoder writes none.
#[test]
fn an_interlaced_png_is_put_together() {
    let passes = [(1, 1), (1, 1), (2, 1), (2, 2), (4, 2), (4, 4), (8, 4)];
    let rows = (10u8..).zip(passes).flat_map(|(value, (width, height))| {
        let row = [vec![0], vec![value; width]].concat();
        std::iter::repeat_n(row, height).flatten()
    });
    let mut data = png((8, 8), png::ColorType::Grayscale, png::BitDepth::Eight, &[0; 64]);
    let chunk = |kind: &[u8; 4], body: &[u8]| {
        let sum = crc(&[&kind[..], body].concat());
        [&(body.len() as u32).to_be_bytes(), &kind[..], body, &sum.to_be_bytes()].concat()
    };
    data.truncate(8);
    data.extend(chunk(b"IHDR", &[0, 0, 0, 8, 0, 0, 0, 8, 8, 0, 0, 0, 1]));
    data.extend(chunk(b"IDAT", &zlib(&rows.collect::<Vec<u8>>())));
    data.extend(chunk(b"IEND", b""));
    let pixels = decode(&file(PictureFormat::Png, (8, 8), data), (8, 8)).expect("a picture");
    let grey: Vec<u8> = pixels.chunks(4).map(|pixel| pixel[0]).collect();
    assert_eq!(grey[..8], [10, 15, 13, 15, 11, 15, 13, 15]);
    assert_eq!(grey[8..16], [16; 8]);
    assert_eq!(grey[32..40], [12, 15, 13, 15, 12, 15, 13, 15]);
}

fn crc(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
        })
    })
}

#[test]
fn a_smaller_picture_has_the_mean_of_its_pixels() {
    let rows = |rows: &[[u8; 3]]| {
        let grey = rows.iter().flatten().flat_map(|grey| [*grey; 3]).collect();
        file(PictureFormat::Rgb, (3, rows.len() as u32), grey)
    };
    let greys = |file: &File, to| {
        let pixels = decode(file, to).expect("a picture");
        assert_eq!(pixels.len(), to.0 as usize * to.1 as usize * 4);
        pixels.chunks(4).map(|pixel| pixel[0]).collect::<Vec<u8>>()
    };
    let small = rows(&[[0, 90, 240], [30, 120, 60]]);
    assert_eq!(greys(&small, (1, 1)), [90]);
    assert_eq!(greys(&small, (3, 1)), [15, 105, 150]);
    assert_eq!(greys(&rows(&[[0, 0, 2]]), (1, 1)), [1], "the nearest");
    // One and a half pixels each.
    assert_eq!(greys(&small, (2, 2)), [30, 190, 60, 80]);
    assert_eq!(
        greys(&rows(&[[0; 3], [60; 3], [120; 3], [240; 3], [90; 3]]), (3, 2)),
        [48, 48, 48, 156, 156, 156]
    );
}

#[test]
fn what_is_transparent_gives_no_colour() {
    // White beside green that nobody sees.
    let pixels = [255, 255, 255, 255, 0, 255, 0, 0].to_vec();
    let half = decode(&file(PictureFormat::Rgba, (2, 1), pixels), (1, 1));
    assert_eq!(half, Some(vec![255, 255, 255, 128]));
}

#[test]
fn what_does_not_add_up_is_no_picture() {
    use PictureFormat::*;
    let good = png((2, 2), png::ColorType::Rgb, png::BitDepth::Eight, &[7; 12]);
    assert!(decode(&file(Png, (2, 2), good.clone()), (1, 2)).is_some());
    for (what, file, to) in [
        ("another size", file(Png, (2, 3), good.clone()), (2, 2)),
        ("cut off", file(Png, (2, 2), good[..40].to_vec()), (2, 2)),
        ("no PNG", file(Png, (2, 2), vec![0; 99]), (2, 2)),
        ("larger than it is", file(Png, (2, 2), good.clone()), (3, 2)),
        ("of no size", file(Png, (2, 2), good), (2, 0)),
        ("too few bytes", file(Rgb, (2, 2), vec![0; 11]), (2, 2)),
        ("too few packed", file(RgbaZlib, (2, 2), zlib(&[0; 15])), (2, 2)),
        ("not packed", file(RgbaZlib, (2, 2), vec![0xff; 16]), (2, 2)),
        (
            "too wide",
            file(Rgb, (PICTURE_MAX_SIDE + 1, 1), vec![0; 40_000]),
            (2, 1),
        ),
        ("too large", file(RgbZlib, (8000, 5001), zlib(&[0; 99])), (2, 2)),
        ("of a newer core", file(Unknown, (1, 1), vec![0; 4]), (1, 1)),
    ] {
        assert_eq!(decode(&file, to), None, "{what}");
    }
}

/// Zeroes pack a thousand to one: what is unpacked is the size that was named, whatever stands in the stream.
#[test]
fn a_bomb_is_read_no_further_than_its_size() {
    let mut bomb = Vec::new();
    bomb.write_all(&zlib(&vec![0; 8 << 20])).expect("a bomb");
    let pixels = decode(&file(PictureFormat::RgbZlib, (2, 2), bomb), (2, 2));
    assert_eq!(pixels, Some([0, 0, 0, 255].repeat(4)));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    /// Broken files of every format end as a picture of the size asked for or as none.
    #[test]
    fn no_file_breaks_the_reader(
        size in (1u32..40, 1u32..40),
        to in (1u32..40, 1u32..40),
        format in 0usize..5,
        seed in any::<u8>(),
        breaks in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        cut in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let pixels: Vec<u8> = (0..size.0 * size.1 * 4).map(|n| (n * 7) as u8 ^ seed).collect();
        let (format, mut data) = match format {
            0 => (PictureFormat::Rgb, pixels),
            1 => (PictureFormat::Rgba, pixels),
            2 => (PictureFormat::RgbZlib, zlib(&pixels)),
            3 => (PictureFormat::RgbaZlib, zlib(&pixels)),
            _ => (PictureFormat::Png, png(size, png::ColorType::Rgba, png::BitDepth::Eight, &pixels)),
        };
        let whole = breaks.is_empty() && cut.is_none();
        for (at, byte) in breaks {
            let at = at.index(data.len());
            data[at] = byte;
        }
        if let Some(cut) = cut {
            data.truncate(cut.index(data.len()));
        }
        let pixels = decode(&file(format, size, data), to);
        if let Some(pixels) = &pixels {
            prop_assert_eq!(pixels.len(), to.0 as usize * to.1 as usize * 4);
        }
        prop_assert!(pixels.is_some() || !whole || to.0 > size.0 || to.1 > size.1);
    }
}
