//! Streaming scanner for CSI and OSC sequences (7-bit forms only), state kept across chunk boundaries.
//! Text, other escapes and DCS/SOS/PM/APC strings are skipped. 8-bit C1 introducers are not recognised because
//! 0x9B/0x9D also occur as UTF-8 continuation bytes.

/// A complete control sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seq {
    /// `ESC [ body final`: `body` is every parameter/intermediate byte between `[` and the final byte.
    Csi { body: Vec<u8>, fin: u8 },
    /// `ESC ] data` terminated by BEL (`st == false`) or `ESC \` (`st == true`).
    Osc { data: Vec<u8>, st: bool },
}

/// Longest sequence kept; longer ones are dropped.
const MAX_LEN: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Str,
    StrEsc,
}

pub struct Scanner {
    state: State,
    buf: Vec<u8>,
    overflow: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            buf: Vec::new(),
            overflow: false,
        }
    }

    /// True when the scanner is between sequences.
    pub fn at_ground(&self) -> bool {
        self.state == State::Ground
    }

    pub fn feed(&mut self, bytes: &[u8], mut out: impl FnMut(Seq)) {
        for &b in bytes {
            self.step(b, &mut out);
        }
    }

    fn start(&mut self, state: State) {
        self.buf.clear();
        self.overflow = false;
        self.state = state;
    }

    fn push(&mut self, b: u8) {
        if self.buf.len() < MAX_LEN {
            self.buf.push(b);
        } else {
            self.overflow = true;
        }
    }

    fn esc(&mut self, b: u8) {
        self.state = match b {
            b'[' => return self.start(State::Csi),
            b']' => return self.start(State::Osc),
            b'P' | b'X' | b'^' | b'_' => State::Str,
            0x1b => State::Esc,
            _ => State::Ground,
        };
    }

    fn emit_osc(&mut self, st: bool, out: &mut impl FnMut(Seq)) {
        self.state = State::Ground;
        if !self.overflow {
            out(Seq::Osc {
                data: std::mem::take(&mut self.buf),
                st,
            });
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
                0x40..=0x7e => {
                    self.state = State::Ground;
                    if !self.overflow {
                        out(Seq::Csi {
                            body: std::mem::take(&mut self.buf),
                            fin: b,
                        });
                    }
                }
                0x20..=0x3f => self.push(b),
                0x1b => self.state = State::Esc,
                0x18 | 0x1a => self.state = State::Ground,
                _ => {}
            },
            State::Osc => match b {
                0x07 => self.emit_osc(false, out),
                0x1b => self.state = State::OscEsc,
                0x18 | 0x1a => self.state = State::Ground,
                _ => self.push(b),
            },
            State::OscEsc => {
                if b == b'\\' {
                    self.emit_osc(true, out);
                } else {
                    // ESC aborts the OSC and starts a new escape sequence.
                    self.state = State::Esc;
                    self.esc(b);
                }
            }
            State::Str => match b {
                0x1b => self.state = State::StrEsc,
                0x18 | 0x1a => self.state = State::Ground,
                _ => {}
            },
            State::StrEsc => {
                self.state = State::Esc;
                if b == b'\\' {
                    self.state = State::Ground;
                } else {
                    self.esc(b);
                }
            }
        }
    }
}

/// Serialises a sequence back to bytes (7-bit form).
pub fn encode(seq: &Seq) -> Vec<u8> {
    match seq {
        Seq::Csi { body, fin } => [b"\x1b[".as_slice(), body, &[*fin]].concat(),
        Seq::Osc { data, st } => [
            b"\x1b]".as_slice(),
            data,
            if *st { b"\x1b\\".as_slice() } else { b"\x07".as_slice() },
        ]
        .concat(),
    }
}

/// Printable, whitespace-free rendering for logs: ESC as `\e`, BEL as `\a`, other non-graphic bytes (space, `\`,
/// `"`, `=` included) as `\xNN`, so a value never splits a `key=value` line.
pub fn escape(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            0x1b => s.push_str("\\e"),
            0x07 => s.push_str("\\a"),
            b'\\' | b'"' | b'=' | b' ' => s.push_str(&format!("\\x{b:02x}")),
            0x21..=0x7e => s.push(b as char),
            _ => s.push_str(&format!("\\x{b:02x}")),
        }
    }
    s
}

/// Inverse of [`escape`].
pub fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            match b[i + 1] {
                b'e' => {
                    out.push(0x1b);
                    i += 2;
                    continue;
                }
                b'a' => {
                    out.push(0x07);
                    i += 2;
                    continue;
                }
                b'x' if i + 4 <= b.len() => {
                    if let Some(v) = std::str::from_utf8(&b[i + 2..i + 4])
                        .ok()
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                    {
                        out.push(v);
                        i += 4;
                        continue;
                    }
                }
                _ => {}
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Splits one report line into `key=value` pairs (values come from [`escape`], so they hold no spaces).
pub fn fields(line: &str) -> impl Iterator<Item = (&str, &str)> {
    line.split_whitespace().filter_map(|f| f.split_once('='))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(chunks: &[&[u8]]) -> Vec<Seq> {
        let mut s = Scanner::new();
        let mut v = Vec::new();
        for c in chunks {
            s.feed(c, |q| v.push(q));
        }
        v
    }

    #[test]
    fn split_osc_and_csi_across_chunks() {
        let v = scan(&[b"hi\x1b]7501;?\x1b", b"\\x\x1b[?62;2", b"2c\x1b]133;A\x07"]);
        assert_eq!(
            v,
            vec![
                Seq::Osc {
                    data: b"7501;?".to_vec(),
                    st: true
                },
                Seq::Csi {
                    body: b"?62;22".to_vec(),
                    fin: b'c'
                },
                Seq::Osc {
                    data: b"133;A".to_vec(),
                    st: false
                },
            ]
        );
    }

    #[test]
    fn esc_inside_osc_aborts_and_starts_csi() {
        let v = scan(&[b"\x1b]7;file://x\x1b[6n"]);
        assert_eq!(
            v,
            vec![Seq::Csi {
                body: b"6".to_vec(),
                fin: b'n'
            }]
        );
    }

    #[test]
    fn dcs_string_is_skipped() {
        let v = scan(&[b"\x1bP1$r0m\x1b\\\x1b[c"]);
        assert_eq!(
            v,
            vec![Seq::Csi {
                body: vec![],
                fin: b'c'
            }]
        );
    }

    #[test]
    fn escape_roundtrip() {
        let raw = b"\x1b]9;a b=c\\d\"\x07\x00\xc3\xa9";
        let e = escape(raw);
        assert!(!e.contains(' ') && !e.contains('='));
        assert_eq!(unescape(&e), raw);
    }
}
