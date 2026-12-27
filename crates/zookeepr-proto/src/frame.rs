//! Frame codec: `[u32 stream LE][u8 kind][u32 len LE][payload]` (D46, PLAN §Frames).
//!
//! Stream 0 carries one JSON message per `MSG` frame; attach streams carry terminal bytes and their control
//! frames. Every header is validated (kind, payload cap, stream rule, direction, fixed payload length) as soon as
//! its 9 bytes are available, before any payload byte is read or buffered beyond what the peer already sent.

use std::fmt;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// Header size in bytes.
pub const HEADER_LEN: usize = 9;
/// Largest payload of any frame (16 MiB).
pub const MAX_PAYLOAD: usize = 16 << 20;
/// Largest daemon→app live `DATA` payload (64 KiB).
pub const DATA_CHUNK: usize = 64 << 10;
/// Largest app→daemon `DATA` payload admitted as one logical input (1 MiB); a larger one is rejected whole with
/// `input_rejected {reason:"too_large"}`, which is not a protocol error.
pub const MAX_INPUT: usize = 1 << 20;
/// Uncredited live bytes the daemon may have outstanding on one attach stream (1 MiB).
pub const CREDIT_WINDOW: usize = 1 << 20;
/// Pending live bytes past which the backlog is dropped and a recovery paint follows (4 MiB).
pub const LIVE_BACKLOG_MAX: usize = 4 << 20;

/// Frame kind byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// One JSON message (request, response, event, handshake); stream 0 only.
    Msg,
    /// Paint body or live PTY bytes (daemon→app); one logical input (app→daemon).
    Data,
    /// `u32 LE` live bytes consumed; app→daemon.
    Credit,
    /// Detach (app, empty) or end of stream (daemon, JSON [`CloseReason`]).
    Close,
    /// `u32 seq, u16 cols, u16 rows` LE; app→daemon, only from the size owner.
    Resize,
    /// `u8` 1 = focused, 0 = unfocused; app→daemon.
    Focus,
    /// JSON [`PaintBegin`]; daemon→app.
    PaintBegin,
    /// JSON [`PaintEnd`]; daemon→app.
    PaintEnd,
    /// `u32 seq, u16 cols, u16 rows` LE, ordered before any post-resize `DATA`; daemon→app.
    SizeApplied,
    /// Bytes for the program that are no typing of the user's: the wheel as arrow keys (alternate scroll). App→daemon.
    Wheel,
}

impl Kind {
    /// Every kind, in wire order.
    pub const ALL: [Kind; 10] = [
        Kind::Msg,
        Kind::Data,
        Kind::Credit,
        Kind::Close,
        Kind::Resize,
        Kind::Focus,
        Kind::PaintBegin,
        Kind::PaintEnd,
        Kind::SizeApplied,
        Kind::Wheel,
    ];

    /// The kind for a wire byte; `None` for 10–255.
    pub fn from_u8(byte: u8) -> Option<Kind> {
        Kind::ALL.get(usize::from(byte)).copied()
    }

    /// The wire byte.
    pub fn as_u8(self) -> u8 {
        match self {
            Kind::Msg => 0,
            Kind::Data => 1,
            Kind::Credit => 2,
            Kind::Close => 3,
            Kind::Resize => 4,
            Kind::Focus => 5,
            Kind::PaintBegin => 6,
            Kind::PaintEnd => 7,
            Kind::SizeApplied => 8,
            Kind::Wheel => 9,
        }
    }

    /// Whether `origin` may send this kind.
    pub fn sent_by(self, origin: Origin) -> bool {
        match self {
            Kind::Msg | Kind::Data | Kind::Close => true,
            Kind::Credit | Kind::Resize | Kind::Focus | Kind::Wheel => origin == Origin::Client,
            Kind::PaintBegin | Kind::PaintEnd | Kind::SizeApplied => origin == Origin::Daemon,
        }
    }

    /// The exact payload length of a fixed-size kind.
    pub fn fixed_len(self) -> Option<usize> {
        match self {
            Kind::Credit => Some(4),
            Kind::Resize | Kind::SizeApplied => Some(8),
            Kind::Focus => Some(1),
            Kind::Msg | Kind::Data | Kind::Wheel | Kind::Close | Kind::PaintBegin | Kind::PaintEnd => None,
        }
    }
}

/// Which end of a connection sent a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The app, a CLI, a keeper or a reporter.
    Client,
    /// The core daemon.
    Daemon,
}

/// A malformed frame. Each one is a protocol error that closes only the offending connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Kind byte 9–255.
    UnknownKind(u8),
    /// Payload length over [`MAX_PAYLOAD`].
    TooLarge { len: usize },
    /// `MSG` on a stream ≠ 0, or any other kind on stream 0.
    WrongStream { kind: Kind, stream: u32 },
    /// A kind the sending side never sends (e.g. `CREDIT` from the daemon).
    WrongDirection { kind: Kind, origin: Origin },
    /// A fixed-size kind with another payload length.
    BadLength { kind: Kind, len: usize },
    /// A payload that does not parse for its kind.
    BadPayload { kind: Kind },
    /// The byte stream ended inside a frame.
    Truncated { buffered: usize },
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::UnknownKind(byte) => write!(f, "unknown frame kind {byte}"),
            FrameError::TooLarge { len } => write!(f, "frame payload of {len} bytes exceeds {MAX_PAYLOAD}"),
            FrameError::WrongStream { kind, stream } => write!(f, "{kind:?} frame on stream {stream}"),
            FrameError::WrongDirection { kind, origin } => write!(f, "{kind:?} frame sent by {origin:?}"),
            FrameError::BadLength { kind, len } => write!(f, "{kind:?} frame with a {len}-byte payload"),
            FrameError::BadPayload { kind } => write!(f, "malformed {kind:?} payload"),
            FrameError::Truncated { buffered } => write!(f, "stream ended inside a frame ({buffered} bytes buffered)"),
        }
    }
}

impl std::error::Error for FrameError {}

/// A validated frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub stream: u32,
    pub kind: Kind,
    pub len: u32,
}

impl Header {
    /// Parses and validates a header sent by `origin`: kind, payload cap, stream rule, direction and fixed
    /// payload length, in that order.
    pub fn parse(bytes: &[u8; HEADER_LEN], origin: Origin) -> Result<Header, FrameError> {
        let [s0, s1, s2, s3, kind, l0, l1, l2, l3] = *bytes;
        let stream = u32::from_le_bytes([s0, s1, s2, s3]);
        let len = u32::from_le_bytes([l0, l1, l2, l3]);
        let kind = Kind::from_u8(kind).ok_or(FrameError::UnknownKind(kind))?;
        let size = len as usize;
        if size > MAX_PAYLOAD {
            return Err(FrameError::TooLarge { len: size });
        }
        if (kind == Kind::Msg) != (stream == 0) {
            return Err(FrameError::WrongStream { kind, stream });
        }
        if !kind.sent_by(origin) {
            return Err(FrameError::WrongDirection { kind, origin });
        }
        if kind.fixed_len().is_some_and(|fixed| fixed != size) {
            return Err(FrameError::BadLength { kind, len: size });
        }
        Ok(Header { stream, kind, len })
    }

    /// The 9 wire bytes.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let [s0, s1, s2, s3] = self.stream.to_le_bytes();
        let [l0, l1, l2, l3] = self.len.to_le_bytes();
        [s0, s1, s2, s3, self.kind.as_u8(), l0, l1, l2, l3]
    }

    /// Payload length in bytes.
    pub fn payload_len(&self) -> usize {
        self.len as usize
    }
}

fn header_for(stream: u32, kind: Kind, len: usize) -> Result<Header, FrameError> {
    match u32::try_from(len) {
        Ok(wire) if len <= MAX_PAYLOAD => Ok(Header {
            stream,
            kind,
            len: wire,
        }),
        _ => Err(FrameError::TooLarge { len }),
    }
}

/// One decoded or to-be-sent frame. The payload never exceeds [`MAX_PAYLOAD`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    stream: u32,
    kind: Kind,
    payload: Vec<u8>,
}

impl Frame {
    /// A frame; fails only when the payload is over the cap. Stream and direction rules are checked by the
    /// receiver ([`Header::parse`]).
    pub fn new(stream: u32, kind: Kind, payload: Vec<u8>) -> Result<Frame, FrameError> {
        header_for(stream, kind, payload.len())?;
        Ok(Frame { stream, kind, payload })
    }

    pub fn stream(&self) -> u32 {
        self.stream
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    pub fn into_payload(self) -> Vec<u8> {
        self.payload
    }

    /// Appends the wire bytes to `out`.
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.header().encode());
        out.extend_from_slice(&self.payload);
    }

    /// The wire bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode_into(&mut out);
        out
    }

    fn header(&self) -> Header {
        // `new` and the decoder both bound the payload by MAX_PAYLOAD, so the length fits in u32.
        Header {
            stream: self.stream,
            kind: self.kind,
            len: self.payload.len() as u32,
        }
    }

    /// `CREDIT`: `n` live bytes consumed.
    pub fn credit(stream: u32, n: u32) -> Frame {
        Frame {
            stream,
            kind: Kind::Credit,
            payload: n.to_le_bytes().to_vec(),
        }
    }

    /// `RESIZE` from the size owner.
    pub fn resize(stream: u32, size: SizeMsg) -> Frame {
        Frame {
            stream,
            kind: Kind::Resize,
            payload: size.encode().to_vec(),
        }
    }

    /// `SIZE_APPLIED`, ordered before any `DATA` parsed at the new size.
    pub fn size_applied(stream: u32, size: SizeMsg) -> Frame {
        Frame {
            stream,
            kind: Kind::SizeApplied,
            payload: size.encode().to_vec(),
        }
    }

    /// `FOCUS`.
    pub fn focus(stream: u32, focused: bool) -> Frame {
        Frame {
            stream,
            kind: Kind::Focus,
            payload: vec![u8::from(focused)],
        }
    }

    /// `CLOSE`: `None` is the app's detach (empty payload), `Some` the daemon's end of stream.
    pub fn close(stream: u32, reason: Option<&CloseReason>) -> Frame {
        let payload = reason.map_or_else(Vec::new, json_bytes);
        Frame {
            stream,
            kind: Kind::Close,
            payload,
        }
    }

    /// `PAINT_BEGIN`.
    pub fn paint_begin(stream: u32, paint: &PaintBegin) -> Frame {
        Frame {
            stream,
            kind: Kind::PaintBegin,
            payload: json_bytes(paint),
        }
    }

    /// `PAINT_END`.
    pub fn paint_end(stream: u32, paint: &PaintEnd) -> Frame {
        Frame {
            stream,
            kind: Kind::PaintEnd,
            payload: json_bytes(paint),
        }
    }

    /// Parses the payload according to the kind.
    pub fn parse_payload(&self) -> Result<Payload<'_>, FrameError> {
        let kind = self.kind;
        let bytes = self.payload.as_slice();
        let bad_len = || FrameError::BadLength { kind, len: bytes.len() };
        Ok(match kind {
            Kind::Msg => Payload::Msg(bytes),
            Kind::Data => Payload::Data(bytes),
            Kind::Wheel => Payload::Wheel(bytes),
            Kind::Credit => match *bytes {
                [b0, b1, b2, b3] => Payload::Credit(u32::from_le_bytes([b0, b1, b2, b3])),
                _ => return Err(bad_len()),
            },
            Kind::Close if bytes.is_empty() => Payload::Close(None),
            Kind::Close => Payload::Close(Some(json_payload(kind, bytes)?)),
            Kind::Resize => Payload::Resize(SizeMsg::parse(kind, bytes)?),
            Kind::SizeApplied => Payload::SizeApplied(SizeMsg::parse(kind, bytes)?),
            Kind::Focus => match bytes {
                [0] => Payload::Focus(false),
                [1] => Payload::Focus(true),
                [_] => return Err(FrameError::BadPayload { kind }),
                _ => return Err(bad_len()),
            },
            Kind::PaintBegin => Payload::PaintBegin(json_payload(kind, bytes)?),
            Kind::PaintEnd => Payload::PaintEnd(json_payload(kind, bytes)?),
        })
    }
}

fn json_bytes<T: Serialize>(value: &T) -> Vec<u8> {
    // The payload types here are plain structs/enums with string keys; serializing them cannot fail.
    serde_json::to_vec(value).unwrap_or_default()
}

fn json_payload<T: for<'de> Deserialize<'de>>(kind: Kind, bytes: &[u8]) -> Result<T, FrameError> {
    serde_json::from_slice(bytes).map_err(|_| FrameError::BadPayload { kind })
}

/// A parsed frame payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload<'a> {
    Msg(&'a [u8]),
    Data(&'a [u8]),
    Wheel(&'a [u8]),
    Credit(u32),
    Close(Option<CloseReason>),
    Resize(SizeMsg),
    Focus(bool),
    PaintBegin(PaintBegin),
    PaintEnd(PaintEnd),
    SizeApplied(SizeMsg),
}

/// The `RESIZE` and `SIZE_APPLIED` payload: `u32 seq, u16 cols, u16 rows`, little-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeMsg {
    pub seq: u32,
    pub cols: u16,
    pub rows: u16,
}

impl SizeMsg {
    pub fn encode(&self) -> [u8; 8] {
        let [q0, q1, q2, q3] = self.seq.to_le_bytes();
        let [c0, c1] = self.cols.to_le_bytes();
        let [r0, r1] = self.rows.to_le_bytes();
        [q0, q1, q2, q3, c0, c1, r0, r1]
    }

    fn parse(kind: Kind, bytes: &[u8]) -> Result<SizeMsg, FrameError> {
        match *bytes {
            [q0, q1, q2, q3, c0, c1, r0, r1] => Ok(SizeMsg {
                seq: u32::from_le_bytes([q0, q1, q2, q3]),
                cols: u16::from_le_bytes([c0, c1]),
                rows: u16::from_le_bytes([r0, r1]),
            }),
            _ => Err(FrameError::BadLength { kind, len: bytes.len() }),
        }
    }
}

/// The daemon's `CLOSE` payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum CloseReason {
    /// The program exited with `code`.
    Exited { code: i32 },
    /// The terminal was lost (reader failure).
    Lost,
    /// `terminal.kill`.
    Killed,
    /// A newer owner attachment from another app connection replaced this one.
    Superseded,
    /// A reason a newer daemon sends; the stream is closed all the same.
    #[serde(other)]
    Unknown,
}

/// `PAINT_BEGIN`: the app discards the stream's mirror and creates a fresh one at `cols`×`rows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaintBegin {
    pub paint_seq: u64,
    pub cols: u16,
    pub rows: u16,
    /// History lines included in the paint; 0 for a recovery paint.
    pub history_lines: u32,
    /// An overflow recovery paint (no history).
    pub recovery: bool,
}

/// `PAINT_END`: input to the stream is accepted again after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaintEnd {
    pub paint_seq: u64,
}

/// Appends one `MSG` frame carrying `msg` as JSON, serialized straight into `out`.
pub fn encode_msg<T: Serialize>(out: &mut Vec<u8>, msg: &T) -> Result<(), FrameError> {
    let start = out.len();
    out.extend_from_slice(&[0; HEADER_LEN]);
    let header = serde_json::to_writer(&mut *out, msg)
        .map_err(|_| FrameError::BadPayload { kind: Kind::Msg })
        .and_then(|()| header_for(0, Kind::Msg, out.len() - start - HEADER_LEN));
    match header {
        Ok(header) => {
            out[start..start + HEADER_LEN].copy_from_slice(&header.encode());
            Ok(())
        }
        Err(err) => {
            out.truncate(start);
            Err(err)
        }
    }
}

/// Appends `bytes` as `DATA` frames of at most [`DATA_CHUNK`] bytes each.
pub fn encode_data(out: &mut Vec<u8>, stream: u32, bytes: &[u8]) {
    for chunk in bytes.chunks(DATA_CHUNK) {
        // A chunk is at most DATA_CHUNK bytes, so its length fits in u32.
        out.extend_from_slice(
            &Header {
                stream,
                kind: Kind::Data,
                len: chunk.len() as u32,
            }
            .encode(),
        );
        out.extend_from_slice(chunk);
    }
}

/// Writes one frame without copying the payload; an over-cap payload is `InvalidInput` and writes nothing.
pub fn write_frame<W: Write>(w: &mut W, stream: u32, kind: Kind, payload: &[u8]) -> io::Result<()> {
    let header =
        header_for(stream, kind, payload.len()).map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
    w.write_all(&header.encode())?;
    w.write_all(payload)
}

/// A failed blocking read.
#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Frame(FrameError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Io(err) => err.fmt(f),
            ReadError::Frame(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<FrameError> for ReadError {
    fn from(err: FrameError) -> Self {
        ReadError::Frame(err)
    }
}

/// Reads one frame sent by `origin`. `Ok(None)` is a clean end of stream between frames; an end inside a frame
/// is [`FrameError::Truncated`]. An invalid header fails after exactly its 9 bytes, before the payload is
/// allocated or read.
pub fn read_frame<R: Read>(r: &mut R, origin: Origin) -> Result<Option<Frame>, ReadError> {
    let mut head = [0u8; HEADER_LEN];
    let mut got = 0;
    while got < HEADER_LEN {
        match r.read(&mut head[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(FrameError::Truncated { buffered: got }.into()),
            Ok(n) => got += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(ReadError::Io(err)),
        }
    }
    let header = Header::parse(&head, origin)?;
    let mut payload = vec![0; header.payload_len()];
    let mut filled = 0;
    while filled < payload.len() {
        match r.read(&mut payload[filled..]) {
            Ok(0) => {
                return Err(FrameError::Truncated {
                    buffered: HEADER_LEN + filled,
                }
                .into());
            }
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(ReadError::Io(err)),
        }
    }
    Ok(Some(Frame {
        stream: header.stream,
        kind: header.kind,
        payload,
    }))
}

/// Incremental decoder over byte buffers: feed whatever arrived, then take frames until "need more" (`Ok(None)`).
/// A partial header or payload is never an error. An invalid header is reported as soon as its 9 bytes are
/// buffered, without reserving room for the payload; the decoder then keeps returning that error.
#[derive(Debug)]
pub struct Decoder {
    origin: Origin,
    buf: Vec<u8>,
    pos: usize,
}

impl Decoder {
    /// A decoder for frames sent by `origin`.
    pub fn new(origin: Origin) -> Decoder {
        Decoder {
            origin,
            buf: Vec::new(),
            pos: 0,
        }
    }

    /// Appends received bytes.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buf.drain(..self.pos);
        self.pos = 0;
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete frame, `Ok(None)` when more bytes are needed.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, FrameError> {
        let rest = &self.buf[self.pos..];
        let Some(head) = rest.first_chunk::<HEADER_LEN>() else {
            return Ok(None);
        };
        let header = Header::parse(head, self.origin)?;
        let end = HEADER_LEN + header.payload_len();
        let Some(payload) = rest.get(HEADER_LEN..end) else {
            return Ok(None);
        };
        let frame = Frame {
            stream: header.stream,
            kind: header.kind,
            payload: payload.to_vec(),
        };
        self.pos += end;
        Ok(Some(frame))
    }

    /// Bytes received but not yet returned as frames.
    pub fn buffered(&self) -> usize {
        self.buf.len() - self.pos
    }

    /// Checks the end of stream: bytes left over mean the peer stopped inside a frame.
    pub fn finish(&self) -> Result<(), FrameError> {
        match self.buffered() {
            0 => Ok(()),
            buffered => Err(FrameError::Truncated { buffered }),
        }
    }
}
