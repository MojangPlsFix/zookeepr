//! A terminal's pictures for the core that takes over: strings of a kind of our own before the repaint, which holds the
//! stamps. A core without pictures reads past them, as past every string it does not know.

use serde::{Deserialize, Serialize};
use zookeepr_proto::base64;
use zookeepr_proto::picture::{PictureFormat, PictureKey};
use zookeepr_vt::{Terminal, Unfinished};

use super::command::{self, Picture};
use super::{Pictures, State, store};
use crate::core::holder_proto::{MAX_PAYLOAD, Screen};

/// The room a handover leaves for what is known of the pictures beside them: the most images and places of both screens.
const STATE_ROOM: usize = 2 << 20;
/// The most a [`Screen`]'s paint takes in a frame: its size stands in front.
const PAINT_MAX: usize = MAX_PAYLOAD - 4;

/// What the next core needs of a terminal: its pictures, and the repaint of `vt` with as much of the history as fits. Never
/// more than a frame to the holder takes: it would leave the core for that, and with it every other terminal's handover
/// would be lost. `None` where not even the screen fits: that terminal comes back from its last output.
pub fn screen(vt: &Terminal, pictures: &Pictures) -> Option<Screen> {
    let paint = vt.repaint_within(PAINT_MAX - STATE_ROOM).ok()??;
    // Last before the paint: a core that does not know this record reads none behind it.
    let mut painted = Vec::new();
    write(&mut painted, &Record::MouseOrder, &[]);
    painted.extend(paint.bytes);
    let mut bytes = pictures.hand_over(vt, PAINT_MAX - painted.len());
    bytes.extend(painted);
    Some(Screen {
        cols: paint.cols,
        rows: paint.rows,
        paint: bytes,
    })
}

/// How such a string begins, and its end: `ESC _ zkpicture; <data as base64> ; <what they are as JSON> ESC \`.
const START: &[u8] = b"\x1b_zkpicture;";
const END: &[u8] = b"\x1b\\";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Record {
    Picture {
        key: PictureKey,
        format: PictureFormat,
        width: u32,
        height: u32,
    },
    /// The rest, with what came of an unfinished picture.
    State(Box<State>),
    /// A command whose end has not come.
    Unfinished { too_long: bool, closing: bool },
    /// The paint behind this ends with the mouse modes in force. The cores up to alpha 7 wrote them by their numbers.
    MouseOrder,
}

fn write(out: &mut Vec<u8>, record: &Record, data: &[u8]) {
    let Ok(json) = serde_json::to_vec(record) else {
        return;
    };
    out.extend_from_slice(START);
    out.extend_from_slice(base64::encode(data).as_bytes());
    out.push(b';');
    out.extend(json);
    out.extend_from_slice(END);
}

/// The first record of `bytes`, its data and what follows it.
fn read(bytes: &[u8]) -> Option<(Record, Vec<u8>, &[u8])> {
    let rest = bytes.strip_prefix(START)?;
    let data = rest.iter().position(|&b| b == b';')?;
    let end = rest.windows(2).skip(data).position(|two| two == END)? + data;
    let mut decoded = Vec::new();
    let whole = base64::decode_onto(&rest[..data], &mut decoded);
    let record = serde_json::from_slice(&rest[data + 1..end]).ok().filter(|_| whole)?;
    Some((record, decoded, &rest[end + END.len()..]))
}

impl Pictures {
    /// What the next core needs before `vt`'s repaint, in at most `max` bytes: of the pictures the last used ones, as many
    /// as fit.
    pub fn hand_over(&self, vt: &Terminal, max: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut known = false;
        // Without what came so far of a picture, if there is no room for it: the rest of it is read past, not printed.
        for whole in [true, false] {
            out.clear();
            if let Some(unfinished) = vt.unfinished() {
                let record = Record::Unfinished {
                    too_long: unfinished.too_long || !whole,
                    closing: unfinished.closing,
                };
                let keys = unfinished.bytes.len().min(command::KEYS_MAX);
                let bytes = if whole {
                    &unfinished.bytes
                } else {
                    &unfinished.bytes[..keys]
                };
                write(&mut out, &record, bytes);
            }
            let command = out.len();
            if self.state != Pictures::new().state {
                let mut state = self.state.clone();
                let mut data = Vec::new();
                if let Some(loading) = &mut state.loading {
                    if whole {
                        data = std::mem::take(&mut loading.data);
                    } else {
                        loading.refused = Some(command::TOO_LARGE.into());
                    }
                }
                write(&mut out, &Record::State(Box::new(state)), &data);
            }
            known = out.len() <= max;
            if known {
                break;
            }
            // At the least the command.
            out.truncate(if command > max { 0 } else { command });
        }
        if !known {
            return out;
        }
        for (key, picture) in store().of(self.terminal) {
            let record = Record::Picture {
                key,
                format: picture.format,
                width: picture.width,
                height: picture.height,
            };
            let before = out.len();
            write(&mut out, &record, &picture.data);
            if out.len() > max {
                out.truncate(before);
            }
        }
        out
    }

    /// Takes over what [`Pictures::hand_over`] wrote and writes the repaint after it to `vt`.
    pub fn take_over(&mut self, vt: &mut Terminal, mut bytes: &[u8]) {
        let mut command = None;
        let mut mouse_ordered = false;
        let mut pictures = Vec::new();
        while let Some((record, data, rest)) = read(bytes) {
            bytes = rest;
            match record {
                Record::Picture {
                    key,
                    format,
                    width,
                    height,
                } => {
                    let picture = Picture {
                        format,
                        width,
                        height,
                        data,
                    };
                    pictures.push((key, picture));
                }
                Record::State(state) => {
                    self.state = *state;
                    if let Some(loading) = &mut self.state.loading {
                        loading.data = data;
                    }
                }
                Record::Unfinished { too_long, closing } => {
                    command = Some(Unfinished {
                        bytes: data,
                        too_long,
                        closing,
                    });
                }
                Record::MouseOrder => mouse_ordered = true,
            }
        }
        // The last used came first.
        let mut store = store();
        for (key, picture) in pictures.into_iter().rev() {
            store.put(self.terminal, key, picture);
        }
        drop(store);
        if mouse_ordered {
            vt.write(bytes);
        } else {
            write_unordered(vt, bytes);
        }
        if let Some(command) = command {
            vt.resume_unfinished(command);
        }
        self.seen[usize::from(vt.is_alt_screen().unwrap_or(false))] = vt.stamps_generation();
        self.count(vt);
    }
}

/// Writes a paint that has the mouse modes by their numbers to `vt`. Of a format with 1006 and one with 1015 the last one set
/// counts, which was lost: a program that sets both, as btop does, falls back to 1015 and sets 1006 last.
fn write_unordered(vt: &mut Terminal, paint: &[u8]) {
    const SGR: &[u8] = b"\x1b[?1006h";
    const URXVT: &[u8] = b"\x1b[?1015h";
    let find = |bytes: &[u8], mode: &[u8]| bytes.windows(mode.len()).position(|at| at == mode);
    let mut rest = paint;
    if find(paint, SGR).is_some() {
        while let Some(at) = find(rest, URXVT) {
            let (before, after) = rest.split_at(at + URXVT.len());
            vt.write(before);
            vt.write(SGR);
            rest = after;
        }
    }
    vt.write(rest);
}

/// Whether output that starts anywhere starts inside a graphics command: its data run on to the string's end. They would
/// be read as text.
pub fn starts_inside(output: &[u8]) -> bool {
    let data = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b',' | b';');
    match output.iter().position(|b| !data(b)) {
        Some(end) => output[end..].starts_with(END),
        None => output.len() >= 4096,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{IMAGES_MAX, Image, InText, STAMP_PLACES_MAX, Shown};
    use super::*;

    /// The mouse modes that `vt` paints, in that order, until the last one, which is in force.
    fn mouse_modes(vt: &Terminal) -> Vec<String> {
        let paint = vt.repaint_final(0).expect("a repaint").bytes;
        let paint = String::from_utf8_lossy(&paint).into_owned();
        let modes = paint.split("\x1b[?").filter_map(|part| part.split_once('h'));
        let modes = modes.map(|(mode, _)| mode.to_owned());
        modes.filter(|mode| ["1006", "1015"].contains(&mode.as_str())).collect()
    }

    fn taken_over(paint: &[u8]) -> Terminal {
        let mut vt = Terminal::new(20, 8, zookeepr_vt::Hooks::new()).expect("a terminal");
        Pictures::new().take_over(&mut vt, paint);
        vt
    }

    #[test]
    fn the_mouse_format_set_last_goes_on_in_the_next_core() {
        for (set, last) in [
            ("\x1b[?1015h\x1b[?1006h", Some("1006")),
            ("\x1b[?1006h\x1b[?1015h", Some("1015")),
            ("\x1b[?1015h", Some("1015")),
            ("", None),
        ] {
            let mut vt = Terminal::new(20, 8, zookeepr_vt::Hooks::new()).expect("a terminal");
            vt.write(set.as_bytes());
            let handed = screen(&vt, &Pictures::new()).expect("it fits");
            let next = taken_over(&handed.paint);
            assert_eq!(mouse_modes(&next).last().map(String::as_str), last, "{set:?}");
            assert_eq!(mouse_modes(&next), mouse_modes(&vt), "{set:?}");
        }
    }

    /// A core up to alpha 7 painted them by their numbers, whichever was set last. The output goes on inside a sequence.
    #[test]
    fn of_an_older_core_1006_counts_where_1015_is_on_too() {
        for (paint, last) in [
            (&b"\x1b[?1002h\x1b[?1006h\x1b[?1015htext\x1b[3"[..], "1006"),
            (
                b"\x1b[?1006h\x1b[?1015h\x1b[?1049h\x1b[?1006h\x1b[?1015htext\x1b[3",
                "1006",
            ),
            (b"\x1b[?1015htext\x1b[3", "1015"),
            (b"\x1b[?1006htext\x1b[3", "1006"),
        ] {
            let mut next = taken_over(paint);
            next.write(b"1mX");
            assert_eq!(mouse_modes(&next).last().map(String::as_str), Some(last), "{paint:?}");
            assert_eq!(next.read_text(9).expect("text").trim(), "textX", "{paint:?}");
        }
    }

    #[test]
    fn a_paint_as_large_as_it_may_be_is_a_frame_as_large_as_it_may_be() {
        let screen = Screen {
            cols: 1,
            rows: 1,
            paint: vec![0; PAINT_MAX],
        };
        assert_eq!(screen.encode().len(), MAX_PAYLOAD);
    }

    /// Beside the largest repaint there is room for the most images and places a terminal has, their numbers as long as can be.
    #[test]
    fn what_is_known_of_pictures_fits() {
        let mut pictures = Pictures::new();
        let (long, n) = (u32::MAX, u64::MAX);
        for on in &mut pictures.state.screens {
            for id in 0..IMAGES_MAX as u32 {
                let image = Image {
                    key: PictureKey([255; 16]),
                    width: long,
                    height: long,
                    number: long,
                    unnamed: false,
                    order: n,
                };
                on.images.insert(long - id, image);
            }
            for id in 0..STAMP_PLACES_MAX as u32 {
                let shown = Shown {
                    image: long,
                    placement: long,
                    order: n,
                    bytes: long,
                };
                on.stamps.insert(long - id, shown);
            }
        }
        let mut vt = Terminal::new(20, 8, zookeepr_vt::Hooks::new()).expect("a terminal");
        vt.enable_pictures().expect("pictures");
        let most = pictures.hand_over(&vt, usize::MAX).len();
        assert!(most < STATE_ROOM, "{most}");
        for on in &mut pictures.state.screens {
            on.stamps.clear();
            let place = InText {
                image: long,
                placement: long,
                order: n,
            };
            on.in_text = vec![place; STAMP_PLACES_MAX];
        }
        assert!(pictures.hand_over(&vt, usize::MAX).len() < STATE_ROOM);
    }
}
