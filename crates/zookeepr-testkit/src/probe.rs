//! `zk-probe`'s deciding part (M1.X1; terminal-wsl.md §Shared test fixtures, AC-VT-12/13/18, AC-SEC-10,
//! AC-PTY-02): the queries, a streaming CSI/OSC scanner, and one probe round. Pure, so the program's verdict is unit
//! tested; [`Term`] is the raw-mode terminal the program runs it over (`unix.rs`, `windows.rs`).
//!
//! A round writes the query, then a fence: DA1, or `CSI 5 n` when the query is DA1 itself. Replies come back in
//! order, so every reply to the query (a duplicate included) is read before the fence's reply, and the round needs
//! no grace period. A query passes with exactly one valid reply and nothing else read; the `osc52` query passes with
//! none.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::fmt::Write as _;

#[cfg(unix)]
pub use unix::Term;
#[cfg(windows)]
pub use windows::Term;

/// A complete 7-bit control sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seq {
    /// `ESC [ body final`; `body` holds every parameter and intermediate byte.
    Csi { body: Vec<u8>, fin: u8 },
    /// `ESC ] data`, ended by BEL (`st == false`) or `ESC \` (`st == true`).
    Osc { data: Vec<u8>, st: bool },
}

impl Seq {
    /// The sequence as bytes.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Seq::Csi { body, fin } => [b"\x1b[".as_slice(), body, &[*fin]].concat(),
            Seq::Osc { data, st } => {
                let end: &[u8] = if *st { b"\x1b\\" } else { b"\x07" };
                [b"\x1b]".as_slice(), data, end].concat()
            }
        }
    }
}

/// Longest sequence body kept; a longer one is dropped whole.
pub const MAX_SEQ: usize = 16 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

/// Finds CSI and OSC sequences in a byte stream, across chunk boundaries. Text and other escapes are skipped (a
/// DCS, SOS, PM or APC string like text: only its ESCs matter); C1 introducers are not recognised (0x9B/0x9D are
/// also UTF-8 continuation bytes).
#[derive(Debug)]
pub struct Scanner {
    state: State,
    buf: Vec<u8>,
    overflow: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        Scanner::new()
    }
}

impl Scanner {
    pub fn new() -> Scanner {
        Scanner {
            state: State::Ground,
            buf: Vec::new(),
            overflow: false,
        }
    }

    /// Feeds `bytes`; complete sequences go to `out` in order.
    pub fn feed(&mut self, bytes: &[u8], out: &mut impl FnMut(Seq)) {
        for &b in bytes {
            self.step(b, out);
        }
    }

    fn start(&mut self, state: State) {
        self.buf.clear();
        self.overflow = false;
        self.state = state;
    }

    fn push(&mut self, b: u8) {
        if self.buf.len() < MAX_SEQ {
            self.buf.push(b);
        } else {
            self.overflow = true;
        }
    }

    fn esc(&mut self, b: u8) {
        match b {
            b'[' => self.start(State::Csi),
            b']' => self.start(State::Osc),
            0x1b => self.state = State::Esc,
            _ => self.state = State::Ground,
        }
    }

    fn emit(&mut self, seq: impl FnOnce(Vec<u8>) -> Seq, out: &mut impl FnMut(Seq)) {
        self.state = State::Ground;
        if !self.overflow {
            out(seq(std::mem::take(&mut self.buf)));
        }
    }

    fn step(&mut self, b: u8, out: &mut impl FnMut(Seq)) {
        match self.state {
            State::Ground => {
                if b == 0x1b {
                    self.state = State::Esc;
                }
            }
            State::Esc => self.esc(b),
            State::Csi => match b {
                0x40..=0x7e => self.emit(|body| Seq::Csi { body, fin: b }, out),
                0x20..=0x3f => self.push(b),
                0x1b => self.state = State::Esc,
                0x18 | 0x1a => self.state = State::Ground,
                _ => {}
            },
            State::Osc => match b {
                0x07 => self.emit(|data| Seq::Osc { data, st: false }, out),
                0x1b => self.state = State::OscEsc,
                0x18 | 0x1a => self.state = State::Ground,
                _ => self.push(b),
            },
            State::OscEsc => {
                if b == b'\\' {
                    self.emit(|data| Seq::Osc { data, st: true }, out);
                } else {
                    // ESC aborts the OSC and starts the next sequence.
                    self.esc(b);
                }
            }
        }
    }
}

/// What a query is answered with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Da1,
    Status,
    Cursor,
    /// `OSC 7501;?` ended by ST (`true`) or BEL.
    Program(bool),
    /// OSC 52 write + read: never answered.
    Clipboard,
    /// An OSC 10 (foreground) or 11 (background) colour query: `OSC <n>;rgb:…`.
    Colour(&'static [u8]),
}

/// One query of the probe.
#[derive(Debug, PartialEq, Eq)]
pub struct Query {
    pub name: &'static str,
    pub bytes: &'static [u8],
    answer: Answer,
}

/// The queries, by name: `da1`, `dsr` (`CSI 5 n`), `cpr` (`CSI 6 n`), `osc7501` (ST), `osc7501-bel` and `osc52`
/// (a clipboard write, then a clipboard read; it expects no reply), `osc10` and `osc11` (the colour queries, answered
/// from the display facts).
pub const QUERIES: [Query; 8] = [
    Query {
        name: "da1",
        bytes: b"\x1b[c",
        answer: Answer::Da1,
    },
    Query {
        name: "dsr",
        bytes: b"\x1b[5n",
        answer: Answer::Status,
    },
    Query {
        name: "cpr",
        bytes: b"\x1b[6n",
        answer: Answer::Cursor,
    },
    Query {
        name: "osc7501",
        bytes: b"\x1b]7501;?\x1b\\",
        answer: Answer::Program(true),
    },
    Query {
        name: "osc7501-bel",
        bytes: b"\x1b]7501;?\x07",
        answer: Answer::Program(false),
    },
    Query {
        name: "osc52",
        bytes: b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07",
        answer: Answer::Clipboard,
    },
    Query {
        name: "osc10",
        bytes: b"\x1b]10;?\x1b\\",
        answer: Answer::Colour(b"10;"),
    },
    Query {
        name: "osc11",
        bytes: b"\x1b]11;?\x1b\\",
        answer: Answer::Colour(b"11;"),
    },
];

/// The only DA1 reply libghostty-vt gives (and the only one accepted).
pub const DA1_REPLY: &[u8] = b"\x1b[?62;22c";

/// The query called `name`.
pub fn query(name: &str) -> Option<&'static Query> {
    QUERIES.iter().find(|q| q.name == name)
}

impl Query {
    /// Whether `seq` is shaped like a reply to this query (valid or not).
    fn answered_by(&self, seq: &Seq) -> bool {
        match (self.answer, seq) {
            (Answer::Da1, Seq::Csi { body, fin: b'c' }) => body.first() == Some(&b'?'),
            (Answer::Status, Seq::Csi { fin: b'n', .. }) | (Answer::Cursor, Seq::Csi { fin: b'R', .. }) => true,
            (Answer::Program(_), Seq::Osc { data, .. }) => data.starts_with(b"7501;"),
            (Answer::Clipboard, Seq::Osc { data, .. }) => data.starts_with(b"52;"),
            (Answer::Colour(n), Seq::Osc { data, .. }) => data.starts_with(n),
            _ => false,
        }
    }

    /// Whether `seq` is a correct reply.
    fn valid(&self, seq: &Seq) -> bool {
        match (self.answer, seq) {
            (Answer::Da1, seq) => seq.encode() == DA1_REPLY,
            (Answer::Status, Seq::Csi { body, .. }) => body == b"0",
            (Answer::Cursor, Seq::Csi { body, .. }) => {
                let mut parts = body.split(|&b| b == b';');
                let mut number = || {
                    parts
                        .next()
                        .is_some_and(|p| !p.is_empty() && p.iter().all(u8::is_ascii_digit) && p.first() != Some(&b'0'))
                };
                number() && number() && parts.next().is_none()
            }
            (Answer::Program(st), Seq::Osc { data, st: ended }) => data.starts_with(b"7501;?:") && *ended == st,
            (Answer::Colour(n), Seq::Osc { data, .. }) => data.strip_prefix(n).is_some_and(|c| c.starts_with(b"rgb:")),
            _ => false,
        }
    }

    /// How many replies a passing round reads.
    fn expected(&self) -> usize {
        usize::from(self.answer != Answer::Clipboard)
    }

    /// The fence written after this query.
    fn fence(&self) -> &'static Query {
        // `dsr` for DA1, else `da1`.
        &QUERIES[usize::from(self.answer == Answer::Da1)]
    }
}

/// One query and its fence, fed what the terminal sends back.
#[derive(Debug)]
pub struct Round {
    pub query: &'static Query,
    scanner: Scanner,
    /// Replies to the query read before the fence's reply.
    pub replies: Vec<Seq>,
    /// The fence's reply arrived.
    pub fenced: bool,
    /// Every byte read.
    pub raw: Vec<u8>,
}

impl Round {
    pub fn new(query: &'static Query) -> Round {
        Round {
            query,
            scanner: Scanner::new(),
            replies: Vec::new(),
            fenced: false,
            raw: Vec::new(),
        }
    }

    /// The bytes to write: the query, then the fence.
    pub fn writes(&self) -> Vec<u8> {
        [self.query.bytes, self.query.fence().bytes].concat()
    }

    /// Feeds bytes read; returns whether the round is over (the fence's reply arrived).
    pub fn feed(&mut self, bytes: &[u8]) -> bool {
        self.raw.extend_from_slice(bytes);
        let (query, fence) = (self.query, self.query.fence());
        let mut seqs = Vec::new();
        self.scanner.feed(bytes, &mut |seq| seqs.push(seq));
        // What follows the fence's reply is not a reply; `clean` sees it in `raw`.
        for seq in seqs {
            if self.fenced {
                break;
            }
            if query.answered_by(&seq) {
                self.replies.push(seq);
            } else if fence.answered_by(&seq) && fence.valid(&seq) {
                self.fenced = true;
            }
        }
        self.fenced
    }

    /// Whether the raw bytes are exactly the replies and the fence's reply: the fence answered, and nothing else
    /// came (no echo, no text, no other sequence, nothing after the fence).
    fn clean(&self) -> bool {
        let mut expected: Vec<u8> = self.replies.iter().flat_map(Seq::encode).collect();
        expected.extend_from_slice(match self.query.fence().answer {
            Answer::Status => b"\x1b[0n",
            _ => DA1_REPLY,
        });
        self.raw == expected
    }

    /// The verdict: clean, with exactly the expected number of valid replies.
    pub fn passed(&self) -> bool {
        self.clean() && self.replies.len() == self.query.expected() && self.replies.iter().all(|r| self.query.valid(r))
    }

    /// `query=<name> replies=<n> fenced=<0|1> clean=<0|1> ok=<0|1> reply=<hex|-> raw=<hex|->`.
    pub fn report(&self) -> String {
        let reply = self
            .replies
            .first()
            .map_or_else(|| "-".to_owned(), |r| hex(&r.encode()));
        let raw = if self.raw.is_empty() {
            "-".to_owned()
        } else {
            hex(&self.raw)
        };
        format!(
            "query={} replies={} fenced={} clean={} ok={} reply={reply} raw={raw}",
            self.query.name,
            self.replies.len(),
            u8::from(self.fenced),
            u8::from(self.clean()),
            u8::from(self.passed()),
        )
    }
}

/// Lowercase hex, two digits per byte.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The value of `key` in a report line (`key=value` words).
pub fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace()
        .filter_map(|w| w.split_once('='))
        .find_map(|(k, v)| (k == key).then_some(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(chunks: &[&[u8]]) -> Vec<Seq> {
        let mut s = Scanner::new();
        let mut v = Vec::new();
        for c in chunks {
            s.feed(c, &mut |q| v.push(q));
        }
        v
    }

    fn csi(body: &[u8], fin: u8) -> Seq {
        Seq::Csi {
            body: body.to_vec(),
            fin,
        }
    }

    fn osc(data: &[u8], st: bool) -> Seq {
        Seq::Osc {
            data: data.to_vec(),
            st,
        }
    }

    fn q(name: &str) -> &'static Query {
        query(name).unwrap()
    }

    /// A round fed `chunks`, one at a time; panics when it ends before the last chunk.
    fn round(name: &str, chunks: &[&[u8]]) -> Round {
        let mut r = Round::new(q(name));
        for (i, c) in chunks.iter().enumerate() {
            let done = r.feed(c);
            assert_eq!(done, i + 1 == chunks.len() && r.fenced, "chunk {i}");
        }
        r
    }

    const PROGRAM: &[u8] = b"\x1b]7501;?:states=idle\x1b\\";

    #[test]
    fn scanner_splits_csi_and_osc_across_chunks() {
        let v = scan(&[b"hi\x1b]7501;?\x1b", b"\\x\x1b[?62;2", b"2c\x1b]133;A\x07"]);
        assert_eq!(
            v,
            vec![osc(b"7501;?", true), csi(b"?62;22", b'c'), osc(b"133;A", false)]
        );
        // Every byte offset of every split gives the same sequences.
        let all: &[u8] = b"a\x1b[1;2Rb\x1b]52;c;?\x07\x1bPq\x1b\\\x1b[c";
        for cut in 0..=all.len() {
            assert_eq!(
                scan(&[&all[..cut], &all[cut..]]),
                vec![csi(b"1;2", b'R'), osc(b"52;c;?", false), csi(b"", b'c')],
                "cut {cut}"
            );
        }
    }

    #[test]
    fn scanner_aborts_and_skips() {
        // ESC inside an OSC starts the next sequence; CAN and SUB abort.
        assert_eq!(scan(&[b"\x1b]7;file://x\x1b[6n"]), vec![csi(b"6", b'n')]);
        assert_eq!(scan(&[b"\x1b]0;t\x18\x1b[c"]), vec![csi(b"", b'c')]);
        assert_eq!(scan(&[b"\x1b[1\x1a\x1b]0;t\x1a\x1b[2n"]), vec![csi(b"2", b'n')]);
        assert_eq!(
            scan(&[b"\x1b[1\x185n\x1b]0;t\x18x\x07"]),
            vec![],
            "CAN in a CSI and in an OSC"
        );
        assert_eq!(scan(&[b"\x1b[1\x1b[2n"]), vec![csi(b"2", b'n')], "ESC in a CSI");
        // ESC ESC stays an escape; another escape (ESC 7) is not a sequence.
        assert_eq!(scan(&[b"\x1b\x1b[c\x1b7x"]), vec![csi(b"", b'c')]);
        // DCS, SOS, PM, APC strings are skipped like text; an ESC in them starts a sequence.
        for intro in *b"PX^_" {
            assert_eq!(
                scan(&[&[0x1b, intro], b"1$r0m\x1b\\\x1b[c"]),
                vec![csi(b"", b'c')],
                "{}",
                intro as char
            );
        }
        assert_eq!(scan(&[b"\x1bPq\x1b[c"]), vec![csi(b"", b'c')], "ESC [ ends the string");
        assert_eq!(
            scan(&[b"\x1bPq\x18[c\x1b[5n"]),
            vec![csi(b"5", b'n')],
            "CAN ends the string"
        );
        // C0 controls inside a CSI are ignored; a byte outside the CSI ranges too.
        assert_eq!(scan(&[b"\x1b[1\n2\x7fR"]), vec![csi(b"12", b'R')]);
    }

    #[test]
    fn scanner_drops_oversized_sequences() {
        let mut long = b"\x1b]".to_vec();
        long.extend(std::iter::repeat_n(b'x', MAX_SEQ));
        long.extend_from_slice(b"\x07\x1b]");
        long.extend(std::iter::repeat_n(b'y', MAX_SEQ + 1));
        long.extend_from_slice(b"\x07\x1b[c");
        let v = scan(&[&long]);
        assert_eq!(v.len(), 2);
        assert!(matches!(&v[0], Seq::Osc { data, .. } if data.len() == MAX_SEQ));
        assert_eq!(v[1], csi(b"", b'c'));
        let mut csi_long = b"\x1b[".to_vec();
        csi_long.extend(std::iter::repeat_n(b'1', MAX_SEQ + 1));
        csi_long.extend_from_slice(b"R\x1b[0n");
        assert_eq!(scan(&[&csi_long]), vec![csi(b"0", b'n')]);
    }

    #[test]
    fn encode_round_trips() {
        for seq in [csi(b"?62;22", b'c'), osc(b"7501;?:x", true), osc(b"52;c;?", false)] {
            assert_eq!(scan(&[&seq.encode()]), vec![seq]);
        }
        assert_eq!(csi(b"?62;22", b'c').encode(), DA1_REPLY);
        assert_eq!(osc(b"a", true).encode(), b"\x1b]a\x1b\\");
        assert_eq!(osc(b"a", false).encode(), b"\x1b]a\x07");
    }

    #[test]
    fn writes_are_the_query_then_its_fence() {
        assert_eq!(Round::new(q("da1")).writes(), b"\x1b[c\x1b[5n");
        assert_eq!(Round::new(q("dsr")).writes(), b"\x1b[5n\x1b[c");
        assert_eq!(
            Round::new(q("osc52")).writes(),
            b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07\x1b[c"
        );
        assert_eq!(query("nope"), None);
        assert_eq!(
            QUERIES.iter().map(|q| q.name).collect::<Vec<_>>(),
            ["da1", "dsr", "cpr", "osc7501", "osc7501-bel", "osc52", "osc10", "osc11"]
        );
    }

    #[test]
    fn one_valid_reply_passes() {
        for (name, reply) in [
            ("da1", DA1_REPLY),
            ("dsr", b"\x1b[0n".as_slice()),
            ("cpr", b"\x1b[1;4R".as_slice()),
            ("cpr", b"\x1b[24;80R".as_slice()),
            ("osc7501", PROGRAM),
            ("osc7501-bel", b"\x1b]7501;?:states=idle\x07".as_slice()),
            ("osc10", b"\x1b]10;rgb:d0d0/d0d0/d0d0\x1b\\".as_slice()),
            ("osc11", b"\x1b]11;rgb:0000/0000/0000\x07".as_slice()),
        ] {
            let fence: &[u8] = if name == "da1" { b"\x1b[0n" } else { DA1_REPLY };
            let r = round(name, &[reply, fence]);
            assert!(r.passed(), "{name}: {}", r.report());
            assert_eq!(r.replies.len(), 1);
            assert_eq!(
                r.report(),
                format!(
                    "query={name} replies=1 fenced=1 clean=1 ok=1 reply={} raw={}",
                    hex(reply),
                    hex(&[reply, fence].concat())
                )
            );
        }
        // The clipboard query passes with nothing but the fence.
        let r = round("osc52", &[DA1_REPLY]);
        assert!(r.passed());
        assert_eq!(
            r.report(),
            format!(
                "query=osc52 replies=0 fenced=1 clean=1 ok=1 reply=- raw={}",
                hex(DA1_REPLY)
            )
        );
    }

    #[test]
    fn missing_duplicate_and_invalid_replies_fail() {
        // No reply before the fence.
        let r = round("dsr", &[DA1_REPLY]);
        assert!(!r.passed() && r.fenced && r.replies.is_empty());
        // A duplicate.
        let r = round("cpr", &[b"\x1b[1;4R\x1b[1;4R", DA1_REPLY]);
        assert_eq!((r.passed(), r.replies.len()), (false, 2));
        let r = round("da1", &[DA1_REPLY, DA1_REPLY, b"\x1b[0n"]);
        assert_eq!(
            (r.passed(), r.replies.len()),
            (false, 2),
            "a second DA1 is not the fence"
        );
        // Never fenced.
        let r = round("da1", &[DA1_REPLY]);
        assert!(!r.passed() && !r.fenced);
        assert!(r.report().contains(" fenced=0 clean=0 ok=0 "), "{}", r.report());
        // Wrong values.
        for (name, reply) in [
            ("da1", b"\x1b[?1;0c".as_slice()),
            ("da1", b"\x1b[?62;22;1c".as_slice()),
            ("dsr", b"\x1b[3n".as_slice()),
            ("cpr", b"\x1b[1R".as_slice()),
            ("cpr", b"\x1b[1;4;5R".as_slice()),
            ("cpr", b"\x1b[;4R".as_slice()),
            ("cpr", b"\x1b[1;R".as_slice()),
            ("cpr", b"\x1b[0;4R".as_slice()),
            ("cpr", b"\x1b[1;:4R".as_slice()),
            ("osc7501", b"\x1b]7501;?:states=idle\x07".as_slice()),
            ("osc7501-bel", PROGRAM),
            ("osc7501", b"\x1b]7501;state=idle\x1b\\".as_slice()),
        ] {
            let fence: &[u8] = if name == "da1" { b"\x1b[0n" } else { DA1_REPLY };
            let r = round(name, &[reply, fence]);
            assert_eq!(r.replies.len(), 1, "{name} {reply:?} is shaped like a reply");
            assert!(r.fenced && !r.passed(), "{name} {reply:?}");
            assert!(r.report().contains(" clean=1 ok=0 "), "{}", r.report());
        }
        // A clipboard reply.
        let r = round("osc52", &[b"\x1b]52;c;aGVsbG8=\x07", DA1_REPLY]);
        assert!(!r.passed() && r.replies.len() == 1);
        // A fence that answers wrongly does not end the round.
        let mut r = Round::new(q("dsr"));
        assert!(!r.feed(b"\x1b[0n\x1b[?1;0c"));
        assert!(!r.fenced && !r.passed());
    }

    #[test]
    fn stray_bytes_fail() {
        // Echo of the query, text, another sequence, or anything after the fence.
        for chunks in [
            [b"\x1b[c\x1b[0n".as_slice(), DA1_REPLY],
            [b"x\x1b[0n".as_slice(), DA1_REPLY],
            [b"\x1b]0;t\x07\x1b[0n".as_slice(), DA1_REPLY],
            [b"\x1b[0n".as_slice(), b"\x1b[?62;22c\x1b[0n".as_slice()],
            [b"\x1b[0n".as_slice(), b"\x1b[?62;22cx".as_slice()],
        ] {
            let r = round("dsr", &chunks);
            assert!(r.fenced && !r.passed(), "{chunks:?}");
            assert!(r.report().contains(" clean=0 ok=0 "), "{}", r.report());
        }
        // A reply after the fence is not counted.
        let r = round("dsr", &[b"\x1b[0n", b"\x1b[?62;22c\x1b[0n"]);
        assert_eq!(r.replies.len(), 1);
        let r = round("osc52", &[b"\r\n", DA1_REPLY]);
        assert!(!r.passed() && r.replies.is_empty());
    }

    #[test]
    fn report_helpers() {
        assert_eq!(hex(b""), "");
        assert_eq!(hex(b"\x1b[c\xff"), "1b5b63ff");
        let line = "query=da1 replies=1 ok=1";
        assert_eq!(field(line, "replies"), Some("1"));
        assert_eq!(field(line, "query"), Some("da1"));
        assert_eq!(field(line, "raw"), None);
        let empty = Round::new(q("da1"));
        assert_eq!(
            empty.report(),
            "query=da1 replies=0 fenced=0 clean=0 ok=0 reply=- raw=-"
        );
    }
}
