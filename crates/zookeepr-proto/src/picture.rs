//! Pictures in a terminal (user, 2026-12-25): what the core and the app say to each other about them.
//!
//! The core keeps a picture as the program sent it and puts a *stamp* into the byte stream in its place: a kitty graphics
//! image of a few pixels whose bytes name the picture and say which part of it shows how large ([`Stamp`]). libghostty
//! tracks the stamp as it would the picture (scrolling, reflow, deleting), in the core and in the app's mirror, and the
//! app asks for the picture itself ([`TERMINAL_PICTURE`]) when it has to draw it. So the stream and a repaint stay small,
//! and no program's image data reaches a parser that would unpack it.

use serde::{Deserialize, Serialize};

use crate::base64;
use crate::ids::TerminalId;

/// `terminal.picture` [`TerminalPicture`] → [`PicturePart`]: the next bytes of a picture a terminal shows. `not_available` once
/// the core dropped it. Also the `welcome.features` entry of a daemon that has pictures.
pub const TERMINAL_PICTURE: &str = "terminal.picture";

/// The most bytes of one picture as the program sent it, without the base64 around it: a 4K screen of plain pixels.
pub const PICTURE_MAX_BYTES: usize = 32 << 20;
/// The most pixels along one side of a picture (kitty's own limit).
pub const PICTURE_MAX_SIDE: u32 = 10_000;
/// The most pixels of a picture.
pub const PICTURE_MAX_PIXELS: u64 = 40_000_000;
/// The most bytes one [`PicturePart`] holds, decoded: what the user types passes between two of them.
pub const PICTURE_PART_MAX: usize = 64 << 10;
/// The most cells a picture spans in one direction.
pub const PICTURE_MAX_CELLS: u32 = 2_000;

/// What a picture is known by: the start of the SHA-256 over its kind, size and bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PictureKey(pub [u8; 16]);

impl PictureKey {
    fn parse(text: &str) -> Option<PictureKey> {
        let digit = |c: u8| char::from(c).to_digit(16).map(|d| d as u8);
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if !rest.is_empty() || pairs.len() != 16 {
            return None;
        }
        let mut key = [0; 16];
        for (byte, [high, low]) in key.iter_mut().zip(pairs) {
            *byte = digit(*high)? * 16 + digit(*low)?;
        }
        Some(PictureKey(key))
    }
}

impl std::fmt::Display for PictureKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl Serialize for PictureKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PictureKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        PictureKey::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("not a picture's key: {text:?}")))
    }
}

/// How a picture's bytes are to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureFormat {
    Png,
    /// Three bytes a pixel, row by row.
    Rgb,
    /// Four bytes a pixel, the alpha not multiplied in.
    Rgba,
    /// [`PictureFormat::Rgb`] in a zlib stream.
    RgbZlib,
    /// [`PictureFormat::Rgba`] in a zlib stream.
    RgbaZlib,
    /// One of a newer daemon: the picture cannot be shown.
    #[serde(other)]
    Unknown,
}

/// `terminal.picture` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalPicture {
    pub id: TerminalId,
    pub key: PictureKey,
    /// Bytes the app has already.
    #[serde(default)]
    pub from: u32,
}

/// `terminal.picture` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PicturePart {
    pub format: PictureFormat,
    pub width: u32,
    pub height: u32,
    /// Of the whole picture, in bytes.
    pub size: u32,
    /// Its bytes from `from` on as padded base64, at most [`PICTURE_PART_MAX`] decoded.
    pub data: String,
}

/// Parts of a cell in the lengths of a [`Stamp`].
pub const CELL_PARTS: u32 = 1024;

const MAGIC: [u8; 4] = *b"zkp1";
const STAMP_LEN: usize = 60;
/// Bytes of a stamp's pixel (RGB).
const PIXEL: usize = 3;

/// A picture's place, as its bytes stand in the pixels of a stamp image one pixel wide and a whole number of pixels per
/// row of cells high, so that libghostty's cropping of the stamp says which rows are left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub key: PictureKey,
    /// The picture's size in pixels.
    pub width: u32,
    pub height: u32,
    /// The part of it that shows, in its pixels: x, y, width, height.
    pub source: [u32; 4],
    /// The size it is drawn at, in [`CELL_PARTS`] of a cell.
    pub size: [u32; 2],
    /// How far it starts right of and below its first cell's corner, in [`CELL_PARTS`].
    pub offset: [u16; 2],
    /// The rows of cells it takes; 0 for one whose place the text gives (placeholders).
    pub rows: u32,
}

/// The height in pixels of the stamp for `rows` rows.
fn stamp_height(rows: u32) -> usize {
    let rows = rows.max(1) as usize;
    rows * STAMP_LEN.div_ceil(PIXEL).div_ceil(rows)
}

impl Stamp {
    /// The pixels of the stamp image.
    pub fn pixels(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(stamp_height(self.rows) * PIXEL);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&self.key.0);
        let sides = [self.width, self.height];
        for n in sides.iter().chain(&self.source).chain(&self.size) {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for n in self.offset {
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.extend_from_slice(&self.rows.to_le_bytes());
        out.resize(stamp_height(self.rows) * PIXEL, 0);
        out
    }

    /// The stamp in `pixels`; `None` for anything else and for one that names a part outside its picture.
    pub fn read(pixels: &[u8]) -> Option<Stamp> {
        let rest = pixels.strip_prefix(&MAGIC)?;
        let (key, rest) = rest.split_first_chunk::<16>()?;
        let word = |at: usize| Some(u32::from_le_bytes(*rest.get(at * 4..)?.first_chunk()?));
        let both = word(8)?;
        let stamp = Stamp {
            key: PictureKey(*key),
            width: word(0)?,
            height: word(1)?,
            source: [word(2)?, word(3)?, word(4)?, word(5)?],
            size: [word(6)?, word(7)?],
            offset: [both as u16, (both >> 16) as u16],
            rows: word(9)?,
        };
        let [x, y, w, h] = stamp.source;
        let inside = |from: u32, len: u32, side: u32| len > 0 && from.checked_add(len).is_some_and(|end| end <= side);
        (fits(stamp.width, stamp.height)
            && inside(x, w, stamp.width)
            && inside(y, h, stamp.height)
            && stamp.rows <= PICTURE_MAX_CELLS
            && pixels.len() == stamp_height(stamp.rows) * PIXEL)
            .then_some(stamp)
    }

    /// How many of the rows are cut off at the top, where the stamp shows from pixel row `from` on.
    pub fn rows_above(&self, from: u32) -> u32 {
        from / (stamp_height(self.rows) as u32 / self.rows.max(1))
    }
}

/// Whether a picture of `width` × `height` pixels is within the limits.
pub fn fits(width: u32, height: u32) -> bool {
    let side = 1..=PICTURE_MAX_SIDE;
    side.contains(&width) && side.contains(&height) && u64::from(width) * u64::from(height) <= PICTURE_MAX_PIXELS
}

/// Where a stamp goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// At the cursor, which stays: a viewer without pictures would not move it, so what moves it is plain text beside this.
    /// `crop`: the rows of its pixels that show (from, how many), where not all do.
    Cursor { z: i32, crop: Option<(u32, u32)> },
    /// Where the text has placeholders.
    Text,
}

/// The command that stores `pixels` ([`Stamp::pixels`]) as image `id`.
pub fn store(id: u32, pixels: &[u8]) -> Vec<u8> {
    let height = pixels.len() / PIXEL;
    format!(
        "\x1b_Ga=t,q=2,f=24,s=1,v={height},i={id};{}\x1b\\",
        base64::encode(pixels)
    )
    .into_bytes()
}

/// The command that places image `id` as its placement `placement` on `cols` × `rows` cells.
pub fn place(id: u32, placement: u32, cols: u32, rows: u32, place: Place) -> Vec<u8> {
    let mut out = format!("\x1b_Ga=p,q=2,i={id},p={placement},c={cols},r={rows}");
    match place {
        Place::Cursor { z, crop } => {
            if z != 0 {
                out += &format!(",z={z}");
            }
            if let Some((from, len)) = crop {
                out += &format!(",y={from},h={len}");
            }
            out += ",C=1";
        }
        Place::Text => out += ",U=1",
    }
    out += "\x1b\\";
    out.into_bytes()
}

/// The command that deletes image `id` with its placements.
pub fn delete(id: u32) -> Vec<u8> {
    format!("\x1b_Ga=d,q=2,d=I,i={id}\x1b\\").into_bytes()
}

/// The command that deletes placement `placement` of image `id`, which stays stored.
pub fn delete_placement(id: u32, placement: u32) -> Vec<u8> {
    format!("\x1b_Ga=d,q=2,d=i,i={id},p={placement}\x1b\\").into_bytes()
}

/// How many of the newest pictures on exactly one place stay. A program that draws an animation this way leaves every frame
/// behind; more than one stays for what shines through.
pub const LAYERS_MAX: usize = 4;
/// How many places later a frame on offer ([`layers_gone`]) is too old: a newer one takes its turn.
pub const OFFER_MAX: u64 = 256;

/// How far a viewer has read a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// Its first bytes.
    Begun,
    /// All of it.
    Done,
}

/// One of the pictures on exactly the same place: when it came, and how far it was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub order: u64,
    pub read: Option<Read>,
}

impl From<(u64, Option<Read>)> for Layer {
    fn from((order, read): (u64, Option<Read>)) -> Layer {
        Layer { order, read }
    }
}

/// Which of `layers`, the oldest first, go when one more comes as number `order`.
///
/// The rule by which an animation shows on a link of any speed. **Of the pictures on one place the newest [`LAYERS_MAX`] stay,
/// and beside them the last two that were read, the one being read, and one on offer: the oldest that is newer than those.**
/// So what a viewer began it can finish, what it shows stays until the next one is there, and when a frame is gone before the
/// viewer's word for it arrives, there is one that waits. The viewer's half is at the app's `vm::pictures`.
pub fn layers_gone(layers: &[Layer], order: u64) -> Vec<usize> {
    let old = layers.len().saturating_sub(LAYERS_MAX - 1);
    let read = |read: Read| (0..layers.len()).rev().filter(move |&n| layers[n].read == Some(read));
    let done: Vec<usize> = read(Read::Done).take(2).collect();
    let begun = read(Read::Begun).next().filter(|begun| Some(begun) > done.first());
    let last = begun.or(done.first().copied());
    let newer = last.map_or(0, |last| last + 1);
    let offer = (newer..old).find(|&n| order - layers[n].order <= OFFER_MAX);
    let stays = |n: &usize| done.contains(n) || [begun, offer].contains(&Some(*n));
    (0..old).filter(|n| !stays(n)).collect()
}

/// The longest command of a stamp, between its `G` and its end.
pub const STAMP_COMMAND_MAX: usize = 16 << 10;

/// The most places the core gives stamps on one screen and its scrollback; the oldest go. libghostty walks all of them for each
/// new one.
pub const STAMP_PLACES_MAX: usize = 4096;

/// What a command of a stamp does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampCommand {
    /// It stores the image of this number.
    Store(u32),
    Place,
    Delete,
}

/// What `command` (what stands between the `G` and the end) does if it can be one of a stamp's: it stores plain pixels of
/// this one command under a number, places or deletes. Everything else is a program's and never reaches libghostty:
/// compressed data, data in parts, files and animations.
pub fn stamp_command(command: &[u8]) -> Option<StampCommand> {
    if command.len() > STAMP_COMMAND_MAX {
        return None;
    }
    let control = command.split(|&b| b == b';').next().unwrap_or_default();
    let mut action = None;
    let (mut plain, mut id) = (false, 0);
    for pair in control.split(|&b| b == b',') {
        let [key, b'=', value @ ..] = pair else { return None };
        match (key, value) {
            (b'a', [b't' | b'p' | b'd']) => action = value.first().copied(),
            (b'f', b"24") => plain = true,
            (b'i', _) => id = std::str::from_utf8(value).ok()?.parse().ok()?,
            (b'q' | b's' | b'v' | b'p' | b'c' | b'r' | b'z' | b'y' | b'h' | b'x' | b'C' | b'U' | b'd', _) => {}
            _ => return None,
        }
    }
    match action? {
        b't' => (plain && id > 0).then_some(StampCommand::Store(id)),
        b'p' => Some(StampCommand::Place),
        _ => Some(StampCommand::Delete),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layers_that_go() {
        let (no, begun, done) = (None, Some(Read::Begun), Some(Read::Done));
        let gone = |reads: &[Option<Read>], order: u64| {
            let layer = |(n, &read): (usize, _)| Layer { order: n as u64, read };
            layers_gone(&reads.iter().enumerate().map(layer).collect::<Vec<_>>(), order)
        };
        for (reads, goes) in [
            (&[][..], &[][..]),
            (&[no, no, no], &[]),
            // Nobody reads: one is on offer, and the one after it goes.
            (&[no, no, no, no], &[]),
            (&[no, no, no, no, no], &[1]),
            // The one being read, and what is newer than it on offer.
            (&[begun, no, no, no, no], &[]),
            (&[begun, no, no, no, no, no], &[2]),
            (&[no, begun, no, no, no, no], &[0]),
            // The last two that were read; one begun before them is given up.
            (&[done, done, done, no, no, no, no], &[0]),
            (&[done, begun, done, no, no, no, no, no], &[1, 4]),
            (&[done, done, begun, no, no, no, no], &[]),
            // Among the newest: what is older than those is of no use.
            (&[no, no, no, done, no], &[0, 1]),
            (&[done, no, no, begun, no], &[1]),
            (&[done, done, no, done, no], &[0]),
        ] {
            assert_eq!(gone(reads, reads.len() as u64), goes, "{reads:?}");
        }
        assert_eq!(gone(&[no; 4], OFFER_MAX), [0usize; 0]);
        assert_eq!(gone(&[no; 4], OFFER_MAX + 1), [0]);
        assert_eq!(gone(&[no; 5], OFFER_MAX + 1), [0], "the next one is on offer");
    }

    /// The limits the decision names ("Pictures in the terminals").
    #[test]
    fn the_limits_are_the_ones_decided() {
        assert_eq!((PICTURE_MAX_BYTES, PICTURE_PART_MAX), (33_554_432, 65_536));
        assert!(fits(10_000, 4_000) && !fits(10_000, 4_001) && !fits(10_001, 1) && !fits(0, 1));
    }

    const KEY: PictureKey = PictureKey([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 0xff]);

    fn stamp(rows: u32) -> Stamp {
        Stamp {
            key: KEY,
            width: 640,
            height: 480,
            source: [1, 2, 639, 478],
            size: [10 * CELL_PARTS + 7, 3 * CELL_PARTS],
            offset: [512, 1023],
            rows,
        }
    }

    #[test]
    fn a_stamp_reads_back_at_every_height() {
        for rows in [0, 1, 3, 19, 20, 21, 700, PICTURE_MAX_CELLS] {
            let pixels = stamp(rows).pixels();
            assert_eq!(Stamp::read(&pixels), Some(stamp(rows)), "{rows} rows");
            assert_eq!(pixels.len() % 3, 0);
            assert_eq!(
                (pixels.len() / 3) % rows.max(1) as usize,
                0,
                "whole pixels a row: {rows}"
            );
            let command = store(7, &pixels);
            let size = format!("s=1,v={},", pixels.len() / 3);
            assert!(
                command.windows(size.len()).any(|part| part == size.as_bytes()),
                "{size}"
            );
            assert_eq!(
                stamp_command(&command[3..command.len() - 2]),
                Some(StampCommand::Store(7)),
                "{rows} rows"
            );
        }
    }

    #[test]
    fn the_rows_above_follow_the_crop() {
        // Seven pixels a row, three rows.
        assert_eq!(stamp(3).pixels().len(), 63);
        assert_eq!([0, 7, 14].map(|from| stamp(3).rows_above(from)), [0, 1, 2]);
        assert_eq!(stamp(700).rows_above(699), 699);
        assert_eq!(stamp(0).rows_above(0), 0);
    }

    #[test]
    fn what_is_no_stamp_is_not_read() {
        let good = stamp(3);
        for bad in [
            Stamp { width: 0, ..good },
            Stamp { width: 10_001, ..good },
            Stamp {
                width: 10_000,
                height: 4_001,
                source: [0, 0, 1, 1],
                ..good
            },
            Stamp {
                source: [2, 2, 639, 478],
                ..good
            },
            Stamp {
                source: [1, 3, 639, 478],
                ..good
            },
            Stamp {
                source: [1, u32::MAX, 639, 478],
                ..good
            },
            Stamp {
                source: [1, 2, 0, 478],
                ..good
            },
            Stamp {
                source: [1, 2, 639, 0],
                ..good
            },
            Stamp {
                rows: PICTURE_MAX_CELLS + 1,
                ..good
            },
        ] {
            assert_eq!(Stamp::read(&bad.pixels()), None, "{bad:?}");
        }
        let largest = Stamp {
            width: 10_000,
            height: 4_000,
            ..good
        };
        assert_eq!(Stamp::read(&largest.pixels()), Some(largest));
        let mut pixels = good.pixels();
        assert_eq!(Stamp::read(&pixels[..pixels.len() - 3]), None, "cut");
        assert_eq!(Stamp::read(&pixels[..30]), None);
        pixels[0] = b'x';
        assert_eq!(Stamp::read(&pixels), None);
        assert_eq!(Stamp::read(&[]), None);
    }

    #[test]
    fn the_commands_of_a_stamp() {
        let at = |z, crop| place(9, 1, 4, 2, Place::Cursor { z, crop });
        assert_eq!(at(0, None), b"\x1b_Ga=p,q=2,i=9,p=1,c=4,r=2,C=1\x1b\\");
        assert_eq!(
            at(-3, Some((7, 14))),
            b"\x1b_Ga=p,q=2,i=9,p=1,c=4,r=2,z=-3,y=7,h=14,C=1\x1b\\"
        );
        assert_eq!(
            place(9, 0, 4, 2, Place::Text),
            b"\x1b_Ga=p,q=2,i=9,p=0,c=4,r=2,U=1\x1b\\"
        );
        assert_eq!(delete(9), b"\x1b_Ga=d,q=2,d=I,i=9\x1b\\");
        assert_eq!(delete_placement(9, 3), b"\x1b_Ga=d,q=2,d=i,i=9,p=3\x1b\\");
        let commands = [
            at(-3, Some((7, 14))),
            place(9, 0, 4, 2, Place::Text),
            delete(9),
            delete_placement(9, 3),
        ];
        let (place, delete) = (Some(StampCommand::Place), Some(StampCommand::Delete));
        for (command, does) in commands.iter().zip([place, place, delete, delete]) {
            assert_eq!(stamp_command(&command[3..command.len() - 2]), does);
        }
    }

    #[test]
    fn a_programs_own_commands_are_no_stamps() {
        for bad in [
            &b""[..],
            b"a=T,f=24,s=1,v=1;AAAA",
            b"a=t,f=24,s=1,v=1,i=1,o=z;AAAA",
            b"a=t,f=24,s=1,v=1,i=1,m=1;AAAA",
            b"a=t,f=24,s=1,v=1,i=1,t=f;AAAA",
            b"a=t,f=100,i=1;AAAA",
            b"a=t,s=1,v=1,i=1;AAAA",
            // Without a number nothing could ever delete it.
            b"a=t,f=24,s=1,v=1;AAAA",
            b"a=t,f=24,s=1,v=1,i=0;AAAA",
            b"a=t,f=24,s=1,v=1,i=x;AAAA",
            b"a=f,f=24,s=1,v=1;AAAA",
            b"a=a,i=1",
            b"a=q,i=1,f=24;AAAA",
            b"f=24,s=1,v=1;AAAA",
            b"m=0;AAAA",
            b"a=p,i=1,P=2",
            b"a=pp,i=1",
            b"a,i=1",
        ] {
            assert_eq!(stamp_command(bad), None, "{:?}", String::from_utf8_lossy(bad));
        }
        let long = [&b"a=t,f=24,i=1;"[..], &vec![b'A'; STAMP_COMMAND_MAX - 13]].concat();
        assert_eq!(stamp_command(&long), Some(StampCommand::Store(1)));
        assert_eq!(stamp_command(&[&long[..], b"A"].concat()), None);
    }

    #[test]
    fn the_wire_shape() {
        let ask = serde_json::json!({"id": "t_00000001", "key": "000102030405060708090a0b0c0d0eff", "from": 5});
        let params: TerminalPicture = serde_json::from_value(ask.clone()).expect("params");
        assert_eq!((params.key, params.from), (KEY, 5));
        assert_eq!(serde_json::to_value(&params).expect("json"), ask);
        for bad in [
            "00",
            "zz0102030405060708090a0b0c0d0eff",
            "000102030405060708090a0b0c0d0eff00",
        ] {
            let ask = serde_json::json!({"id": "t_00000001", "key": bad});
            assert!(serde_json::from_value::<TerminalPicture>(ask).is_err(), "{bad}");
        }
        let part = PicturePart {
            format: PictureFormat::RgbaZlib,
            width: 2,
            height: 3,
            size: 4,
            data: "AAAA".into(),
        };
        let json = serde_json::json!({"format": "rgba_zlib", "width": 2, "height": 3, "size": 4, "data": "AAAA"});
        assert_eq!(serde_json::to_value(part).expect("json"), json);
    }
}
