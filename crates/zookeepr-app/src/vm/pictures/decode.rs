//! A picture's file to the pixels GPUI draws, scaled down on the way.
//!
//! What comes is a program's, so nothing in it is believed: it is read row by row into a buffer whose size this side
//! knows, up to the size the core named, and whatever does not add up is no picture. Only an interlaced PNG, whose rows
//! come in no order, stands in memory whole.

use std::io::Cursor;

use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZFlush};
use zookeepr_proto::picture::{PICTURE_MAX_PIXELS, PICTURE_MAX_SIDE, PictureFormat};

use super::Size;

/// The most bytes an interlaced PNG may take unpacked.
const WHOLE_MAX: usize = 64 << 20;
/// What the PNG reader may allocate for its own.
const PNG_MAX: usize = 8 << 20;

/// A picture as the core has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub format: PictureFormat,
    pub size: Size,
    pub data: Vec<u8>,
}

/// The pixels of `file` at `to`, no larger than it is, as GPUI takes them: blue, green, red and alpha of each. Around them
/// stands a border of one pixel, the same as beside it: enlarged, a picture's edge mixes with what is next to it, which in
/// GPUI's texture is another picture. `None` when it is no picture of its size.
pub fn decode(file: &File, to: Size) -> Option<Vec<u8>> {
    let (width, height) = file.size;
    let pixels = u64::from(width) * u64::from(height);
    let fits = |side: u32, own: u32| (1..=own).contains(&side) && own <= PICTURE_MAX_SIDE;
    if !(fits(to.0, width) && fits(to.1, height) && pixels <= PICTURE_MAX_PIXELS) {
        return None;
    }
    let mut out = Shrink::new(file.size, to);
    let channels = match file.format {
        PictureFormat::Rgb | PictureFormat::RgbZlib => 3,
        PictureFormat::Rgba | PictureFormat::RgbaZlib => 4,
        PictureFormat::Png => return png(file, out),
        PictureFormat::Unknown => return None,
    };
    let row = width as usize * channels;
    match file.format {
        PictureFormat::RgbZlib | PictureFormat::RgbaZlib => {
            let mut state = InflateState::new_boxed(DataFormat::Zlib);
            let (mut rest, mut buffer) = (&file.data[..], vec![0; row]);
            for _ in 0..height {
                let mut filled = 0;
                while filled < row {
                    let step = inflate(&mut state, rest, &mut buffer[filled..], MZFlush::None);
                    if step.status.is_err() || step.bytes_written == 0 {
                        return None;
                    }
                    filled += step.bytes_written;
                    rest = &rest[step.bytes_consumed..];
                }
                out.row(&buffer, channels);
            }
        }
        _ => {
            let rows = file.data.get(..row * height as usize)?;
            rows.chunks_exact(row).for_each(|row| out.row(row, channels));
        }
    }
    Some(out.framed())
}

/// `size` with the border [`decode`] draws.
pub fn framed((width, height): Size) -> Size {
    (width + 2, height + 2)
}

fn png(file: &File, mut out: Shrink) -> Option<Vec<u8>> {
    let limits = png::Limits { bytes: PNG_MAX };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(&file.data), limits);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().ok()?;
    if (reader.info().width, reader.info().height) != file.size {
        return None;
    }
    let channels = reader.output_color_type().0.samples();
    let row = file.size.0 as usize * channels;
    if reader.info().interlaced {
        let size = reader.output_buffer_size().filter(|size| *size <= WHOLE_MAX)?;
        let mut whole = vec![0; size];
        reader.next_frame(&mut whole).ok()?;
        whole.chunks_exact(row).for_each(|row| out.row(row, channels));
    } else {
        for _ in 0..file.size.1 {
            out.row(reader.next_row().ok()??.data().get(..row)?, channels);
        }
    }
    Some(out.framed())
}

/// Rows of a picture on their way to a smaller one: each new pixel is the mean of what it covers, by the share it covers.
struct Shrink {
    from: Size,
    to: Size,
    /// The row that comes next, and the one of `out` it falls into.
    next: u32,
    line: u32,
    /// Of the line in the making: each pixel's colours by their alpha and its alpha, weighed.
    sums: Vec<[u64; 4]>,
    across: Vec<[u64; 4]>,
    out: Vec<u8>,
}

impl Shrink {
    fn new(from: Size, to: Size) -> Shrink {
        let line = vec![[0; 4]; to.0 as usize];
        let (width, height) = framed(to);
        let row = width as usize * 4;
        // The border above is filled in at the end.
        let mut out = Vec::with_capacity(row * height as usize);
        out.resize(row, 0);
        Shrink {
            from,
            to,
            next: 0,
            line: 0,
            sums: line.clone(),
            across: line,
            out,
        }
    }

    /// The next row, of `channels` bytes a pixel: grey or red, green and blue, then alpha where their number is even.
    fn row(&mut self, row: &[u8], channels: usize) {
        self.across.fill([0; 4]);
        for (x, pixel) in (0u32..).zip(row.chunks_exact(channels)) {
            let (blue, green, red, alpha) = match *pixel {
                [grey] => (grey, grey, grey, 255),
                [grey, alpha] => (grey, grey, grey, alpha),
                [red, green, blue] => (blue, green, red, 255),
                [red, green, blue, alpha] => (blue, green, red, alpha),
                _ => return,
            };
            let by = |colour: u8| u64::from(colour) * u64::from(alpha);
            let pixel = [by(blue), by(green), by(red), u64::from(alpha)];
            covered(x, self.from.0, self.to.0, |at, share| {
                add(&mut self.across[at], pixel, share);
            });
        }
        let (row, from, to) = (self.next, self.from.1, self.to.1);
        self.next += 1;
        covered(row, from, to, |at, share| {
            if at as u32 != self.line {
                self.end_line();
            }
            for (sum, across) in self.sums.iter_mut().zip(&self.across) {
                add(sum, *across, share);
            }
        });
        if self.next == from {
            self.end_line();
        }
    }

    fn end_line(&mut self) {
        let all = u64::from(self.from.0) * u64::from(self.from.1);
        self.out.extend([0; 4]);
        let start = self.out.len();
        for sum in &mut self.sums {
            let [blue, green, red, alpha] = std::mem::take(sum);
            let mean = |colour: u64| (colour + alpha / 2).checked_div(alpha).unwrap_or(0) as u8;
            self.out
                .extend([mean(blue), mean(green), mean(red), ((alpha + all / 2) / all) as u8]);
        }
        self.out.copy_within(start..start + 4, start - 4);
        self.out.extend_from_within(self.out.len() - 4..);
        self.line += 1;
    }

    /// All lines, with the border.
    fn framed(mut self) -> Vec<u8> {
        let row = framed(self.to).0 as usize * 4;
        self.out.copy_within(row..2 * row, 0);
        self.out.extend_from_within(self.out.len() - row..);
        self.out
    }
}

fn add(sum: &mut [u64; 4], pixel: [u64; 4], share: u64) {
    for (sum, part) in sum.iter_mut().zip(pixel) {
        *sum += part * share;
    }
}

/// Tells `each` new pixel that old pixel `n` of `from` goes into when they become `to`, and its share of it: the shares in a
/// new pixel are `from` together.
fn covered(n: u32, from: u32, to: u32, mut each: impl FnMut(usize, u64)) {
    let (from, to) = (u64::from(from), u64::from(to));
    let (start, end) = (u64::from(n) * to, (u64::from(n) + 1) * to);
    let mut at = start / from;
    while at * from < end {
        each(at as usize, end.min((at + 1) * from) - start.max(at * from));
        at += 1;
    }
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
