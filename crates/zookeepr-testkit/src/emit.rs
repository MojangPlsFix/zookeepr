//! What `zk-emit` writes (testing/E2E.md §2.9): numbered lines, the AC-PROTO-18 split corpus, a seeded ANSI mix,
//! and the write plan with an optional hold point. Pure, so a test computes the exact bytes (and hold offsets) the
//! program produces.

use std::collections::VecDeque;

use crate::Rng;

/// `1\n` … `n\n`.
pub fn lines(n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 1..=n {
        out.extend_from_slice(i.to_string().as_bytes());
        out.push(b'\n');
    }
    out
}

/// The AC-PROTO-18 corpus: SGR + text, an OSC 2 title, an OSC 7501 report, a DCS, 2/3/4-byte UTF-8, the alt
/// screen round trip and bracketed paste. None of them is a query, so the terminal never answers the program.
pub const CORPUS: [&[u8]; 9] = [
    b"\x1b[31mHello\x1b[0m",
    b"\x1b]2;zk-split-title\x1b\\",
    b"\x1b]7501;state=idle:app=zk-emit\x1b\\",
    b"\x1bPzk;dcs\x1b\\",
    "é".as_bytes(),
    "€".as_bytes(),
    "🦒".as_bytes(),
    b"\x1b[?1049hALT\x1b[?1049l",
    b"\x1b[?2004h",
];

/// The line printed right before the held tail of [`split_stream`].
pub const BEFORE_HOLD: &str = "zk-before-hold";

/// The last sequence of [`split_stream`]: red `Hello`, the sequence E2E-03 holds after `ESC [ 3`.
pub const TAIL: &[u8] = b"\x1b[31mHello\x1b[0m\n";

/// `--split-corpus`: every corpus sequence written in two chunks, split at every byte offset (one line per split),
/// then [`BEFORE_HOLD`] and [`TAIL`]. Chunk boundaries are the program's write boundaries.
pub fn split_stream() -> Vec<Vec<u8>> {
    let mut chunks = Vec::new();
    for seq in CORPUS {
        for cut in 1..seq.len() {
            chunks.push(seq[..cut].to_vec());
            let mut rest = seq[cut..].to_vec();
            rest.push(b'\n');
            chunks.push(rest);
        }
    }
    chunks.push(format!("{BEFORE_HOLD}\n").into_bytes());
    chunks.push(TAIL.to_vec());
    chunks
}

/// The offset in [`split_stream`]'s output right after the `ESC [ 3` of [`TAIL`] (inside the CSI).
pub fn split_hold_mid_csi() -> usize {
    let total: usize = split_stream().iter().map(Vec::len).sum();
    total - TAIL.len() + 3
}

/// `--ansi-mix SIZE --seed S`: exactly `size` bytes of printable words, SGR colours, CR LF, multi-byte UTF-8 and
/// cursor moves, the same for the same seed. Sequences are never cut, so the size is reached with spaces.
pub fn ansi_mix(size: usize, seed: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(size);
    AnsiMix::new(size, seed).for_each(|chunk| out.extend_from_slice(&chunk));
    out
}

/// The bytes of one write of a flood, as `cat` writes a file (not a line at a time). Each write to a Windows console
/// is a round trip to its host, and under CPU load every round trip waits for the scheduler: at 4 KiB a 10 MB flood
/// was 2 560 of them.
pub const FLOOD_WRITE: usize = 64 << 10;

/// [`ansi_mix`] made as it is written: [`FLOOD_WRITE`] bytes per chunk (the last one shorter), so the writer keeps one
/// chunk at a time and a hold point waits only for the bytes before it, not for the whole mix to be made.
pub struct AnsiMix {
    rng: Rng,
    /// Bytes still to make.
    left: usize,
    /// Made but not yet handed out: at most one piece past a chunk.
    made: Vec<u8>,
}

impl AnsiMix {
    pub fn new(size: usize, seed: u64) -> AnsiMix {
        AnsiMix {
            rng: Rng::new(seed),
            left: size,
            made: Vec::with_capacity(FLOOD_WRITE + 16),
        }
    }

    /// Appends the next piece, or the spaces up to the size when the piece would pass it.
    fn piece(&mut self) {
        const PIECES: [&[u8]; 8] = [
            b"\x1b[0m",
            b"\x1b[1;32m",
            b"\x1b[38;5;208m",
            b"\r\n",
            "é€🦒".as_bytes(),
            b"\x1b[2C",
            b"\x1b[K",
            b"\t",
        ];
        let rng = &mut self.rng;
        // A word is its letters and a space; its letters are drawn only once it fits (a piece that does not fit
        // ends the mix, so the draws it skips change nothing).
        let (len, piece) = if rng.below(3) == 0 {
            let piece = PIECES[rng.below(PIECES.len() as u64) as usize];
            (piece.len(), Some(piece))
        } else {
            (2 + rng.below(12) as usize, None)
        };
        if len > self.left {
            self.made.resize(self.made.len() + self.left, b' ');
            self.left = 0;
            return;
        }
        match piece {
            Some(piece) => self.made.extend_from_slice(piece),
            None => {
                self.made.extend((1..len).map(|_| b'a' + rng.below(26) as u8));
                self.made.push(b' ');
            }
        }
        self.left -= len;
    }
}

impl Iterator for AnsiMix {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        while self.made.len() < FLOOD_WRITE && self.left > 0 {
            self.piece();
        }
        if self.made.is_empty() {
            return None;
        }
        let mut next = Vec::with_capacity(if self.left > 0 { FLOOD_WRITE + 16 } else { 0 });
        if self.made.len() > FLOOD_WRITE {
            next.extend_from_slice(&self.made[FLOOD_WRITE..]);
            self.made.truncate(FLOOD_WRITE);
        }
        Some(std::mem::replace(&mut self.made, next))
    }
}

/// One step of `zk-emit`'s output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// One `write` + flush.
    Write(Vec<u8>),
    /// Block until released on the release pipe.
    Hold,
}

/// The chunks as writes, with a [`Step::Hold`] after exactly `hold_at` bytes (splitting a chunk when needed). A
/// hold at or past the end comes after the last write. Lazy: a chunk is taken when its write is due.
pub fn plan(chunks: impl IntoIterator<Item = Vec<u8>>, hold_at: Option<usize>) -> impl Iterator<Item = Step> {
    let mut chunks = chunks.into_iter();
    let mut written = 0usize;
    let mut pending = hold_at;
    let mut queued = VecDeque::new();
    std::iter::from_fn(move || {
        if let Some(step) = queued.pop_front() {
            return Some(step);
        }
        let Some(mut chunk) = chunks.next() else {
            return pending.take().map(|_| Step::Hold);
        };
        let start = written;
        written += chunk.len();
        match pending {
            Some(at) if at < written => {
                pending = None;
                let tail = chunk.split_off(at - start);
                queued.push_back(Step::Hold);
                queued.push_back(Step::Write(tail));
                if chunk.is_empty() {
                    queued.pop_front()
                } else {
                    Some(Step::Write(chunk))
                }
            }
            _ => Some(Step::Write(chunk)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(steps: &[Step]) -> Vec<u8> {
        steps
            .iter()
            .flat_map(|s| match s {
                Step::Write(b) => b.clone(),
                Step::Hold => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn lines_are_numbered() {
        assert_eq!(lines(0), b"");
        assert_eq!(lines(3), b"1\n2\n3\n");
        assert!(lines(5000).ends_with(b"4999\n5000\n"));
    }

    #[test]
    fn split_stream_cuts_every_sequence_at_every_offset() {
        let chunks = split_stream();
        let pairs: usize = CORPUS.iter().map(|s| s.len() - 1).sum();
        assert_eq!(chunks.len(), 2 * pairs + 2);
        // The first pair is `ESC` | `[31mHello…\n`.
        assert_eq!(chunks[0], b"\x1b");
        assert_eq!(chunks[1], b"[31mHello\x1b[0m\n");
        // Every pair rejoins to its sequence.
        let mut i = 0;
        for seq in CORPUS {
            for cut in 1..seq.len() {
                assert_eq!(chunks[i].len(), cut);
                let mut joined = chunks[i].clone();
                joined.extend_from_slice(&chunks[i + 1]);
                assert_eq!(&joined[..seq.len()], seq);
                assert_eq!(joined[seq.len()..], *b"\n");
                i += 2;
            }
        }
        assert_eq!(chunks[i], format!("{BEFORE_HOLD}\n").into_bytes());
        assert_eq!(chunks[i + 1], TAIL);
    }

    #[test]
    fn hold_mid_csi_is_after_esc_bracket_3() {
        let all: Vec<u8> = split_stream().concat();
        let at = split_hold_mid_csi();
        assert_eq!(&all[at - 3..at], b"\x1b[3");
        assert_eq!(&all[at..], b"1mHello\x1b[0m\n");
    }

    #[test]
    fn ansi_mix_is_exact_size_and_seeded() {
        for size in [0, 1, 7, 100, 4096] {
            assert_eq!(ansi_mix(size, 1).len(), size);
        }
        assert_eq!(ansi_mix(4096, 9), ansi_mix(4096, 9));
        assert_ne!(ansi_mix(4096, 9), ansi_mix(4096, 10));
        let mix = ansi_mix(1 << 16, 5);
        assert!(std::str::from_utf8(&mix).is_ok(), "never cuts a code point");
        assert!(mix.windows(2).any(|w| w == b"\x1b["));
        assert!(mix.windows(2).any(|w| w == b"\r\n"));
        assert!(mix.iter().any(u8::is_ascii_lowercase));
    }

    #[test]
    fn ansi_mix_reference_digest() {
        // The generated flood is a fixture (never committed): the same seed must give the same bytes in every
        // version, or a recorded failure cannot be reproduced.
        assert_eq!(crate::fnv64(&ansi_mix(1 << 16, 5)), 10_832_519_745_711_303_384);
        assert_eq!(
            String::from_utf8(ansi_mix(64, 1)).unwrap(),
            "\x1b[Ké€🦒dmdsrzngvh bpljks é€🦒hjpnuajw nqiezypqhn      "
        );
        // A piece that fits exactly is written, not padded.
        assert_eq!(ansi_mix(3, 1), b"\x1b[K");
        // Past one write: the pieces cut by a write boundary go on in the next write.
        assert_eq!(crate::fnv64(&ansi_mix(200_000, 5)), 10_760_729_213_142_483_277);
    }

    #[test]
    fn ansi_mix_is_written_in_flood_writes() {
        let size = 3 * FLOOD_WRITE + 5;
        let chunks: Vec<Vec<u8>> = AnsiMix::new(size, 2).collect();
        let lens: Vec<usize> = chunks.iter().map(Vec::len).collect();
        assert_eq!(lens, [FLOOD_WRITE, FLOOD_WRITE, FLOOD_WRITE, 5]);
        assert_eq!(chunks.concat(), ansi_mix(size, 2));
        assert_eq!(AnsiMix::new(0, 2).count(), 0);
    }

    #[test]
    fn plan_without_hold_is_the_chunks() {
        let chunks = vec![b"ab".to_vec(), b"cd".to_vec()];
        assert_eq!(
            plan(chunks, None).collect::<Vec<_>>(),
            vec![Step::Write(b"ab".to_vec()), Step::Write(b"cd".to_vec())]
        );
    }

    #[test]
    fn plan_holds_after_exactly_n_bytes() {
        let chunks = || vec![b"abc".to_vec(), b"def".to_vec()];
        let plan = |at| plan(chunks(), Some(at)).collect::<Vec<_>>();
        assert_eq!(
            plan(4),
            vec![
                Step::Write(b"abc".to_vec()),
                Step::Write(b"d".to_vec()),
                Step::Hold,
                Step::Write(b"ef".to_vec())
            ]
        );
        // On a chunk boundary: no empty write.
        assert_eq!(
            plan(3),
            vec![Step::Write(b"abc".to_vec()), Step::Hold, Step::Write(b"def".to_vec())]
        );
        assert_eq!(
            plan(0),
            vec![Step::Hold, Step::Write(b"abc".to_vec()), Step::Write(b"def".to_vec())]
        );
        assert_eq!(
            plan(6),
            vec![Step::Write(b"abc".to_vec()), Step::Write(b"def".to_vec()), Step::Hold]
        );
        assert_eq!(plan(99).last(), Some(&Step::Hold));
        for at in 0..=6 {
            let steps = plan(at);
            assert_eq!(flat(&steps), b"abcdef");
            assert_eq!(steps.iter().filter(|s| **s == Step::Hold).count(), 1);
            let before = steps
                .iter()
                .take_while(|s| **s != Step::Hold)
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(flat(&before).len(), at);
        }
    }
}
