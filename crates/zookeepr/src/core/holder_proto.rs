//! The core ↔ PTY holder wire (PLAN §PTY holder): `[kind u8][terminal u32 LE][len u32 LE][payload]` over the
//! holder's private socket. Terminal bytes (input, output, tails, screens) are raw; control payloads are JSON. The
//! holder is the rarely-changing half, so the wire only ever grows: new fields carry `#[serde(default)]`, and a core
//! reads a holder of any build that speaks [`VERSION`]. Across versions three things never change: the frame header,
//! a `hello` with its `version` and `token`, and the holder's answer to a `hello` of another version, [`MISMATCH`]:
//! what it runs, so that core keeps those terminals out of auto-resume while the holder drains.
//!
//! Derived from herdr-core crates/herdr-core/src/holder_proto.rs, Apache-2.0; modified: a `token` in `hello`, the
//! terminal's name in `spawn`, OS strings as hex, screens and the handover's `screen`/`done`/`stored` frames.

use std::io::{self, Read};

use serde::{Deserialize, Serialize};

/// The wire version: checked in `hello` and `welcome`.
pub const VERSION: u32 = 1;

/// The largest payload either side accepts: a screen with its full history fits.
pub const MAX_PAYLOAD: usize = 64 << 20;

/// Bytes before the payload.
pub const HEADER: usize = 9;

// core → holder
/// [`Hello`]: claims the controller role (the newest `hello` wins).
pub const HELLO: u8 = 1;
/// [`Spawn`] of terminal `id`.
pub const SPAWN: u8 = 2;
/// Raw input for terminal `id`.
pub const INPUT: u8 = 3;
/// [`Size`] of terminal `id`.
pub const RESIZE: u8 = 4;
/// Hang terminal `id` up now; the holder kills what still runs after the grace.
pub const KILL: u8 = 5;
/// The core recorded terminal `id`'s end: the holder forgets it (and hangs up what still holds it).
pub const RELEASE: u8 = 6;
/// [`Goodbye`]: the core leaves (a planned restart) or stops everything.
pub const GOODBYE: u8 = 7;
/// [`Screen`] of terminal `id`: core → holder during a handover, holder → core in a welcome.
pub const SCREEN: u8 = 8;
/// The handover's screens are all sent.
pub const DONE: u8 = 9;
/// An older build: take no new terminals, exit once the last one is released.
pub const DRAIN: u8 = 10;
/// The core is done with this much of terminal `id`'s output (u32 LE, counted by [`cost`]): the holder keeps what it sent
/// and got no credit for below [`Hello::window`].
pub const CREDIT: u8 = 11;
/// Terminal `id`'s console forgets its screen but for the row of the cursor, which goes to the top ([`Welcome::clears`]).
pub const CLEAR: u8 = 12;
// holder → core
/// [`Welcome`], then a `TAIL` (and a `SCREEN` when [`Held::screen`]) per held terminal.
pub const WELCOME: u8 = 101;
/// The recent output of terminal `id` (from [`Held::raw_offset`]).
pub const TAIL: u8 = 102;
/// Output of terminal `id`.
pub const OUTPUT: u8 = 104;
/// [`Spawned`] terminal `id`.
pub const SPAWNED: u8 = 105;
/// [`SpawnFailed`] terminal `id`.
pub const SPAWN_FAILED: u8 = 106;
/// [`ExitMsg`] of terminal `id`, after its last output.
pub const EXITED: u8 = 107;
/// After a `goodbye`: the last frame of this controller's output.
pub const BYE: u8 = 108;
/// The handover's screens are kept for the next controller.
pub const STORED: u8 = 109;
/// Terminal `id`'s holder wrote the oldest unacknowledged `input` whole to its program: the core's writer sends the
/// next one only then, so a program that stops reading fills the core's input queue (D46 admission).
pub const WRITTEN: u8 = 110;
/// [`Mismatch`]: the answer to a `hello` of another [`VERSION`] (with the right token); the holder drains.
pub const MISMATCH: u8 = 111;

/// One frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    pub payload: Vec<u8>,
}

impl Frame {
    /// The JSON payload as `T`.
    pub fn parse<T: serde::de::DeserializeOwned>(&self) -> io::Result<T> {
        serde_json::from_slice(&self.payload).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
    }
}

/// What an `output` frame with `len` bytes takes of the window: at least 1 KiB, so the window also bounds how many frames
/// are under way.
pub fn cost(len: usize) -> usize {
    len.max(1 << 10)
}

/// Appends the header of a frame whose payload has `len` bytes.
pub fn header(kind: u8, id: u32, len: usize, out: &mut Vec<u8>) {
    out.push(kind);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&u32::try_from(len).unwrap_or(u32::MAX).to_le_bytes());
}

/// The bytes of one frame.
pub fn frame(kind: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    header(kind, id, payload.len(), &mut out);
    out.extend_from_slice(payload);
    out
}

/// The bytes of one frame with `msg` as its JSON payload.
pub fn json(kind: u8, id: u32, msg: &impl Serialize) -> Vec<u8> {
    // Every message here serializes: plain structs of strings, numbers and vectors.
    frame(kind, id, &serde_json::to_vec(msg).unwrap_or_default())
}

/// Reads one frame; `Ok(None)` at a clean end of stream (no byte of a next frame). A payload over [`MAX_PAYLOAD`] or
/// a stream that ends inside a frame is an error. A `screen` over it is skipped and comes without its payload: it costs
/// its terminal the exact screen, not every terminal of the holder its handover.
pub fn read(r: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut header = [0u8; HEADER];
    let mut got = 0;
    while got < HEADER {
        match r.read(&mut header[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => got += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    let id = u32::from_le_bytes([header[1], header[2], header[3], header[4]]);
    let len = u32::from_le_bytes([header[5], header[6], header[7], header[8]]) as usize;
    if len > MAX_PAYLOAD {
        if header[0] == SCREEN {
            if io::copy(&mut r.by_ref().take(len as u64), &mut io::sink())? < len as u64 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            return Ok(Some(Frame {
                kind: SCREEN,
                id,
                payload: Vec::new(),
            }));
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("holder frame of {len} bytes"),
        ));
    }
    let mut payload = vec![0; len];
    r.read_exact(&mut payload)?;
    Ok(Some(Frame {
        kind: header[0],
        id,
        payload,
    }))
}

/// `hello`: the claim of the controller role.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub version: u32,
    /// The secret the holder was started with (its record file, private to the user).
    pub token: String,
    /// The core's build (`<ver>+<hash8>`), for the holder's log.
    #[serde(default)]
    pub build: String,
    /// How much output of one terminal the core takes before it gives `credit` for it, so that a terminal it is slow
    /// with never holds up the socket the others share. None: a core that gives no credit; it is sent everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u32>,
}

/// `spawn`: what to start. OS strings travel as their bytes ([`crate::pty::os_bytes`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spawn {
    /// The terminal id the core knows it by: a later core finds its record by it.
    pub name: String,
    #[serde(with = "hex_list")]
    pub argv: Vec<Vec<u8>>,
    #[serde(with = "hex")]
    pub cwd: Vec<u8>,
    #[serde(with = "hex_pairs")]
    pub env: Vec<(Vec<u8>, Vec<u8>)>,
    pub cols: u16,
    pub rows: u16,
    /// A cell's width and height in pixels ([`crate::pty::Size::cell`]).
    #[serde(default)]
    pub cell: (u16, u16),
    /// The terminal already shows something above where the program starts ([`crate::pty::Pty::spawn_at`]).
    #[serde(default)]
    pub below: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    /// As [`Spawn::cell`].
    #[serde(default)]
    pub cell: (u16, u16),
}

/// How the controller leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goodbye {
    /// A planned restart: the programs keep running; the screens follow after `bye`.
    Handover,
    /// `core stop`: every program ends and the holder exits.
    Shutdown,
}

/// How the previous controller left the holder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Previous {
    /// There was none.
    #[default]
    None,
    /// It handed over: the screens are exact up to [`Held::saved_offset`].
    Handover,
    /// It went away without a handover (a crash, a kill, a failed handover).
    Crash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitMsg {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// `welcome`: who the holder is and what it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    pub version: u32,
    /// The holder's build (`<ver>+<hash8>`): another build than the core's drains.
    pub build: String,
    pub pid: u32,
    /// Random per holder process.
    pub instance: String,
    pub previous: Previous,
    /// It takes no new terminals and exits once the last one is released.
    #[serde(default)]
    pub draining: bool,
    pub terminals: Vec<Held>,
    /// It knows [`CLEAR`]; a holder of alpha 7 and before does not.
    #[serde(default)]
    pub clears: bool,
    /// Past every id the holder ever started, including one still starting for a controller that died (not in
    /// `terminals`): the core's ids start here ([`crate::core::holder::first_id`]).
    #[serde(default)]
    pub next_id: u32,
}

/// `mismatch`: a holder of another wire version that this core cannot control. Its terminals run on until they end
/// (it drains, then exits); the core neither shows nor resumes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mismatch {
    pub version: u32,
    #[serde(default)]
    pub build: String,
    /// The names of the terminals it runs.
    #[serde(default)]
    pub terminals: Vec<String>,
}

/// One terminal a holder runs; its `TAIL` (and `SCREEN`) frames follow the welcome in this order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: u32,
    pub name: String,
    pub pid: u32,
    pub cols: u16,
    pub rows: u16,
    /// As [`Spawn::cell`].
    #[serde(default)]
    pub cell: (u16, u16),
    /// Set once the program ended (its end was not released yet).
    pub exit: Option<ExitMsg>,
    /// Output position of the first byte of the tail.
    pub raw_offset: u64,
    /// Output position up to which the handed-over screen covers the output.
    pub saved_offset: u64,
    /// A handed-over screen follows the tail.
    pub screen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spawned {
    pub pid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnFailed {
    pub error: String,
}

/// An exact screen: the repaint of the core's VT and its size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    pub paint: Vec<u8>,
}

impl Screen {
    /// `[cols u16 LE][rows u16 LE][paint]`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.paint.len());
        out.extend_from_slice(&self.cols.to_le_bytes());
        out.extend_from_slice(&self.rows.to_le_bytes());
        out.extend_from_slice(&self.paint);
        out
    }

    /// The inverse of [`Screen::encode`]; `None` when the size is missing.
    pub fn decode(payload: &[u8]) -> Option<Screen> {
        let (size, paint) = payload.split_at_checked(4)?;
        Some(Screen {
            cols: u16::from_le_bytes([size[0], size[1]]),
            rows: u16::from_le_bytes([size[2], size[3]]),
            paint: paint.to_vec(),
        })
    }
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    out
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|[high, low]| Some((digit(*high)? << 4) + digit(*low)?))
        .collect()
}

fn bad_hex<E: serde::de::Error>(text: &str) -> E {
    E::custom(format!("not lowercase hex: {text:?}"))
}

/// Bytes as a lowercase hex string.
mod hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::to_hex(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        super::from_hex(&text).ok_or_else(|| super::bad_hex(&text))
    }
}

/// A list of byte strings as hex strings.
mod hex_list {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(list: &[Vec<u8>], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(list.iter().map(|bytes| super::to_hex(bytes)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<u8>>, D::Error> {
        Vec::<String>::deserialize(d)?
            .iter()
            .map(|text| super::from_hex(text).ok_or_else(|| super::bad_hex(text)))
            .collect()
    }
}

/// Key/value byte strings as pairs of hex strings.
mod hex_pairs {
    use serde::{Deserialize, Deserializer, Serializer};

    type Pairs = Vec<(Vec<u8>, Vec<u8>)>;

    pub fn serialize<S: Serializer>(pairs: &Pairs, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(pairs.iter().map(|(k, v)| (super::to_hex(k), super::to_hex(v))))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Pairs, D::Error> {
        let hex = |text: &String| super::from_hex(text).ok_or_else(|| super::bad_hex(text));
        Vec::<(String, String)>::deserialize(d)?
            .iter()
            .map(|(k, v)| Ok((hex(k)?, hex(v)?)))
            .collect()
    }
}

#[cfg(test)]
#[path = "holder_proto_tests.rs"]
mod tests;
