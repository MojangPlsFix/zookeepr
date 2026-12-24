//! zookeepr's fixed terminal options (AC-VT-23, AC-VT-24, AC-VT-26; D23, D46) and mode 9001 readback.

mod common;

use common::{recorded, row_text};
use zookeepr_vt::{CellWidth, Colors, Hooks, Mode, Rgb, SCROLLBACK_MAX_BYTES, SCROLLBACK_MAX_LINES, Terminal};

#[test]
fn scrollback_byte_cap_8mib() {
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    let mut line: Vec<u8> = (0..4000).map(|i| b'!' + (i % 94) as u8).collect();
    line.extend_from_slice(b"\r\n");
    for _ in 0..3000 {
        t.write(&line);
    }
    let usage = t.memory_usage().unwrap();
    assert!(
        usage.resident_bytes <= SCROLLBACK_MAX_BYTES as u64,
        "{} resident bytes over the {} cap",
        usage.resident_bytes,
        SCROLLBACK_MAX_BYTES
    );
    // The cap trimmed history (12 MB of text would need far more), but kept some.
    assert!(t.scrollback_rows().unwrap() > 1000);
}

#[test]
fn scrollback_line_cap_10000() {
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    let mut out = Vec::new();
    for i in 1..=20_000 {
        out.extend_from_slice(format!("{i}\r\n").as_bytes());
    }
    t.write(&out);
    let rows = t.scrollback_rows().unwrap();
    // libghostty prunes whole pages once the limit is passed, so up to a page's worth below it remains. The byte
    // cap is not what bound it here.
    assert!(
        (SCROLLBACK_MAX_LINES - 1000..=SCROLLBACK_MAX_LINES).contains(&rows),
        "{rows} scrollback rows"
    );
    assert!(t.memory_usage().unwrap().resident_bytes < SCROLLBACK_MAX_BYTES as u64);
}

#[test]
fn kitty_graphics_disabled() {
    const PNG_1X1: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let (mut t, rec) = recorded();
    t.write(b"ab");
    t.write(format!("\x1b_Ga=T,f=100,i=1;{PNG_1X1}\x1b\\").as_bytes());
    t.write(b"xy");
    assert_eq!(t.memory_usage().unwrap().image_bytes, 0);
    assert_eq!(rec.take_pty(), Vec::<Vec<u8>>::new());
    assert_eq!(row_text(&t, 0), "abxy");
    assert_eq!(t.cursor().unwrap(), (4, 0));
}

#[test]
fn mode_2027_default_on() {
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    assert!(t.mode(Mode::GRAPHEME_CLUSTER).unwrap());
    let family = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    t.write(family.as_bytes());
    assert_eq!(t.cursor().unwrap(), (2, 0));
    t.write(b"x");
    let first = t.cell(0, 0).unwrap();
    assert_eq!((first.text.as_str(), first.width), (family, CellWidth::Wide));
    assert_eq!(t.cell(1, 0).unwrap().width, CellWidth::SpacerTail);
    assert_eq!(t.cell(2, 0).unwrap().text, "x");
    assert_eq!(row_text(&t, 0), format!("{family}x"));

    // It is the reset default too: RIS keeps it on; a program may still turn it off.
    t.write(b"\x1bc");
    assert!(t.mode(Mode::GRAPHEME_CLUSTER).unwrap());
    t.write(b"\x1b[?2027l");
    assert!(!t.mode(Mode::GRAPHEME_CLUSTER).unwrap());
}

#[test]
fn mode_9001_is_read_from_ghostty() {
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    assert!(!t.mode(Mode::WIN32_INPUT).unwrap());
    t.write(b"\x1b[?9001h");
    assert!(t.mode(Mode::WIN32_INPUT).unwrap());
    // Split across writes it is still tracked.
    t.write(b"\x1b[?90");
    t.write(b"01l");
    assert!(!t.mode(Mode::WIN32_INPUT).unwrap());
    // ANSI and DEC mode 4 are different modes.
    t.write(b"\x1b[4h");
    assert!(t.mode(Mode::ansi(4)).unwrap());
    assert!(!t.mode(Mode::dec(4)).unwrap());
}

#[test]
fn continuation_tracking_on_before_first_write() {
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    t.write(b"\x1b[3");
    assert_eq!(t.continuation().unwrap(), b"\x1b[3");
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    t.write(b"\xC3");
    assert_eq!(t.continuation().unwrap(), b"\xC3");
}

/// AC-PTY-35: behind a console host a taller or wider screen keeps its first row and gets blank rows below, also after
/// a full reset; elsewhere scrollback comes down and the prompt stays on the last row.
#[test]
fn a_resize_brings_scrollback_back_unless_it_is_off() {
    // (width of each line, new size, the line on the first row and the prompt's row: pulled, kept)
    let cases = [
        (3, (80, 40), ("22", 39), ("38", 23)),
        (100, (120, 24), ("38", 23), ("49", 12)),
        (3, (100, 40), ("22", 39), ("38", 23)),
    ];
    for (width, (cols, rows), pulled, kept) in cases {
        for (on, (first, row)) in [(true, pulled), (false, kept)] {
            let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
            t.set_resize_pulls_scrollback(on).unwrap();
            t.write(b"\x1bc");
            for n in 1..=60 {
                t.write(format!("{n:.<width$}\r\n").as_bytes());
            }
            t.write(b"$ ");
            t.resize(cols, rows, 0, 0).unwrap();
            let at = format!("{width} wide at {cols}x{rows}, pulls: {on}");
            assert_eq!(row_text(&t, 0), format!("{first:.<width$}"), "{at}");
            assert_eq!(t.cursor().unwrap(), (2, row), "{at}");
            assert_eq!(row_text(&t, row.into()), "$", "{at}");
            assert!((row + 1..rows).all(|y| row_text(&t, y.into()).is_empty()), "{at}");
        }
    }
}

#[test]
fn default_colors_and_palette() {
    let (mut t, rec) = recorded();
    t.write(b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]4;1;?\x1b\\\x1b]4;9;?\x1b\\\x1b]4;208;?\x1b\\");
    assert_eq!(
        rec.take_pty(),
        vec![
            b"\x1b]10;rgb:d0d0/d0d0/d0d0\x1b\\".to_vec(),
            b"\x1b]11;rgb:0000/0000/0000\x1b\\".to_vec(),
            b"\x1b]4;1;rgb:e0e0/6c6c/7575\x1b\\".to_vec(),
            b"\x1b]4;9;rgb:ffff/8b8b/8b8b\x1b\\".to_vec(),
            b"\x1b]4;208;rgb:ffff/8787/0000\x1b\\".to_vec(),
        ]
    );

    let mut colors = Colors::ZOOKEEPR_OLED;
    colors.background = Rgb::hex(0x102030);
    colors.ansi[1] = Rgb::hex(0xaabbcc);
    t.set_colors(&colors).unwrap();
    t.write(b"\x1b]11;?\x1b\\\x1b]4;1;?\x1b\\");
    assert_eq!(
        rec.take_pty(),
        vec![
            b"\x1b]11;rgb:1010/2020/3030\x1b\\".to_vec(),
            b"\x1b]4;1;rgb:aaaa/bbbb/cccc\x1b\\".to_vec()
        ]
    );
}
