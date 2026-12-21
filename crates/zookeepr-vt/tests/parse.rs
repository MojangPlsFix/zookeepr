//! Parse and cell readback through the safe wrapper (AC-VT-30), split sequences and resize.
#![cfg(any(target_os = "linux", target_os = "windows"))]

mod common;

use common::row_text;
use zookeepr_vt::{CellWidth, Color, Hooks, Terminal};

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, Hooks::new()).unwrap()
}

#[test]
fn red_hi_cells() {
    let mut t = term(80, 24);
    t.write(b"\x1b[31mhi");
    let (h, i, empty) = (t.cell(0, 0).unwrap(), t.cell(1, 0).unwrap(), t.cell(2, 0).unwrap());
    assert_eq!(
        (h.text.as_str(), h.fg, h.width),
        ("h", Color::Palette(1), CellWidth::Narrow)
    );
    assert_eq!((i.text.as_str(), i.fg), ("i", Color::Palette(1)));
    assert_eq!(
        (empty.text.as_str(), empty.fg, empty.bg),
        ("", Color::Default, Color::Default)
    );
    assert_eq!(t.cursor().unwrap(), (2, 0));
}

#[test]
fn truecolor_and_background_read_back() {
    let mut t = term(80, 24);
    t.write(b"\x1b[38;2;1;2;3;48;5;208mx\x1b[0my");
    let (x, y) = (t.cell(0, 0).unwrap(), t.cell(1, 0).unwrap());
    assert_eq!(x.fg, Color::Rgb(zookeepr_vt::Rgb { r: 1, g: 2, b: 3 }));
    assert_eq!(x.bg, Color::Palette(208));
    assert_eq!((y.text.as_str(), y.fg, y.bg), ("y", Color::Default, Color::Default));
}

#[test]
fn split_csi_continues_across_writes() {
    let mut t = term(80, 24);
    t.write(b"ab\x1b[3");
    assert!(!t.is_ground().unwrap());
    assert_eq!(t.continuation().unwrap(), b"\x1b[3");
    t.write(b"1mX");
    assert!(t.is_ground().unwrap());
    assert_eq!(t.continuation().unwrap(), b"");
    assert_eq!(row_text(&t, 0), "abX");
    assert_eq!(t.cell(2, 0).unwrap().fg, Color::Palette(1));

    // The continuation is replay-safe: a fresh terminal fed it and the rest sees the same SGR, no `1m` text.
    let mut fresh = term(80, 24);
    fresh.write(b"\x1b[3");
    fresh.write(b"1mX");
    let x = fresh.cell(0, 0).unwrap();
    assert_eq!((x.text.as_str(), x.fg), ("X", Color::Palette(1)));
}

#[test]
fn split_utf8_continues_across_writes() {
    // U+1D11E MUSICAL SYMBOL G CLEF = F0 9D 84 9E.
    let mut t = term(80, 24);
    t.write(b"a\x1b[32m\xF0\x9D");
    assert!(!t.is_ground().unwrap());
    assert_eq!(t.continuation().unwrap(), b"\xF0\x9D");
    t.write(b"\x84\x9E");
    let clef = t.cell(1, 0).unwrap();
    assert_eq!((clef.text.as_str(), clef.fg), ("\u{1D11E}", Color::Palette(2)));
    assert_eq!(row_text(&t, 0), "a\u{1D11E}");

    // Every split offset of a mixed stream gives the same screen as one write.
    let stream = "x\x1b[31mé\u{1D11E}\x1b]2;tït\x1b\\日y".as_bytes();
    let mut whole = term(80, 24);
    whole.write(stream);
    for k in 0..=stream.len() {
        let mut split = term(80, 24);
        split.write(&stream[..k]);
        split.write(&stream[k..]);
        assert_eq!(row_text(&split, 0), row_text(&whole, 0), "split at {k}");
        assert_eq!(split.cell(1, 0).unwrap(), whole.cell(1, 0).unwrap(), "split at {k}");
        assert_eq!(split.title().unwrap(), "tït", "split at {k}");
    }
    assert_eq!(row_text(&whole, 0), "xé\u{1D11E}日y");
}

#[test]
fn over_bound_continuation_is_unavailable_until_ground() {
    let mut t = term(80, 24);
    let mut title = b"\x1b]2;".to_vec();
    title.resize(title.len() + zookeepr_vt::CONTINUATION_MAX_BYTES + 1, b't');
    t.write(&title);
    assert_eq!(t.continuation(), None);
    t.write(b"\x1b\\ok");
    assert_eq!(t.continuation().unwrap(), b"");
    assert_eq!(row_text(&t, 0), "ok");
}

#[test]
fn wide_characters_take_two_cells() {
    let mut t = term(80, 24);
    t.write("日x".as_bytes());
    assert_eq!(t.cell(0, 0).unwrap().width, CellWidth::Wide);
    assert_eq!(t.cell(1, 0).unwrap().width, CellWidth::SpacerTail);
    assert_eq!(t.cell(2, 0).unwrap().text, "x");
    assert_eq!(t.cursor().unwrap(), (3, 0));
}

#[test]
fn resize_reflows_and_reports_the_new_size() {
    let mut t = term(80, 24);
    t.write(&[b'a'; 60]);
    t.write(b"\r\nnext");
    t.resize(40, 10, 8, 16).unwrap();
    assert_eq!(t.size().unwrap(), (40, 10));
    assert_eq!(row_text(&t, 0), "a".repeat(40));
    assert_eq!(row_text(&t, 1), "a".repeat(20));
    assert_eq!(row_text(&t, 2), "next");
    assert_eq!(t.cursor().unwrap(), (4, 2));

    t.resize(120, 30, 8, 16).unwrap();
    assert_eq!(t.size().unwrap(), (120, 30));
    assert_eq!(row_text(&t, 0), "a".repeat(60));
    assert_eq!(row_text(&t, 1), "next");

    // A full-width line at the new width fits one row.
    t.write(b"\r\n");
    t.write(&[b'b'; 120]);
    assert_eq!(row_text(&t, 2), "b".repeat(120));
}

#[test]
fn zero_sizes_are_rejected() {
    let err = Terminal::new(0, 24, Hooks::new()).err().unwrap();
    assert_eq!(err.op(), "ghostty_terminal_new");
    let mut t = term(80, 24);
    let err = t.resize(0, 10, 8, 16).unwrap_err();
    assert_eq!(err.op(), "ghostty_terminal_resize");
    assert_eq!(t.size().unwrap(), (80, 24));
}

#[test]
fn out_of_range_cells_are_errors() {
    let t = term(80, 24);
    assert!(t.cell(80, 0).is_err());
    assert!(t.cell(0, 24).is_err());
}

/// AC-VT-06 (the S1 gate, docs/spikes/a-ghostty.md): ≥ 100 MB/s into 130×48 with scrollback, best of 5; musl within
/// 1.25 × of glibc. A measurement, so it runs on demand, once per libc:
/// `cargo test --release -p zookeepr-vt --test parse -- --ignored --nocapture` and the same with
/// `--target x86_64-unknown-linux-musl` (`CC_x86_64_unknown_linux_musl=$PWD/ci/zig-cc-musl.sh`).
#[test]
#[ignore = "perf measurement: release build on an idle machine"]
fn throughput_100mb_mixed_ansi() {
    const BYTES: usize = 100_000_000;
    let mut fixture = Vec::with_capacity(BYTES + 128);
    let mut line = 0usize;
    while fixture.len() < BYTES {
        let sgr = 31 + line % 7;
        let colour = line % 256;
        fixture.extend_from_slice(
            format!("\x1b[1;{sgr}m{line:08}\x1b[0m plain words, wide 漢字, \x1b[38;5;{colour}mcolour\x1b[m\r\n")
                .as_bytes(),
        );
        line += 1;
    }
    let best = (0..5)
        .map(|_| {
            let mut t = term(130, 48);
            let start = std::time::Instant::now();
            for chunk in fixture.chunks(64 * 1024) {
                t.write(chunk);
            }
            start.elapsed()
        })
        .min()
        .unwrap();
    let rate = fixture.len() as f64 / 1e6 / best.as_secs_f64();
    println!("parse: {rate:.0} MB/s ({best:?} best of 5)");
    assert!(rate >= 100.0, "{rate:.0} MB/s");
}
