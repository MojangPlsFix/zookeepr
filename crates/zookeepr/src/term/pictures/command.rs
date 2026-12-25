//! One command of the kitty graphics protocol as a program wrote it, and the picture its data hold. Everything here is
//! untrusted: a command reads as numbers under one-letter keys, and data are looked at only as far as the picture's size
//! and the length that goes with it. Nothing is unpacked in the core.

use sha2::{Digest as _, Sha256};
use zookeepr_proto::picture::{PICTURE_MAX_BYTES, PictureFormat, PictureKey, fits};

/// The keys and values of a command, without its data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keys([Option<u32>; 58]);

/// The most bytes of keys that are read.
const KEYS_MAX: usize = 1 << 10;

fn slot(key: u8) -> Option<usize> {
    key.is_ascii_alphabetic().then(|| usize::from(key - b'A'))
}

impl Keys {
    /// The keys before the `;` of `command` and the data after it; `None` for what is no command.
    pub fn read(command: &[u8]) -> Option<(Keys, &[u8])> {
        let end = command.iter().position(|&b| b == b';').unwrap_or(command.len());
        let (keys, data) = command.split_at(end);
        if keys.len() > KEYS_MAX {
            return None;
        }
        let mut out = Keys([None; 58]);
        for pair in keys.split(|&b| b == b',').filter(|pair| !pair.is_empty()) {
            let split = pair.iter().position(|&b| b == b'=')?;
            let (key, value) = (&pair[..split], &pair[split + 1..]);
            // Longer names are of a newer protocol.
            let &[key] = key else { continue };
            let Some(slot) = slot(key) else { continue };
            out.0[slot] = Some(match value {
                [letter] if !letter.is_ascii_digit() => u32::from(*letter),
                _ => number(key, value)?,
            });
        }
        Some((out, data.strip_prefix(b";").unwrap_or_default()))
    }

    /// The value of `key`; 0 where it was not given, the protocol's default of nearly all.
    pub fn get(&self, key: u8) -> u32 {
        self.given(key).unwrap_or(0)
    }

    pub fn given(&self, key: u8) -> Option<u32> {
        slot(key).and_then(|slot| self.0[slot])
    }

    /// The value of a key that may be negative.
    pub fn signed(&self, key: u8) -> i32 {
        self.get(key).cast_signed()
    }

    /// The letter `key` has.
    pub fn letter(&self, key: u8, default: u8) -> u8 {
        self.given(key)
            .map_or(default, |value| u8::try_from(value).unwrap_or_default())
    }
}

/// `value` as a 32-bit number; the bits of a signed one for the keys that have a sign.
fn number(key: u8, value: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(value).ok()?;
    if matches!(key, b'z' | b'H' | b'V') {
        text.parse::<i32>().ok().map(i32::cast_unsigned)
    } else {
        text.parse().ok()
    }
}

/// Why a command is refused, as the protocol's answer says it.
pub type Refusal = &'static str;

pub const NO_ID: Refusal = "EINVAL: image id or number required";
pub const BOTH_IDS: Refusal = "EINVAL: image id and number are mutually exclusive";
pub const MEDIUM: Refusal = "EINVAL: only direct data is supported";
pub const FORMAT: Refusal = "EINVAL: unsupported format";
pub const SIZE_NEEDED: Refusal = "EINVAL: width and height required";
pub const TOO_LARGE: Refusal = "EFBIG: the picture is too large";
pub const TOO_SHORT: Refusal = "ENODATA: insufficient image data";
pub const BAD_DATA: Refusal = "EINVAL: invalid image data";
pub const NOT_FOUND: Refusal = "ENOENT: no such image";
pub const NOTHING_SHOWS: Refusal = "EINVAL: nothing of the image shows";
pub const RELATIVE: Refusal = "EINVAL: relative placements are not supported";
pub const ANIMATION: Refusal = "EINVAL: animations are not supported";

/// A picture as the program sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub format: PictureFormat,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Picture {
    /// The picture that `data`, sent under `keys`, holds.
    pub fn read(keys: &Keys, mut data: Vec<u8>) -> Result<Picture, Refusal> {
        if data.len() > PICTURE_MAX_BYTES {
            return Err(TOO_LARGE);
        }
        let zlib = match keys.letter(b'o', 0) {
            0 => false,
            b'z' => true,
            _ => return Err(FORMAT),
        };
        let format = match (keys.given(b'f').unwrap_or(32), zlib) {
            (100, false) => PictureFormat::Png,
            (24, false) => PictureFormat::Rgb,
            (24, true) => PictureFormat::RgbZlib,
            (32, false) => PictureFormat::Rgba,
            (32, true) => PictureFormat::RgbaZlib,
            _ => return Err(FORMAT),
        };
        let (width, height) = if format == PictureFormat::Png {
            png_size(&data)?
        } else {
            (keys.get(b's'), keys.get(b'v'))
        };
        if width == 0 || height == 0 {
            return Err(SIZE_NEEDED);
        }
        if !fits(width, height) {
            return Err(TOO_LARGE);
        }
        let pixels = width as usize * height as usize;
        match format {
            PictureFormat::Rgb | PictureFormat::Rgba => {
                let len = pixels * if format == PictureFormat::Rgb { 3 } else { 4 };
                if data.len() < len {
                    return Err(TOO_SHORT);
                }
                data.truncate(len);
            }
            // The app finds out whether it holds as much as it says; a stream that can hold none is refused here.
            PictureFormat::RgbZlib | PictureFormat::RgbaZlib => zlib_header(&data)?,
            PictureFormat::Png | PictureFormat::Unknown => {}
        }
        data.shrink_to_fit();
        Ok(Picture {
            format,
            width,
            height,
            data,
        })
    }

    pub fn key(&self) -> PictureKey {
        let mut hash = Sha256::new();
        hash.update([self.format as u8]);
        hash.update(self.width.to_le_bytes());
        hash.update(self.height.to_le_bytes());
        hash.update(&self.data);
        let mut key = [0; 16];
        key.copy_from_slice(&hash.finalize()[..16]);
        PictureKey(key)
    }
}

/// The two bytes a zlib stream starts with: deflate, and their sum (RFC 1950).
fn zlib_header(data: &[u8]) -> Result<(), Refusal> {
    match *data {
        [method, flags, _, ..] if method & 0xf == 8 && (u16::from(method) << 8 | u16::from(flags)) % 31 == 0 => Ok(()),
        [_, _, _, ..] => Err(BAD_DATA),
        _ => Err(TOO_SHORT),
    }
}

/// The size a PNG says it has, once its chunks are there through the last one.
fn png_size(data: &[u8]) -> Result<(u32, u32), Refusal> {
    let mut rest = data.strip_prefix(b"\x89PNG\r\n\x1a\n").ok_or(BAD_DATA)?;
    let mut size = None;
    let mut pixels = false;
    loop {
        let (head, after) = rest.split_first_chunk::<8>().ok_or(TOO_SHORT)?;
        let [l0, l1, l2, l3, kind @ ..] = *head;
        let len = u32::from_be_bytes([l0, l1, l2, l3]) as usize;
        let body = after.get(..len).ok_or(TOO_SHORT)?;
        // The checksum.
        rest = after.get(len..).and_then(|rest| rest.get(4..)).ok_or(TOO_SHORT)?;
        match (&kind, size) {
            (b"IHDR", None) => {
                let (width, body) = body.split_first_chunk().ok_or(BAD_DATA)?;
                let (height, _) = body.split_first_chunk().ok_or(BAD_DATA)?;
                size = Some((u32::from_be_bytes(*width), u32::from_be_bytes(*height)));
            }
            // It comes first and once.
            (b"IHDR", Some(_)) | (_, None) => return Err(BAD_DATA),
            (b"IDAT", _) => pixels = true,
            (b"IEND", Some(size)) if pixels => return Ok(size),
            (b"IEND", _) => return Err(BAD_DATA),
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
pub(super) mod tests;
