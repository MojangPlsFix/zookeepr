//! A terminal's pictures for the core that takes over: strings of a kind of our own before the repaint, which holds the
//! stamps. A core without pictures reads past them, as past every string it does not know.

use serde::{Deserialize, Serialize};
use zookeepr_proto::base64;
use zookeepr_proto::picture::{PictureFormat, PictureKey};
use zookeepr_vt::{Terminal, Unfinished};

use super::command::Picture;
use super::{Pictures, State, store};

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
        if let Some(unfinished) = vt.unfinished() {
            let record = Record::Unfinished {
                too_long: unfinished.too_long,
                closing: unfinished.closing,
            };
            write(&mut out, &record, &unfinished.bytes);
        }
        if self.state != Pictures::new().state {
            let loading = self.state.loading.as_ref();
            let data = loading.map(|loading| &loading.data[..]).unwrap_or_default();
            write(&mut out, &Record::State(Box::new(self.state.clone())), data);
        }
        if out.len() > max {
            return Vec::new();
        }
        for (key, picture) in store().of(self.terminal) {
            // The base64 and the few numbers around it.
            if out.len() + picture.data.len() / 3 * 4 + 256 > max {
                continue;
            }
            let record = Record::Picture {
                key,
                format: picture.format,
                width: picture.width,
                height: picture.height,
            };
            write(&mut out, &record, &picture.data);
        }
        out
    }

    /// Takes over what [`Pictures::hand_over`] wrote and writes the repaint after it to `vt`.
    pub fn take_over(&mut self, vt: &mut Terminal, mut bytes: &[u8]) {
        let mut command = None;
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
            }
        }
        // The last used came first.
        let mut store = store();
        for (key, picture) in pictures.into_iter().rev() {
            store.put(self.terminal, key, picture);
        }
        drop(store);
        vt.write(bytes);
        if let Some(command) = command {
            vt.resume_unfinished(command);
        }
        self.seen[usize::from(vt.is_alt_screen().unwrap_or(false))] = vt.stamps_generation();
    }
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
