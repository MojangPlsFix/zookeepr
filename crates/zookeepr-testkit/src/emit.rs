//! What `zk-emit` writes (testing/E2E.md §2.9): numbered lines, the AC-PROTO-18 split corpus, a seeded ANSI mix,
//! and the write plan with an optional hold point. Pure, so a test computes the exact bytes (and hold offsets) the
//! program produces.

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
    let mut rng = Rng::new(seed);
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let piece: Vec<u8> = if rng.below(3) == 0 {
            PIECES[rng.below(PIECES.len() as u64) as usize].to_vec()
        } else {
            let len = 1 + rng.below(12) as usize;
            (0..len).map(|_| b'a' + rng.below(26) as u8).chain(*b" ").collect()
        };
        if out.len() + piece.len() > size {
            out.resize(size, b' ');
        } else {
            out.extend_from_slice(&piece);
        }
    }
    out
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
/// hold at or past the end comes after the last write.
pub fn plan(chunks: Vec<Vec<u8>>, hold_at: Option<usize>) -> Vec<Step> {
    let mut steps = Vec::with_capacity(chunks.len() + 2);
    let mut written = 0usize;
    let mut pending = hold_at;
    for chunk in chunks {
        let len = chunk.len();
        match pending {
            Some(at) if at < written + len => {
                let cut = at - written;
                if cut > 0 {
                    steps.push(Step::Write(chunk[..cut].to_vec()));
                }
                steps.push(Step::Hold);
                steps.push(Step::Write(chunk[cut..].to_vec()));
                pending = None;
            }
            _ => steps.push(Step::Write(chunk)),
        }
        written += len;
    }
    if pending.is_some() {
        steps.push(Step::Hold);
    }
    steps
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
    }

    #[test]
    fn plan_without_hold_is_the_chunks() {
        let chunks = vec![b"ab".to_vec(), b"cd".to_vec()];
        assert_eq!(
            plan(chunks, None),
            vec![Step::Write(b"ab".to_vec()), Step::Write(b"cd".to_vec())]
        );
    }

    #[test]
    fn plan_holds_after_exactly_n_bytes() {
        let chunks = || vec![b"abc".to_vec(), b"def".to_vec()];
        assert_eq!(
            plan(chunks(), Some(4)),
            vec![
                Step::Write(b"abc".to_vec()),
                Step::Write(b"d".to_vec()),
                Step::Hold,
                Step::Write(b"ef".to_vec())
            ]
        );
        // On a chunk boundary: no empty write.
        assert_eq!(
            plan(chunks(), Some(3)),
            vec![Step::Write(b"abc".to_vec()), Step::Hold, Step::Write(b"def".to_vec())]
        );
        assert_eq!(
            plan(chunks(), Some(0)),
            vec![Step::Hold, Step::Write(b"abc".to_vec()), Step::Write(b"def".to_vec())]
        );
        assert_eq!(
            plan(chunks(), Some(6)),
            vec![Step::Write(b"abc".to_vec()), Step::Write(b"def".to_vec()), Step::Hold]
        );
        assert_eq!(plan(chunks(), Some(99)).last(), Some(&Step::Hold));
        for at in 0..=6 {
            let steps = plan(chunks(), Some(at));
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
