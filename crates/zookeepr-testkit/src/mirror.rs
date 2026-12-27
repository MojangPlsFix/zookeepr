//! `Mirror`: one attach stream kept the way the app keeps it (testing/E2E.md §2.6), a `zookeepr-vt` terminal fed
//! only from attach frames. `PAINT_BEGIN` replaces the terminal with a fresh one at the painted size, paint and
//! live `DATA` are parsed into it, `SIZE_APPLIED` resizes it, and live bytes are credited as they arrive.
//!
//! Every protocol rule a viewer can check alone is checked as frames arrive (AC-PROTO-16): no `DATA` before the
//! first `PAINT_BEGIN`, no `PAINT_BEGIN` while a paint is open, matching `paint_seq`s, no `SIZE_APPLIED` inside a
//! paint, no frame after `CLOSE`. A violation is an `Err` naming it.

use std::collections::VecDeque;

use serde_json::Value;
use zookeepr_proto::frame::{CloseReason, Frame, Kind, PaintBegin, Payload, SizeMsg};
use zookeepr_vt::{Cell, Hooks, Terminal};

use crate::Must;

/// Raw bytes kept per stream for the `t_<id>.vt` artefact.
pub const RAW_KEEP: usize = 4 << 20;

/// Largest live `DATA` chunk the daemon may send.
pub const MAX_LIVE_CHUNK: usize = 64 << 10;

/// What a viewer and the daemon must agree on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    /// `[x, y]` in the active area.
    pub cursor: [u16; 2],
    pub alt_screen: bool,
    /// History plus screen, as `terminal.read` renders it.
    pub text: String,
}

impl Screen {
    /// A `terminal.read` result.
    pub fn from_read(read: &Value) -> Screen {
        let num = |key: &str| u16::try_from(read[key].as_u64().must(format!("terminal.read {key}"))).must(key);
        let cursor = &read["cursor"];
        let at = |i: usize| u16::try_from(cursor[i].as_u64().must("terminal.read cursor")).must("cursor");
        Screen {
            cols: num("cols"),
            rows: num("rows"),
            cursor: [at(0), at(1)],
            alt_screen: read["alt_screen"].as_bool().must("terminal.read alt_screen"),
            text: read["text"].as_str().must("terminal.read text").to_owned(),
        }
    }
}

/// One attach stream.
pub struct Mirror {
    pub stream: u32,
    /// The core's terminals run behind a console host (ConPTY): growing brings no scrollback back.
    pub console_host: bool,
    vt: Option<Terminal>,
    pub painting: bool,
    pub paints: Vec<PaintBegin>,
    pub paint_ends: usize,
    /// Paint bytes of the current or last paint.
    pub paint_bytes: usize,
    /// Live bytes received in total.
    pub live: usize,
    /// Live bytes not credited yet.
    pub uncredited: usize,
    pub peak_uncredited: usize,
    /// Credit every live byte as it arrives (the default).
    pub crediting: bool,
    pub sizes: Vec<SizeMsg>,
    pub closed: Option<Option<CloseReason>>,
    /// Frame kinds in arrival order.
    pub kinds: Vec<Kind>,
    raw: VecDeque<u8>,
}

impl Mirror {
    pub fn new(stream: u32) -> Mirror {
        Mirror {
            stream,
            console_host: false,
            vt: None,
            painting: false,
            paints: Vec::new(),
            paint_ends: 0,
            paint_bytes: 0,
            live: 0,
            uncredited: 0,
            peak_uncredited: 0,
            crediting: true,
            sizes: Vec::new(),
            closed: None,
            kinds: Vec::new(),
            raw: VecDeque::new(),
        }
    }

    /// Whether a paint completed and none is open.
    pub fn live_now(&self) -> bool {
        self.paint_ends > 0 && !self.painting
    }

    /// The mirror terminal; panics before the first paint.
    pub fn vt(&self) -> &Terminal {
        self.vt
            .as_ref()
            .must(format!("stream {} was never painted", self.stream))
    }

    /// The last [`RAW_KEEP`] bytes of every `DATA` frame (paint and live), for artefacts.
    pub fn raw(&self) -> Vec<u8> {
        self.raw.iter().copied().collect()
    }

    /// The mirror's screen, read like `terminal.read {lines}`.
    pub fn screen(&self, lines: usize) -> Screen {
        let vt = self.vt();
        let (cols, rows) = vt.size().must("mirror size");
        let (x, y) = vt.cursor().must("mirror cursor");
        Screen {
            cols,
            rows,
            cursor: [x, y],
            alt_screen: vt.is_alt_screen().must("mirror alt screen"),
            text: vt.read_text(lines).must("mirror text"),
        }
    }

    /// History plus screen text (everything the mirror holds).
    pub fn text(&self) -> String {
        self.vt().read_text(usize::MAX).must("mirror text")
    }

    pub fn cell(&self, x: u16, y: u32) -> Cell {
        self.vt().cell(x, y).must(format!("mirror cell {x},{y}"))
    }

    /// The first visible cell whose text is `text`, as `(x, y)`.
    pub fn find_cell(&self, text: &str) -> Option<(u16, u32)> {
        let (cols, rows) = self.vt().size().must("mirror size");
        (0..u32::from(rows))
            .flat_map(|y| (0..cols).map(move |x| (x, y)))
            .find(|&(x, y)| self.cell(x, y).text == text)
    }

    /// The mirror equals the daemon's `terminal.read` result (taken with the same `lines`): size, cursor,
    /// alt-screen flag and text (AC-PROTO-17 at wire level).
    #[track_caller]
    pub fn assert_matches(&self, read: &Value) {
        let daemon = Screen::from_read(read);
        let lines = daemon.text.lines().count().max(1);
        let ours = self.screen(lines);
        assert_eq!(
            (ours.cols, ours.rows, ours.cursor, ours.alt_screen),
            (daemon.cols, daemon.rows, daemon.cursor, daemon.alt_screen),
            "stream {}: mirror geometry differs from the daemon",
            self.stream
        );
        if ours.text != daemon.text {
            let at = ours
                .text
                .lines()
                .zip(daemon.text.lines())
                .position(|(a, b)| a != b)
                .unwrap_or(ours.text.lines().count().min(daemon.text.lines().count()));
            panic!(
                "stream {}: mirror text differs from the daemon at line {at}: mirror {:?} daemon {:?}",
                self.stream,
                ours.text.lines().nth(at),
                daemon.text.lines().nth(at)
            );
        }
    }

    fn keep_raw(&mut self, bytes: &[u8]) {
        self.raw.extend(bytes);
        let over = self.raw.len().saturating_sub(RAW_KEEP);
        self.raw.drain(..over);
    }

    /// Applies one frame of this stream; returns the live bytes to credit now. [`Mirror::kinds`] records the frames
    /// applied without error.
    pub fn apply(&mut self, frame: &Frame) -> Result<Option<u32>, String> {
        let credit = self.apply_payload(frame)?;
        self.kinds.push(frame.kind());
        Ok(credit)
    }

    fn apply_payload(&mut self, frame: &Frame) -> Result<Option<u32>, String> {
        let stream = self.stream;
        if self.closed.is_some() {
            return Err(format!("stream {stream}: {:?} after CLOSE", frame.kind()));
        }
        let payload = frame
            .parse_payload()
            .map_err(|err| format!("stream {stream}: bad payload: {err:?}"))?;
        match payload {
            Payload::PaintBegin(begin) => {
                if self.painting {
                    return Err(format!("stream {stream}: PAINT_BEGIN before the outstanding PAINT_END"));
                }
                let expected = self.paints.len() as u64 + 1;
                if begin.paint_seq != expected {
                    return Err(format!(
                        "stream {stream}: paint_seq {} (expected {expected})",
                        begin.paint_seq
                    ));
                }
                let vt = Terminal::new(begin.cols, begin.rows, Hooks::new())
                    .and_then(|mut vt| vt.set_resize_pulls_scrollback(!self.console_host).map(|()| vt))
                    .map_err(|err| format!("stream {stream}: mirror terminal: {err}"))?;
                self.vt = Some(vt);
                self.painting = true;
                self.paint_bytes = 0;
                self.paints.push(begin);
            }
            Payload::PaintEnd(end) => {
                if !self.painting {
                    return Err(format!("stream {stream}: PAINT_END without PAINT_BEGIN"));
                }
                if Some(end.paint_seq) != self.paints.last().map(|p| p.paint_seq) {
                    return Err(format!("stream {stream}: PAINT_END paint_seq {}", end.paint_seq));
                }
                self.painting = false;
                self.paint_ends += 1;
            }
            Payload::Data(bytes) => {
                let Some(vt) = self.vt.as_mut() else {
                    return Err(format!("stream {stream}: DATA before the first PAINT_BEGIN"));
                };
                vt.write(bytes);
                let len = bytes.len();
                self.keep_raw(bytes);
                if self.painting {
                    self.paint_bytes += len;
                    return Ok(None);
                }
                if len > MAX_LIVE_CHUNK {
                    return Err(format!("stream {stream}: live DATA chunk of {len} bytes"));
                }
                self.live += len;
                self.uncredited += len;
                self.peak_uncredited = self.peak_uncredited.max(self.uncredited);
                if self.crediting {
                    let n = std::mem::take(&mut self.uncredited);
                    return Ok(Some(u32::try_from(n).map_err(|_| "credit overflow".to_owned())?));
                }
            }
            Payload::SizeApplied(size) => {
                if self.painting {
                    return Err(format!("stream {stream}: SIZE_APPLIED inside a paint"));
                }
                let Some(vt) = self.vt.as_mut() else {
                    return Err(format!("stream {stream}: SIZE_APPLIED before the first paint"));
                };
                vt.resize(size.cols, size.rows, 0, 0)
                    .map_err(|err| format!("stream {stream}: mirror resize: {err}"))?;
                self.sizes.push(size);
            }
            Payload::Close(reason) => self.closed = Some(reason),
            other => return Err(format!("stream {stream}: unexpected {other:?}")),
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zookeepr_proto::frame::PaintEnd;

    fn begin(seq: u64, cols: u16, rows: u16) -> Frame {
        let paint = PaintBegin {
            paint_seq: seq,
            cols,
            rows,
            history_lines: 0,
            recovery: false,
        };
        Frame::paint_begin(1, &paint)
    }

    fn end(seq: u64) -> Frame {
        Frame::paint_end(1, &PaintEnd { paint_seq: seq })
    }

    fn data(bytes: &[u8]) -> Frame {
        Frame::new(1, Kind::Data, bytes.to_vec()).unwrap()
    }

    #[test]
    fn paint_then_live_credits_live_bytes_only() {
        let mut m = Mirror::new(1);
        assert!(!m.live_now(), "never painted");
        assert!(
            m.apply(&data(b"x"))
                .unwrap_err()
                .contains("before the first PAINT_BEGIN")
        );
        assert_eq!(m.apply(&begin(1, 20, 5)).unwrap(), None);
        assert!(!m.live_now());
        assert_eq!(m.apply(&data(b"painted\r\n")).unwrap(), None);
        assert_eq!(m.paint_bytes, 9);
        assert_eq!(m.apply(&end(1)).unwrap(), None);
        assert!(m.live_now());
        assert_eq!(m.apply(&data(b"live")).unwrap(), Some(4));
        assert_eq!((m.live, m.uncredited, m.peak_uncredited), (4, 0, 4));
        m.crediting = false;
        assert_eq!(m.apply(&data(b"ab")).unwrap(), None);
        assert_eq!(m.apply(&data(b"c")).unwrap(), None);
        assert_eq!((m.live, m.uncredited, m.peak_uncredited), (7, 3, 4));
        assert_eq!(m.text(), "painted\nliveabc");
        assert_eq!(m.raw(), b"painted\r\nliveabc");
        let s = m.screen(10);
        assert_eq!((s.cols, s.rows, s.cursor, s.alt_screen), (20, 5, [7, 1], false));
        assert_eq!(m.find_cell("v"), Some((2, 1)));
        assert_eq!(m.find_cell("Z"), None);
        assert_eq!(
            m.kinds,
            vec![
                Kind::PaintBegin,
                Kind::Data,
                Kind::PaintEnd,
                Kind::Data,
                Kind::Data,
                Kind::Data
            ]
        );
    }

    #[test]
    fn protocol_violations_are_errors() {
        let mut m = Mirror::new(1);
        assert!(
            m.apply(&begin(2, 10, 2))
                .unwrap_err()
                .contains("paint_seq 2 (expected 1)")
        );
        assert!(m.apply(&end(1)).unwrap_err().contains("PAINT_END without PAINT_BEGIN"));
        m.apply(&begin(1, 10, 2)).unwrap();
        assert!(m.apply(&begin(2, 10, 2)).unwrap_err().contains("outstanding PAINT_END"));
        let applied = Frame::size_applied(
            1,
            SizeMsg {
                seq: 1,
                cols: 12,
                rows: 3,
            },
        );
        assert!(m.apply(&applied).unwrap_err().contains("inside a paint"));
        assert!(m.apply(&end(7)).unwrap_err().contains("paint_seq 7"));
        m.apply(&end(1)).unwrap();
        let big = vec![b'a'; MAX_LIVE_CHUNK + 1];
        assert!(m.apply(&data(&big)).unwrap_err().contains("live DATA chunk"));
        assert_eq!(
            m.apply(&data(&big[1..])).unwrap(),
            Some(MAX_LIVE_CHUNK as u32),
            "64 KiB is allowed"
        );
        m.apply(&applied).unwrap();
        assert_eq!(m.screen(1).cols, 12);
        assert_eq!(m.sizes.len(), 1);
        // A second paint replaces the terminal.
        m.apply(&begin(2, 30, 4)).unwrap();
        m.apply(&end(2)).unwrap();
        assert_eq!((m.screen(1).cols, m.text()), (30, String::new()));
        m.apply(&Frame::close(1, Some(&CloseReason::Killed))).unwrap();
        assert_eq!(m.closed, Some(Some(CloseReason::Killed)));
        assert!(m.apply(&data(b"x")).unwrap_err().contains("after CLOSE"));
    }

    #[test]
    fn size_applied_before_paint_and_unexpected_kinds() {
        let mut m = Mirror::new(1);
        let applied = Frame::size_applied(
            1,
            SizeMsg {
                seq: 1,
                cols: 12,
                rows: 3,
            },
        );
        assert!(m.apply(&applied).unwrap_err().contains("before the first paint"));
        assert!(m.apply(&Frame::credit(1, 5)).unwrap_err().contains("unexpected"));
    }

    #[test]
    fn raw_keeps_the_tail() {
        let mut m = Mirror::new(1);
        m.keep_raw(&vec![1u8; RAW_KEEP]);
        m.keep_raw(&[2, 3]);
        let raw = m.raw();
        assert_eq!(raw.len(), RAW_KEEP);
        assert_eq!(&raw[RAW_KEEP - 3..], &[1, 2, 3]);
    }

    #[test]
    fn matches_a_read_result() {
        let mut m = Mirror::new(1);
        m.apply(&begin(1, 10, 3)).unwrap();
        m.apply(&data(b"a\r\nb")).unwrap();
        m.apply(&end(1)).unwrap();
        let read = serde_json::json!({"cols":10,"rows":3,"alt_screen":false,"cursor":[1,1],"text":"a\nb"});
        m.assert_matches(&read);
        let other = serde_json::json!({"cols":10,"rows":3,"alt_screen":false,"cursor":[1,1],"text":"a\nc"});
        let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.assert_matches(&other))).unwrap_err();
        assert!(err.downcast::<String>().unwrap().contains("at line 1"));
        let moved = serde_json::json!({"cols":10,"rows":3,"alt_screen":false,"cursor":[0,1],"text":"a\nb"});
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.assert_matches(&moved))).is_err());
        assert_eq!(Screen::from_read(&read).cursor, [1, 1]);
    }
}
