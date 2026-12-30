//! The attach streams of one terminal over a real VT and in-memory client queues (M1.T9, M1.T10), with the test
//! client's mirror on the receiving end: split UTF-8, CSI, OSC and DCS at the attach boundary, alternate-screen
//! transitions, the over-bound continuation, the 1 MiB window with uncredited paints, overflow recovery,
//! `SIZE_APPLIED` ordering, supersede and demote, `CLOSE` after the last byte. AC-PROTO-16, 18 to 21, 26, 28,
//! 29 and AC-VT-20, 21, 27 at the stream level (no PTY, no socket).
#![cfg(target_os = "linux")]

mod attach_client;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use attach_client::{Viewer, screen};
use zookeepr::term::attach::{Key, Outlet, Streams};
use zookeepr_proto::frame::{CREDIT_WINDOW, CloseReason, Decoder, Kind, LIVE_BACKLOG_MAX, Origin, SizeMsg};
use zookeepr_vt::{CONTINUATION_MAX_BYTES, Hooks, Keep, Terminal};

enum Item {
    Frames(Vec<u8>),
    Notice(Box<dyn FnOnce() + Send>),
}

/// One client's queue: items in order; `gone` refuses everything.
#[derive(Default)]
struct Queue {
    items: Mutex<Vec<Item>>,
    gone: Mutex<bool>,
}

impl Outlet for Queue {
    fn send(&self, frames: Vec<u8>) -> bool {
        let ok = !*self.gone.lock().unwrap();
        if ok {
            self.items.lock().unwrap().push(Item::Frames(frames));
        }
        ok
    }

    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool {
        let ok = !*self.gone.lock().unwrap();
        if ok {
            self.items.lock().unwrap().push(Item::Notice(done));
        }
        ok
    }
}

struct Rig {
    vt: Terminal,
    streams: Streams,
    written: Arc<Mutex<Vec<(Key, u64)>>>,
    queues: HashMap<u64, Arc<Queue>>,
    decoders: HashMap<u64, Decoder>,
    viewers: HashMap<Key, Viewer>,
    /// Connections whose writer is stuck (nothing is delivered).
    stalled: Vec<u64>,
}

const KEY: Key = Key { conn: 1, stream: 1 };

impl Rig {
    fn new(cols: u16, rows: u16) -> Rig {
        let written = Arc::new(Mutex::new(Vec::new()));
        let notices = Arc::clone(&written);
        Rig {
            vt: Terminal::new(cols, rows, Hooks::new()).unwrap(),
            streams: Streams::new(Arc::new(move |key, seq| notices.lock().unwrap().push((key, seq)))),
            written,
            queues: HashMap::new(),
            decoders: HashMap::new(),
            viewers: HashMap::new(),
            stalled: Vec::new(),
        }
    }

    fn attach(&mut self, key: Key, owner: bool) {
        let queue = Arc::clone(self.queues.entry(key.conn).or_default());
        self.viewers.insert(key, Viewer::new(key.stream));
        self.streams.attach(&self.vt, key, queue, owner);
    }

    fn viewer(&self, key: Key) -> &Viewer {
        &self.viewers[&key]
    }

    fn viewer_mut(&mut self, key: Key) -> &mut Viewer {
        self.viewers.get_mut(&key).unwrap()
    }

    /// Parses `bytes` as one PTY chunk.
    fn write(&mut self, bytes: &[u8]) {
        self.vt.write(bytes);
        self.streams.output(&self.vt, bytes);
    }

    /// Parses `bytes` in 64 KiB chunks.
    fn write_chunks(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(64 << 10) {
            self.write(chunk);
        }
    }

    fn resize(&mut self, size: SizeMsg) {
        self.vt.resize(size.cols, size.rows, 0, 0).unwrap();
        self.streams.resized(&self.vt, size);
    }

    /// Delivers everything queued to the viewers (crediting viewers credit as they read) and runs the writers'
    /// notices, until nothing moves.
    fn pump(&mut self) {
        loop {
            let mut moved = false;
            let conns: Vec<u64> = self
                .queues
                .keys()
                .copied()
                .filter(|c| !self.stalled.contains(c))
                .collect();
            for conn in conns {
                let items = std::mem::take(&mut *self.queues[&conn].items.lock().unwrap());
                for item in items {
                    moved = true;
                    match item {
                        Item::Frames(bytes) => self.deliver(conn, &bytes),
                        Item::Notice(done) => done(),
                    }
                }
            }
            let notices = std::mem::take(&mut *self.written.lock().unwrap());
            for (key, seq) in notices {
                moved = true;
                self.streams.written(&self.vt, key, seq);
            }
            if !moved {
                return;
            }
        }
    }

    fn deliver(&mut self, conn: u64, bytes: &[u8]) {
        let decoder = self
            .decoders
            .entry(conn)
            .or_insert_with(|| Decoder::new(Origin::Daemon));
        decoder.feed(bytes);
        let mut credits = Vec::new();
        while let Some(frame) = decoder.next_frame().unwrap() {
            let key = Key {
                conn,
                stream: frame.stream(),
            };
            let viewer = self.viewers.get_mut(&key).expect("frame for an attached stream");
            if let Some(n) = viewer.apply(&frame) {
                credits.push((key, n));
            }
        }
        for (key, n) in credits {
            if self.streams.credit(key, n) {
                self.streams.paint_due(&self.vt, key);
            }
        }
    }

    fn credit_all(&mut self, key: Key) {
        let n = std::mem::take(&mut self.viewer_mut(key).uncredited);
        if self.streams.credit(key, u32::try_from(n).unwrap()) {
            self.streams.paint_due(&self.vt, key);
        }
    }

    fn assert_equal(&self, key: Key, what: &str) {
        assert_eq!(screen(self.viewer(key).mirror()), screen(&self.vt), "{what}");
    }
}

/// `rows` lines of `cols - 2` cells, each cell its own colour: a paint of about 6 bytes per cell.
fn colourful(rows: usize, cols: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in 0..rows {
        for col in 0..cols - 2 {
            out.extend_from_slice(
                format!("\x1b[3{}m{}", (row + col) % 8, (b'a' + (col % 26) as u8) as char).as_bytes(),
            );
        }
        out.extend_from_slice(b"\x1b[0m\r\n");
    }
    out
}

fn reader(key: Key) -> Viewer {
    let mut viewer = Viewer::new(key.stream);
    viewer.crediting = false;
    viewer
}

/// The AC-PROTO-18 corpus.
const CORPUS: [&[u8]; 9] = [
    b"\x1b[31mHello\x1b[0m!",
    b"a\x1b]2;a title\x1b\\b",
    b"\x1b]0;t\xc3\xafst\x07c",
    b"\x1b]7501;report;state=working;app=x\x1b\\d",
    b"\x1bP0|17/41\x1b\\e",
    "é€🦒".as_bytes(),
    b"main\x1b[?1049halt\x1b[?1049lback",
    b"\x1b[?2004hpaste on",
    b"\xc3\xbc",
];

#[test]
fn split_sequences_at_the_attach_boundary_are_never_orphaned() {
    // AC-PROTO-18, AC-VT-20 (stream level): attach after every byte offset, then the rest arrives live.
    for entry in CORPUS {
        for k in 0..=entry.len() {
            let mut rig = Rig::new(12, 4);
            rig.write(b"$ ");
            rig.write(&entry[..k]);
            rig.attach(KEY, true);
            rig.pump();
            assert!(rig.viewer(KEY).live_now(), "painted at once at offset {k}");
            rig.write(&entry[k..]);
            rig.pump();
            let what = format!("{:?} split at {k}", String::from_utf8_lossy(entry));
            rig.assert_equal(KEY, &what);
            let text = &screen(rig.viewer(KEY).mirror()).text;
            assert!(
                !text.contains('\u{FFFD}') && !text.contains("31m") && !text.contains("mHello"),
                "{what}"
            );
        }
    }
}

#[test]
fn alternate_screen_transitions_across_the_attach() {
    for (before, after) in [
        (
            &b"$ vim\r\n\x1b[?1049h\x1b[Hframe 1"[..],
            &b"\x1b[2;3Hframe 2\x1b[?1049l$ done"[..],
        ),
        (b"$ ls\r\nfile\r\n", b"\x1b[?1049h\x1b[Hfull\x1b[?1049l\x1b[?1049hagain"),
        (b"\x1b[?1049h\x1b[?1049l\x1b[?47hold-alt", b"\x1b[?47lmain"),
    ] {
        let mut rig = Rig::new(20, 5);
        rig.write(before);
        rig.attach(KEY, false);
        rig.pump();
        rig.assert_equal(KEY, "after the paint");
        rig.write(after);
        rig.pump();
        rig.assert_equal(KEY, "after live bytes");
    }
}

#[test]
fn an_over_bound_continuation_defers_the_paint_to_the_next_boundary() {
    // AC-PROTO-19, AC-VT-21 (stream level).
    let mut rig = Rig::new(20, 4);
    rig.write(b"before\x1b]2;");
    rig.write_chunks(&vec![b'x'; CONTINUATION_MAX_BYTES + 10]);
    rig.attach(KEY, true);
    rig.pump();
    assert!(rig.viewer(KEY).kinds.is_empty(), "no PAINT_BEGIN mid-sequence");
    rig.write(b"xxxx");
    rig.pump();
    assert!(rig.viewer(KEY).kinds.is_empty());
    rig.write(b"xx\x1b\\after\x1b[3");
    rig.pump();
    assert_eq!(rig.viewer(KEY).paints.len(), 1);
    rig.write(b"1mred");
    rig.pump();
    rig.assert_equal(KEY, "after the boundary");
    assert!(!screen(rig.viewer(KEY).mirror()).text.contains('x'));
}

#[test]
fn the_frame_order_is_begin_paint_end_then_live() {
    // AC-PROTO-16 (stream level).
    let mut rig = Rig::new(130, 48);
    for i in 0..100 {
        rig.write(format!("line {i}\r\n").as_bytes());
    }
    rig.attach(KEY, true);
    rig.write(b"live 1\r\n");
    rig.pump();
    rig.write(b"live 2\r\n");
    rig.pump();
    let viewer = rig.viewer(KEY);
    let begin = viewer.paints[0];
    assert_eq!(
        (begin.paint_seq, begin.cols, begin.rows, begin.recovery),
        (1, 130, 48, false)
    );
    assert_eq!(begin.history_lines, rig.vt.scrollback_rows().unwrap() as u32 - 2);
    let end = viewer.kinds.iter().position(|k| *k == Kind::PaintEnd).unwrap();
    assert_eq!(viewer.kinds[0], Kind::PaintBegin);
    assert!(viewer.kinds[1..end].iter().all(|k| *k == Kind::Data));
    assert!(viewer.kinds[end + 1..].iter().all(|k| *k == Kind::Data));
    assert_eq!(viewer.live, b"live 1\r\nlive 2\r\n".len());
    rig.assert_equal(KEY, "live");
}

#[test]
fn live_bytes_stay_within_the_window_and_paints_are_not_credited() {
    // AC-PROTO-20 (stream level): the paint (well over the window) completes without a credit.
    let mut rig = Rig::new(80, 24);
    rig.write_chunks(&colourful(3000, 80));
    rig.viewers.insert(KEY, reader(KEY));
    let queue = Arc::clone(rig.queues.entry(1).or_default());
    rig.streams.attach(&rig.vt, KEY, queue, false);
    rig.pump();
    assert!(rig.viewer(KEY).live_now());
    assert!(
        rig.viewer(KEY).paint_bytes > CREDIT_WINDOW,
        "{}",
        rig.viewer(KEY).paint_bytes
    );
    rig.write_chunks(&vec![b'a'; 3 << 20]);
    rig.pump();
    assert_eq!(rig.viewer(KEY).live, CREDIT_WINDOW);
    rig.viewer_mut(KEY).uncredited -= 1000;
    if rig.streams.credit(KEY, 1000) {
        rig.streams.paint_due(&rig.vt, KEY);
    }
    rig.pump();
    assert_eq!(rig.viewer(KEY).live, CREDIT_WINDOW + 1000);
    rig.viewer_mut(KEY).crediting = true;
    rig.credit_all(KEY);
    rig.pump();
    assert_eq!(rig.viewer(KEY).live, 3 << 20);
    assert_eq!(rig.viewer(KEY).peak_uncredited, CREDIT_WINDOW);
    rig.assert_equal(KEY, "after crediting");
}

#[test]
fn an_overflow_repaints_without_history_and_never_overlaps_a_paint() {
    // AC-PROTO-21, AC-VT-27 (stream level), with split sequences at every overflow boundary.
    let mut rig = Rig::new(40, 10);
    for i in 0..200 {
        rig.write(format!("history {i}\r\n").as_bytes());
    }
    rig.viewers.insert(KEY, reader(KEY));
    let queue = Arc::clone(rig.queues.entry(1).or_default());
    rig.streams.attach(&rig.vt, KEY, queue, false);
    // The first paint stays unwritten (a stuck writer) while the backlog overflows.
    rig.stalled.push(1);
    let burst: Vec<u8> = "\x1b[31m€🦒é\x1b[0m\r\n".repeat(1 << 19).into_bytes();
    rig.write_chunks(&burst[..LIVE_BACKLOG_MAX + 10]);
    rig.stalled.clear();
    rig.pump();
    let viewer = rig.viewer(KEY);
    assert_eq!(
        viewer.paints.len(),
        3,
        "one recovery paint once the outstanding one was written, then the history"
    );
    assert!(!viewer.paints[2].recovery && viewer.paints[2].history_lines > 0);
    assert!(viewer.paints[1].recovery && viewer.paints[1].history_lines == 0);
    assert!(!viewer.paints[0].recovery && viewer.paints[0].history_lines > 0);
    assert_eq!(viewer.live, 0);
    for cycle in 0..5 {
        // Live and over the window: more than 4 MiB waiting drops the backlog for one recovery paint.
        rig.write_chunks(&burst[cycle * 7..cycle * 7 + CREDIT_WINDOW + LIVE_BACKLOG_MAX + 100]);
        rig.pump();
        let viewer = rig.viewer(KEY);
        assert_eq!(viewer.paints.len(), 4 + 2 * cycle, "cycle {cycle}");
        assert!(viewer.paints.last().is_some_and(|p| p.recovery && p.history_lines == 0));
        assert!(viewer.uncredited <= CREDIT_WINDOW);
        rig.write(&burst[cycle * 7 + 13..cycle * 7 + 40]);
        rig.viewer_mut(KEY).crediting = true;
        rig.credit_all(KEY);
        rig.pump();
        // Caught up, it gets the history too.
        rig.assert_equal(KEY, &format!("after cycle {cycle}"));
        rig.viewer_mut(KEY).crediting = false;
    }
}

#[test]
fn size_applied_follows_the_bytes_parsed_before_the_resize() {
    // AC-PROTO-28 (stream level): output held in the backlog across resizes in both directions.
    let mut rig = Rig::new(30, 6);
    rig.viewers.insert(KEY, reader(KEY));
    let queue = Arc::clone(rig.queues.entry(1).or_default());
    rig.streams.attach(&rig.vt, KEY, queue, true);
    rig.pump();
    let line = "0123456789abcdefghijklmnopqrstuvwxyz-0123456789\r\n".repeat(25_000);
    rig.write_chunks(line.as_bytes());
    rig.resize(SizeMsg {
        seq: 4,
        cols: 50,
        rows: 8,
    });
    rig.write(b"after the first resize: a line long enough to wrap at every width here\r\n");
    rig.resize(SizeMsg {
        seq: 5,
        cols: 17,
        rows: 3,
    });
    rig.write(b"after the second\r\n");
    rig.pump();
    assert!(
        rig.viewer(KEY).sizes.is_empty(),
        "the markers wait behind the held bytes"
    );
    rig.viewer_mut(KEY).crediting = true;
    rig.credit_all(KEY);
    rig.pump();
    let seqs: Vec<u32> = rig.viewer(KEY).sizes.iter().map(|s| s.seq).collect();
    assert_eq!(seqs, vec![4, 5]);
    rig.assert_equal(KEY, "after both markers");
    // A stream waiting for its paint gets no marker: its paint carries the size.
    let fresh = Key { conn: 2, stream: 1 };
    rig.write(b"\x1b]2;");
    rig.write_chunks(&vec![b'x'; CONTINUATION_MAX_BYTES + 1]);
    rig.attach(fresh, false);
    rig.resize(SizeMsg {
        seq: 6,
        cols: 40,
        rows: 10,
    });
    rig.write(b"\x07done");
    rig.pump();
    let paint = rig.viewer(fresh).paints[0];
    assert_eq!((paint.cols, paint.rows), (40, 10));
    assert!(rig.viewer(fresh).sizes.is_empty());
    rig.assert_equal(fresh, "a paint at the new size");
    rig.assert_equal(KEY, "the live stream followed");
}

#[test]
fn a_new_owner_supersedes_another_connections_and_demotes_its_own() {
    // AC-PROTO-29 (stream level).
    let mut rig = Rig::new(20, 4);
    let (a, b, other) = (
        Key { conn: 1, stream: 1 },
        Key { conn: 1, stream: 2 },
        Key { conn: 2, stream: 1 },
    );
    rig.attach(a, true);
    assert_eq!(rig.streams.owner(a), Some(true));
    rig.attach(b, true);
    assert_eq!((rig.streams.owner(a), rig.streams.owner(b)), (Some(false), Some(true)));
    let viewer = Key { conn: 3, stream: 1 };
    rig.attach(viewer, false);
    rig.attach(other, true);
    rig.pump();
    assert_eq!(rig.viewer(b).closed, Some(Some(CloseReason::Superseded)));
    assert_eq!(rig.streams.owner(b), None);
    assert_eq!(rig.streams.owner(a), Some(false));
    assert_eq!(rig.streams.owner(viewer), Some(false));
    assert_eq!(rig.streams.owner(other), Some(true));
    assert_eq!(rig.viewer(a).closed, None);
    assert_eq!(rig.streams.len(), 3);
}

#[test]
fn close_follows_the_last_live_byte_and_later_attaches_still_paint() {
    // AC-PROTO-26 (stream level).
    let mut rig = Rig::new(20, 4);
    rig.viewers.insert(KEY, reader(KEY));
    let queue = Arc::clone(rig.queues.entry(1).or_default());
    rig.streams.attach(&rig.vt, KEY, queue, false);
    rig.pump();
    let mut held = "zzzzzzzzzzzzzzz\r\n".repeat(CREDIT_WINDOW / 17 + 2).into_bytes();
    held.truncate(CREDIT_WINDOW + 5);
    rig.write_chunks(&held);
    rig.write(b"bye");
    rig.streams.ended(&rig.vt, CloseReason::Exited { code: 3 });
    rig.pump();
    assert_eq!(rig.viewer(KEY).closed, None, "CLOSE waits behind held bytes");
    rig.credit_all(KEY);
    rig.pump();
    assert_eq!(rig.viewer(KEY).closed, Some(Some(CloseReason::Exited { code: 3 })));
    assert_eq!(rig.viewer(KEY).live, CREDIT_WINDOW + 8);
    rig.assert_equal(KEY, "the final screen");
    assert!(rig.streams.is_empty());
    // An attach to the ended terminal gets its paint, then the same CLOSE.
    let late = Key { conn: 2, stream: 1 };
    rig.attach(late, false);
    rig.pump();
    assert_eq!(rig.viewer(late).closed, Some(Some(CloseReason::Exited { code: 3 })));
    rig.assert_equal(late, "the late paint");
    assert!(rig.streams.is_empty());
}

#[test]
fn detach_and_a_gone_client_end_the_stream_silently() {
    let mut rig = Rig::new(20, 4);
    rig.attach(KEY, true);
    rig.pump();
    assert!(rig.streams.detach(KEY));
    assert!(!rig.streams.detach(KEY));
    rig.write(b"after the detach");
    rig.pump();
    assert_eq!(rig.viewer(KEY).live, 0);
    let gone = Key { conn: 2, stream: 1 };
    rig.attach(gone, false);
    rig.pump();
    *rig.queues[&2].gone.lock().unwrap() = true;
    rig.write(b"x");
    assert_eq!(rig.streams.owner(gone), None);
    let other = Key { conn: 3, stream: 7 };
    rig.attach(other, false);
    rig.attach(Key { conn: 3, stream: 8 }, false);
    rig.streams.detach_conn(3);
    assert!(rig.streams.is_empty());
    rig.attach(KEY, false);
    rig.streams.abort_all(&CloseReason::Killed);
    rig.pump();
    assert!(rig.streams.is_empty());
}

/// AC-VT-35: the window grew while the bytes of a clear were on their way: they meet other rows there than in the core. It is
/// painted anew, and only then: a clear that was taken before the window changes costs no paint.
#[test]
fn a_clear_that_meets_a_resize_leaves_the_mirror_equal() {
    let prompt = "\x1b]133;A\x07~/shop\r\n> \x1b]133;B\x07ls";
    let clear = |rig: &mut Rig| {
        let bytes = rig.vt.clearing(Keep::Prompt).unwrap().unwrap().bytes;
        rig.write(bytes.as_bytes());
        rig.streams.cleared();
    };
    let lines: String = (0..20).map(|n| format!("line {n}\r\n")).collect();
    let grown = |seq| SizeMsg {
        seq,
        cols: 20,
        rows: 12,
    };
    for crossing in [true, false] {
        let mut rig = Rig::new(20, 6);
        rig.attach(KEY, true);
        rig.write(format!("{lines}{prompt}").as_bytes());
        rig.pump();
        clear(&mut rig);
        if !crossing {
            rig.pump();
        }
        let mirror = rig.viewer_mut(KEY).mirror.as_mut().unwrap();
        mirror.resize(20, 12, 0, 0).unwrap();
        rig.resize(grown(1));
        rig.pump();
        rig.assert_equal(KEY, "after the clear");
        assert_eq!(rig.viewer(KEY).mirror().read_text(9).unwrap(), "~/shop\n> ls");
        assert_eq!(rig.viewer(KEY).paints.len(), if crossing { 2 } else { 1 });
        // It is over with that.
        rig.write(b" -l");
        rig.resize(SizeMsg {
            seq: 2,
            cols: 20,
            rows: 9,
        });
        rig.pump();
        rig.assert_equal(KEY, "later");
        assert_eq!(rig.viewer(KEY).paints.len(), if crossing { 2 } else { 1 });
    }
}
