//! Repaint onto a fresh terminal (M1.T9, D46): the paint plus the continuation captured at the same byte boundary,
//! then the remaining bytes, gives the source's screen at every split offset; the alternate screen keeps the main
//! screen it hid; history and soft wraps survive; mode 9001 comes from Ghostty. AC-VT-04, AC-VT-20 (unit half).

use zookeepr_vt::text::Scroll;
use zookeepr_vt::{CONTINUATION_MAX_BYTES, Cell, CellWidth, Hooks, Mode, Terminal};

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, Hooks::new()).unwrap()
}

/// What a viewer must agree on: every active cell, the cursor, the active screen, the title and the text of
/// history plus screen.
#[derive(Debug, PartialEq, Eq)]
struct Screen {
    size: (u16, u16),
    cells: Vec<Cell>,
    cursor: (u16, u16),
    alt: bool,
    title: String,
    text: String,
}

fn screen(t: &Terminal) -> Screen {
    let (cols, rows) = t.size().unwrap();
    let cells = (0..u32::from(rows))
        .flat_map(|y| (0..cols).map(move |x| (x, y)))
        .map(|(x, y)| t.cell(x, y).unwrap())
        .collect();
    Screen {
        size: (cols, rows),
        cells,
        cursor: t.cursor().unwrap(),
        alt: t.is_alt_screen().unwrap(),
        title: t.title().unwrap(),
        text: t.read_text(100_000).unwrap(),
    }
}

/// A fresh terminal of `source`'s size fed its repaint, then `rest`.
fn viewer(source: &Terminal, history: usize, rest: &[u8]) -> Terminal {
    let paint = source.repaint(history).unwrap().expect("continuation available");
    assert_eq!((paint.cols, paint.rows), source.size().unwrap());
    let mut v = term(paint.cols, paint.rows);
    v.write(&paint.bytes);
    v.write(rest);
    v
}

/// Every split of `stream`: the source parses `stream[..k]`, a viewer gets its repaint and `stream[k..]`; both then
/// parse `stream[k..]`.
fn assert_every_split(cols: u16, rows: u16, stream: &[u8]) {
    for k in 0..=stream.len() {
        let mut source = term(cols, rows);
        source.write(&stream[..k]);
        let v = viewer(&source, 10_000, &stream[k..]);
        source.write(&stream[k..]);
        assert_eq!(
            screen(&v),
            screen(&source),
            "split at {k} of {:?}",
            String::from_utf8_lossy(stream)
        );
    }
}

#[test]
fn continuation_split_csi_and_utf8() {
    // AC-VT-04.
    let mut csi = term(20, 4);
    csi.write(b"ab\x1b[3");
    assert_eq!(csi.continuation().unwrap(), b"\x1b[3");
    let v = viewer(&csi, 0, b"1mX");
    csi.write(b"1mX");
    assert_eq!(screen(&v), screen(&csi));
    assert!(!screen(&v).text.contains("1mX") && screen(&v).text.ends_with("abX"));

    let mut utf8 = term(20, 4);
    utf8.write(b"\xF0\x9D");
    assert_eq!(utf8.continuation().unwrap(), b"\xF0\x9D");
    let v = viewer(&utf8, 0, b"\x84\x9E");
    utf8.write(b"\x84\x9E");
    assert_eq!(screen(&v), screen(&utf8));
    assert_eq!(screen(&v).text, "\u{1D11E}");
}

#[test]
fn continuation_every_split_offset() {
    // AC-VT-20 (unit): no fragment of a split sequence is ever printed as text.
    let stream = "A\x1b[31mB\u{1D11E}C\x1b]0;tït\x1b\\D\x1b[?1049hE".as_bytes();
    assert_every_split(20, 5, stream);
    for k in 0..=stream.len() {
        let mut source = term(20, 5);
        source.write(&stream[..k]);
        let mut v = viewer(&source, 10_000, &stream[k..]);
        v.write(b"\x1b[?1049l");
        let text = v.read_text(100).unwrap();
        for fragment in ["m", "\u{FFFD}", ";t", "tït"] {
            assert!(!text.contains(fragment), "split {k}: {fragment:?} printed in {text:?}");
        }
        assert_eq!(text, "ABC\u{1D11E}D".replace("C\u{1D11E}", "\u{1D11E}C"));
        assert_eq!(v.title().unwrap(), "tït");
    }
}

#[test]
fn split_csi_osc_dcs_and_utf8_corpus() {
    // The AC-PROTO-18 corpus at the VT level: every byte offset of every entry.
    let corpus: [&[u8]; 8] = [
        b"\x1b[31mHello\x1b[0m",
        b"x\x1b]2;a title\x07y",
        b"\x1b]7501;report;state=working\x1b\\z",
        b"\x1bP+q544e\x1b\\w",
        "é€🦒".as_bytes(),
        b"main\x1b[?1049halt\x1b[?1049lback",
        b"\x1b[?2004hpaste on",
        b"wrap: 0123456789abcdefghij",
    ];
    for stream in corpus {
        assert_every_split(10, 4, stream);
    }
}

#[test]
fn alt_screen_keeps_the_main_screen_it_hid() {
    let mut source = term(20, 5);
    source.write(b"$ ls\r\nfile-1\r\nfile-2\r\n$ vim\x1b[?1049h\x1b[2J\x1b[Hvim frame\x1b[3;4H");
    let mut v = viewer(&source, 10_000, b"");
    assert_eq!(screen(&v), screen(&source));
    assert!(screen(&v).alt);
    for t in [&mut source, &mut v] {
        t.write(b"\x1b[?1049l$ ");
    }
    assert_eq!(screen(&v), screen(&source));
    assert_eq!(v.read_text(10).unwrap(), "$ ls\nfile-1\nfile-2\n$ vim$");
}

#[test]
fn alt_screen_paints_the_main_screen_history() {
    let mut source = term(20, 5);
    for i in 1..=40 {
        source.write(format!("line {i}\r\n").as_bytes());
    }
    source.write(b"\x1b[?1049h\x1b[Halt");
    let paint = source.repaint(10_000).unwrap().unwrap();
    assert!(paint.history_lines >= 36, "{}", paint.history_lines);
    let mut v = viewer(&source, 10_000, b"\x1b[?1049l");
    source.write(b"\x1b[?1049l");
    assert_eq!(screen(&v), screen(&source));
    v.write(b"tail");
    assert!(v.read_text(100).unwrap().starts_with("line 1\nline 2\n"));
}

#[test]
fn history_is_painted_up_to_the_budget_and_none_for_zero() {
    let mut source = term(20, 5);
    for i in 1..=100 {
        source.write(format!("line {i}\r\n").as_bytes());
    }
    let available = source.scrollback_rows().unwrap() as u32;
    assert_eq!(source.repaint(10_000).unwrap().unwrap().history_lines, available);
    assert_eq!(screen(&viewer(&source, 10_000, b"")), screen(&source));

    let some = source.repaint(10).unwrap().unwrap();
    assert_eq!(some.history_lines, 10);
    let mut v = term(20, 5);
    v.write(&some.bytes);
    assert_eq!(v.scrollback_rows().unwrap(), 10);
    assert!(
        v.read_text(100)
            .unwrap()
            .starts_with(&format!("line {}\n", 100 - 4 - 10 + 1))
    );

    let none = source.repaint(0).unwrap().unwrap();
    assert_eq!(none.history_lines, 0);
    let mut v = term(20, 5);
    v.write(&none.bytes);
    assert_eq!(v.scrollback_rows().unwrap(), 0);
    assert_eq!(v.read_text(100).unwrap(), source.read_text(4).unwrap());
}

#[test]
fn reflow_paint_keeps_soft_wraps_for_the_next_resize() {
    for (rows, history, bytes) in [
        (5, 2000, "ABCDEFGH"),
        (5, 2000, "ABCDEFGH\x1b[?7l"),
        (3, 2000, "ABCDEFGHIJKLMNOPQ"),
        (3, 2000, "ABCD界EFGHIJKLMNO"),
    ] {
        let mut source = term(5, rows);
        source.write(bytes.as_bytes());
        let mut v = term(5, rows);
        v.write(&source.repaint(history).unwrap().unwrap().bytes);
        source.resize(10, rows, 8, 16).unwrap();
        v.resize(10, rows, 8, 16).unwrap();
        for t in [&mut source, &mut v] {
            t.write(b"Z");
        }
        assert_eq!(screen(&v), screen(&source), "{bytes:?} with {history} history");
        assert_eq!(v.mode(Mode::dec(7)).unwrap(), source.mode(Mode::dec(7)).unwrap());
    }
}

#[test]
fn mode_9001_and_input_modes_come_from_ghostty() {
    let mut source = term(20, 4);
    source.write(b"\x1b[?9001h\x1b[?1h\x1b[?2004h\x1b[?1004h");
    let v = viewer(&source, 0, b"");
    for mode in [9001, 1, 2004, 1004] {
        assert!(v.mode(Mode::dec(mode)).unwrap(), "mode {mode}");
    }
    source.write(b"\x1b[?9001l");
    assert!(!viewer(&source, 0, b"").mode(Mode::WIN32_INPUT).unwrap());
}

#[test]
fn an_over_bound_sequence_has_no_repaint_until_it_ends() {
    // AC-VT-21 (unit half): the daemon waits for a boundary instead of painting.
    let mut source = term(20, 4);
    source.write(b"before");
    source.write(b"\x1b]2;");
    let payload = vec![b'x'; CONTINUATION_MAX_BYTES + 1];
    source.write(&payload);
    assert_eq!(source.repaint(0).unwrap(), None);
    let final_paint = source.repaint_final(0).unwrap();
    let mut v = term(20, 4);
    v.write(&final_paint.bytes);
    assert_eq!(v.read_text(10).unwrap(), "before");
    source.write(b"\x1b\\after");
    let v = viewer(&source, 0, b"");
    assert_eq!(screen(&v), screen(&source));
    assert!(!screen(&v).text.contains('x'));
}

/// The jumps from prompt to prompt find the same rows after a repaint: in the scrollback, on the screen and on the one that the
/// alternate screen hides, for prompts of several rows and with lines that wrap.
#[test]
fn a_repaint_keeps_the_prompts() {
    let mut source = term(20, 6);
    source.write(b"before\r\n");
    for n in 1..=30 {
        source.write(
            format!("\x1b]133;A\x1b\\{n} in ~/some/folder/of/mine\r\n$ \x1b]133;B\x1b\\make {n}\r\n").as_bytes(),
        );
        source.write(b"\x1b]133;C\x1b\\done\r\n".repeat(n % 4).as_slice());
        source.write(b"\x1b]133;D;0\x1b\\");
    }
    source.write(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\typed");
    let jumps = |t: &mut Terminal| {
        t.scroll_viewport(Scroll::Bottom).unwrap();
        let mut at = Vec::new();
        for by in [vec![-1; 32], vec![1; 32]].concat() {
            t.scroll_viewport(Scroll::Prompt(by)).unwrap();
            at.push(t.scrollbar().unwrap().offset);
        }
        at
    };
    let want = jumps(&mut source);
    assert!(
        want.iter().collect::<std::collections::BTreeSet<_>>().len() > 25,
        "{want:?}"
    );
    assert_eq!(jumps(&mut viewer(&source, 10_000, b"")), want);
    // What the shell goes on with is no prompt by itself.
    let mut v = viewer(&source, 10_000, b"\r\n\x1b]133;C\x1b\\one\r\ntwo\r\n");
    source.write(b"\r\n\x1b]133;C\x1b\\one\r\ntwo\r\n");
    assert_eq!(jumps(&mut v), jumps(&mut source));
    assert_eq!(screen(&v), screen(&source));

    source.write(b"\x1b[?1049hfull screen");
    let mut v = viewer(&source, 10_000, b"\x1b[?1049l");
    source.write(b"\x1b[?1049l");
    assert_eq!(jumps(&mut v), jumps(&mut source));
}

/// A repaint within a size has the last of the history, on both screens, and never more bytes.
#[test]
fn a_repaint_within_a_size() {
    let mut t = term(30, 5);
    for row in 0..2000 {
        t.write(format!("\x1b[3{}mrow {row} \x1b[1mbold\x1b[m\r\n", row % 8).as_bytes());
    }
    // A line that goes on from the history into the screen.
    t.write("long ".repeat(60).as_bytes());
    for alt in [false, true] {
        if alt {
            t.write(b"\x1b[?1049h other");
        }
        let whole = t.repaint_final(usize::MAX).unwrap();
        let screen = t.repaint_final(0).unwrap().bytes.len();
        assert_eq!(t.repaint_within(whole.bytes.len() + 64).unwrap().unwrap(), whole);
        assert!(t.repaint_within(screen - 1).unwrap().is_none());
        assert_eq!(t.repaint_within(screen).unwrap().unwrap().history_lines, 0);
        let mut before = 0;
        for max in [
            screen + 2000,
            screen + 9000,
            whole.bytes.len() / 2,
            whole.bytes.len() - 1,
        ] {
            let paint = t.repaint_within(max).unwrap().unwrap();
            assert!(
                paint.bytes.len() <= max && paint.bytes.len() + 6000 > max,
                "{max}: {}",
                paint.bytes.len()
            );
            assert!(paint.history_lines > before);
            before = paint.history_lines;
            let mut v = term(30, 5);
            v.write(&paint.bytes);
            v.write(b"\x1b[?1049l");
            let mut source = term(30, 5);
            source.write(&whole.bytes);
            source.write(b"\x1b[?1049l");
            let text = v.read_text(100_000).unwrap();
            assert!(
                source.read_text(100_000).unwrap().ends_with(&text) && text.contains("row 1999"),
                "{max}"
            );
        }
    }
}

/// A line over several rows of which a program erased or overwrote a part (`ESC [ 2 K` in the second row, a scroll): its
/// rows are written apart, so nothing of it moves or is lost.
#[test]
fn a_wrapped_line_with_a_gap_is_painted_where_it_stands() {
    let same = |input: &[u8]| {
        let mut source = term(20, 8);
        source.write(input);
        let paint = source.repaint_final(usize::MAX).unwrap().bytes;
        let mut next = term(20, 8);
        next.write(&paint);
        let (want, got) = (screen(&source), screen(&next));
        // An empty cell looks the same whether it is a space or not; one left for a wide character that did not fit may
        // lose its background.
        let same = |(a, b): (&Cell, &Cell)| {
            a == b
                || a.text.trim().is_empty()
                    && b.text.trim().is_empty()
                    && (a.bg == b.bg || a.width == CellWidth::SpacerHead)
        };
        let words = |text: &str| text.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        let rows = |t: &Terminal| t.scrollback_rows().unwrap();
        assert!(
            want.cells.iter().zip(&got.cells).all(same)
                && (want.cursor, rows(&source), words(&want.text)) == (got.cursor, rows(&next), words(&got.text)),
            "{:?}",
            String::from_utf8_lossy(input)
        );
    };
    let pieces: [&[u8]; 29] = [
        b"abcdefghijklmnopqrst",
        b"abcdefghijklmnopqrstuvwxy",
        "a漢字漢字漢字漢字漢字漢字".as_bytes(),
        b"text ",
        b"      ",
        b"\r\n",
        b"\r\n\r\n",
        b"\r",
        b"\x1b[A",
        b"\x1b[H",
        b"\x1b[4;3H",
        b"\x1b[K",
        b"\x1b[1K",
        b"\x1b[2K",
        b"\x1b[J",
        b"\x1b[1X",
        b"\x1b[5T",
        b"\x1b[S",
        b"\x1bM",
        b"\x1b[L",
        b"\x1b[41m",
        b"\x1b[0m",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1b[3;6r",
        b"\x1b[r",
        b"\x1b[4h",
        b"\x1b[?7l",
        b"\x1b[?7h",
    ];
    same(&[pieces[1], b"\x1b[2K", b"text"].concat());
    same(&[pieces[0], b"\x1b[5T", b"text", b"\x1b[H", b"abc"].concat());
    let mut x = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    for _ in 0..2000 {
        let input: Vec<&[u8]> = (0..=below(14)).map(|_| pieces[below(pieces.len())]).collect();
        same(&input.concat());
    }
}
