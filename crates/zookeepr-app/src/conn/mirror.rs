//! Attach IO of one tab (M1.U12; D8, D46, PLAN §Attach): the [`ByteSource`] that feeds a terminal view's
//! mirror from its attach stream, and the [`InputSink`] that sends its input back.
//!
//! [`MirrorFeed`] yields paint and live `DATA` in order and credits live bytes as the mirror consumes them (paint
//! bytes are never credited). Live bytes a `PAINT_BEGIN` discards unparsed are credited then: the core counts every
//! live byte it sent against the window until it is credited, across paints, so each recovery paint would otherwise
//! shrink the window for good until the stream stalls. [`StreamSink`] sends each logical input as one `DATA` frame,
//! only while the stream is live on a connected link (input is gated while disconnected, AC-STATE-08), and sends
//! `RESIZE` only for the visible attachment. The mirror itself answers nothing: the view's VT has no `write_pty` hook
//! (AC-PROTO-24).
//!

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use zookeepr_proto::frame::{DATA_CHUNK, SizeMsg};

use super::Wire;

/// Where the mirror's output comes from: the attach stream's DATA (M1.U12), or bytes a test feeds.
pub trait ByteSource: 'static {
    /// The next waiting chunk of output, without blocking; `None` once nothing is waiting.
    fn next_chunk(&mut self) -> Option<Vec<u8>>;
}

/// Where the terminal's input goes: the attach stream's app→daemon DATA (M1.U12), or a test's capture.
pub trait InputSink: 'static {
    /// One logical input (PLAN §Protocol): a key, mouse or focus encoding, an IME commit, or a whole paste.
    fn send(&mut self, bytes: &[u8]);
    /// The wheel as the program takes it where it does not track the mouse (arrow keys): input, but no typing.
    fn wheel(&mut self, bytes: &[u8]);
    /// The grid the view now fits, in cells; the mirror has already been resized to it.
    fn resize(&mut self, cols: u16, rows: u16);
}

/// One tab's attach stream as the UI thread sees it.
#[derive(Debug, Default)]
pub struct StreamPort {
    /// The link and stream while attached.
    wire: Option<(Wire, u32)>,
    /// Output not yet parsed, with whether it is live (credited) or paint.
    chunks: VecDeque<(Vec<u8>, bool)>,
    /// The bytes in `chunks`.
    waiting: usize,
    /// Between `PAINT_BEGIN` and `PAINT_END`.
    painting: bool,
    /// This is the visible attachment, the only one that resizes.
    owner: bool,
    /// Input may flow: the environment is connected.
    open: bool,
    resize_seq: u32,
}

/// Shared by a tab's [`MirrorFeed`], [`StreamSink`] and the root view.
pub type Port = Rc<RefCell<StreamPort>>;

impl StreamPort {
    pub fn new() -> Port {
        Rc::new(RefCell::new(StreamPort::default()))
    }

    /// Attached on `stream` of `wire`'s link.
    pub fn attached(&mut self, wire: Wire, stream: u32) {
        self.wire = Some((wire, stream));
        self.open = true;
        self.chunks.clear();
        self.waiting = 0;
        self.painting = false;
    }

    /// The stream ended (detached, closed by the core, or the link was lost): nothing more is sent.
    pub fn detached(&mut self) {
        self.wire = None;
        self.open = false;
    }

    pub fn is_attached(&self) -> bool {
        self.wire.is_some()
    }

    pub fn set_owner(&mut self, owner: bool) {
        self.owner = owner;
    }

    /// Whether input flows (the environment is connected); keystrokes are dropped otherwise.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// `PAINT_BEGIN`: output still waiting belongs to the replaced mirror. Its live bytes are dropped as consumed:
    /// credited, or the core's window stays short of them.
    pub fn paint_begin(&mut self) {
        let live: usize = self
            .chunks
            .drain(..)
            .filter(|(_, live)| *live)
            .map(|(c, _)| c.len())
            .sum();
        if live > 0
            && let Some((wire, stream)) = &self.wire
        {
            wire.credit(*stream, u32::try_from(live).unwrap_or(u32::MAX));
        }
        self.waiting = 0;
        self.painting = true;
    }

    pub fn paint_end(&mut self) {
        self.painting = false;
    }

    /// `DATA`: paint bytes until `PAINT_END`, live bytes after.
    pub fn data(&mut self, bytes: Vec<u8>) {
        let live = !self.painting;
        self.waiting += bytes.len();
        // The view parses whole chunks between two looks at the clock; a core sends none longer than this.
        if bytes.len() > DATA_CHUNK {
            let parts = bytes.chunks(DATA_CHUNK).map(|part| (part.to_vec(), live));
            self.chunks.extend(parts);
        } else {
            self.chunks.push_back((bytes, live));
        }
    }

    /// Whether output waits for the mirror.
    pub fn has_output(&self) -> bool {
        !self.chunks.is_empty()
    }

    /// Bytes waiting for the mirror.
    pub fn waiting(&self) -> usize {
        self.waiting
    }
}

/// The view's output source: the port's chunks, crediting live ones as they are taken.
pub struct MirrorFeed(pub Port);

impl ByteSource for MirrorFeed {
    fn next_chunk(&mut self) -> Option<Vec<u8>> {
        let mut port = self.0.borrow_mut();
        let (chunk, live) = port.chunks.pop_front()?;
        port.waiting -= chunk.len();
        if live && let Some((wire, stream)) = &port.wire {
            wire.credit(*stream, u32::try_from(chunk.len()).unwrap_or(u32::MAX));
        }
        Some(chunk)
    }
}

/// The view's input sink.
pub struct StreamSink(pub Port);

impl InputSink for StreamSink {
    fn send(&mut self, bytes: &[u8]) {
        let port = self.0.borrow();
        if port.open
            && let Some((wire, stream)) = &port.wire
        {
            wire.data(*stream, bytes);
        }
    }

    fn wheel(&mut self, bytes: &[u8]) {
        let port = self.0.borrow();
        if port.open
            && let Some((wire, stream)) = &port.wire
        {
            wire.wheel(*stream, bytes);
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let mut port = self.0.borrow_mut();
        if !port.owner || !port.open {
            return;
        }
        port.resize_seq = port.resize_seq.wrapping_add(1);
        let seq = port.resize_seq;
        if let Some((wire, stream)) = &port.wire {
            wire.resize(*stream, SizeMsg { seq, cols, rows });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Receiver};

    use zookeepr_proto::frame::{Decoder, Frame, Origin, Payload};

    use super::*;

    fn frames(rx: &Receiver<Vec<u8>>) -> Vec<Frame> {
        let mut dec = Decoder::new(Origin::Client);
        for bytes in rx.try_iter() {
            dec.feed(&bytes);
        }
        std::iter::from_fn(|| dec.next_frame().ok().flatten()).collect()
    }

    fn port() -> (Port, Receiver<Vec<u8>>) {
        let (tx, rx) = mpsc::channel();
        let port = StreamPort::new();
        port.borrow_mut().attached(Wire::new(tx), 4);
        (port, rx)
    }

    #[test]
    fn live_bytes_are_credited_paint_bytes_are_not() {
        let (port, rx) = port();
        port.borrow_mut().paint_begin();
        port.borrow_mut().data(b"paint".to_vec());
        port.borrow_mut().paint_end();
        port.borrow_mut().data(b"live!!".to_vec());
        assert_eq!(port.borrow().waiting(), 11);
        assert!(port.borrow().has_output());
        let mut feed = MirrorFeed(port);
        assert_eq!(feed.next_chunk(), Some(b"paint".to_vec()));
        assert!(frames(&rx).is_empty());
        assert_eq!(feed.next_chunk(), Some(b"live!!".to_vec()));
        assert_eq!(feed.next_chunk(), None);
        assert!(!feed.0.borrow().has_output());
        let sent = frames(&rx);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            (sent[0].stream(), sent[0].parse_payload().unwrap()),
            (4, Payload::Credit(6))
        );
    }

    /// A recovery paint discards the live bytes the mirror had not parsed yet; they are credited with it, or each
    /// recovery would leave the core's 1 MiB window short of them until the stream stalls (E2E-14 on a slow host).
    #[test]
    fn live_bytes_a_paint_discards_are_credited() {
        let (port, rx) = port();
        port.borrow_mut().data(b"stale".to_vec());
        port.borrow_mut().data(b"xy".to_vec());
        let mut feed = MirrorFeed(port.clone());
        assert_eq!(feed.next_chunk(), Some(b"stale".to_vec()));
        port.borrow_mut().data(b"more".to_vec());
        port.borrow_mut().paint_begin();
        port.borrow_mut().data(b"paint".to_vec());
        port.borrow_mut().paint_end();
        // The next paint before this one was parsed: paint bytes are dropped uncredited.
        port.borrow_mut().paint_begin();
        port.borrow_mut().data(b"again".to_vec());
        port.borrow_mut().paint_end();
        assert_eq!(feed.next_chunk(), Some(b"again".to_vec()));
        assert_eq!(feed.next_chunk(), None);
        let sent = frames(&rx);
        let credits: Vec<_> = sent.iter().map(|f| (f.stream(), f.parse_payload().unwrap())).collect();
        assert_eq!(credits, [(4, Payload::Credit(5)), (4, Payload::Credit(6))]);
    }

    /// A chunk longer than a core sends is parsed in parts, or the window would stand still for it.
    #[test]
    fn a_long_chunk_is_taken_in_parts() {
        let (port, _rx) = port();
        let whole = vec![b'x'; DATA_CHUNK];
        let at = whole.as_ptr();
        port.borrow_mut().data(whole);
        port.borrow_mut().data(vec![b'y'; 2 * DATA_CHUNK + 1]);
        assert_eq!(port.borrow().waiting(), 3 * DATA_CHUNK + 1);
        let mut feed = MirrorFeed(port.clone());
        let whole = feed.next_chunk().expect("a chunk");
        assert_eq!(
            (whole.len(), whole.as_ptr()),
            (DATA_CHUNK, at),
            "as long as a core sends: not copied"
        );
        assert_eq!(port.borrow().waiting(), 2 * DATA_CHUNK + 1);
        let parts: Vec<usize> = std::iter::from_fn(|| feed.next_chunk()).map(|c| c.len()).collect();
        assert_eq!(parts, [DATA_CHUNK, DATA_CHUNK, 1]);
        assert_eq!(port.borrow().waiting(), 0);
        port.borrow_mut().data(b"dropped".to_vec());
        port.borrow_mut().paint_begin();
        assert_eq!(port.borrow().waiting(), 0);
    }

    #[test]
    fn input_flows_only_while_open_and_attached() {
        let (port, rx) = port();
        assert!(port.borrow().is_attached());
        let mut sink = StreamSink(port.clone());
        sink.send(b"a");
        sink.wheel(b"w");
        port.borrow_mut().set_open(false);
        sink.send(b"b");
        sink.wheel(b"b");
        port.borrow_mut().set_open(true);
        port.borrow_mut().detached();
        assert!(!port.borrow().is_attached());
        sink.send(b"c");
        sink.wheel(b"c");
        let sent = frames(&rx);
        let payloads: Vec<_> = sent.iter().map(|frame| frame.parse_payload().unwrap()).collect();
        assert_eq!(payloads, [Payload::Data(b"a"), Payload::Data(b"w")]);
    }

    /// Only the visible attachment resizes.
    #[test]
    fn only_the_owner_resizes() {
        let (port, rx) = port();
        let mut sink = StreamSink(port.clone());
        sink.resize(100, 30);
        assert!(frames(&rx).is_empty());
        port.borrow_mut().set_owner(true);
        sink.resize(120, 40);
        sink.resize(121, 40);
        let sent = frames(&rx);
        let sizes: Vec<_> = sent.iter().map(|f| f.parse_payload().unwrap()).collect();
        assert_eq!(
            sizes,
            [
                Payload::Resize(SizeMsg {
                    seq: 1,
                    cols: 120,
                    rows: 40
                }),
                Payload::Resize(SizeMsg {
                    seq: 2,
                    cols: 121,
                    rows: 40
                })
            ]
        );
        port.borrow_mut().set_open(false);
        sink.resize(90, 20);
        assert!(frames(&rx).is_empty(), "no resize while disconnected");
    }
}
