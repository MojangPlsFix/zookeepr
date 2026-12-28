//! The place on the main screen that a terminal remembers (what stands above it is from before a command).

use zookeepr_vt::{Hooks, Terminal};

const MARKED: &[u8] = b"\x1b]133;A\x07~/proj\r\n$ \x1b]133;B\x07";

fn term(bytes: &[u8]) -> Terminal {
    let mut t = Terminal::with_scrollback(20, 5, Hooks::new(), 100, 1 << 20).unwrap();
    writes(&mut t, bytes);
    t
}

fn writes(t: &mut Terminal, bytes: &[u8]) {
    t.write(bytes);
    t.follow_anchor(bytes).unwrap();
}

/// What stands from the remembered row on.
fn since(t: &Terminal) -> Option<String> {
    let row = t.anchor().unwrap()?;
    Some(t.text_from(row as usize).unwrap())
}

#[test]
fn the_place_goes_with_its_row() {
    let mut t = term(b"old\r\n$ ");
    assert_eq!(since(&t), None, "none was remembered");
    assert!(t.anchor_input().unwrap());
    writes(&mut t, b"cmd\r\n");
    let out: String = (1..=30).map(|n| format!("{n}\r\n")).collect();
    writes(&mut t, out.as_bytes());
    let all = format!("$ cmd\n{}", out.replace("\r\n", "\n"));
    assert_eq!(since(&t).as_deref(), Some(all.trim_end()), "into the history");
    t.resize(3, 5, 30, 50).unwrap();
    assert_eq!(since(&t).as_deref(), Some(all.trim_end()), "and through a resize");
}

/// A shell may draw its prompt shorter once Enter was pressed: what the command writes then begins a row higher.
#[test]
fn a_marked_prompt_is_remembered_from_its_first_row() {
    let mut t = term(&[b"old\r\n", MARKED].concat());
    t.anchor_input().unwrap();
    writes(&mut t, b"cmd\r\nout");
    assert_eq!(since(&t).as_deref(), Some("~/proj\n$ cmd\nout"));
}

#[test]
fn a_cleared_screen_begins_anew() {
    for clear in ["\x1b[H\x1b[2J\x1b[3J", "\x1b[H\x1b[J", "\x1bc"] {
        let mut t = term(b"old\r\nold\r\nold\r\n$ ");
        t.anchor_input().unwrap();
        // More than one row in the same piece of output: the cursor is below the place again.
        writes(
            &mut t,
            format!("clear\r\n{clear}one\r\ntwo\r\nthree\r\nfour\r\n").as_bytes(),
        );
        assert_eq!(since(&t).as_deref(), Some("one\ntwo\nthree\nfour"), "{clear:?}");
    }
    // A program that only goes back up writes from there on.
    let mut t = term(b"old\r\nold\r\n$ ");
    t.anchor_input().unwrap();
    writes(&mut t, b"\x1b[1A\r\x1b[Jup");
    assert_eq!(since(&t).as_deref(), Some("up"));
}

/// The alternate screen has no history: the place on the main one stays, and none is remembered there.
#[test]
fn the_alternate_screen_is_another_one() {
    let mut t = term(b"old\r\n$ ");
    t.anchor_input().unwrap();
    writes(&mut t, b"top\r\n\x1b[?1049h\x1b[H\x1b[2Jtable");
    assert!(!t.anchor_input().unwrap());
    writes(&mut t, b"\x1b[?1049lout");
    assert_eq!(since(&t).as_deref(), Some("$ top\nout"));
}

/// Where the history no longer reaches back to the place, all that is left came after it.
#[test]
fn a_place_that_was_dropped_is_none() {
    let mut t = Terminal::with_scrollback(20, 5, Hooks::new(), 10, 4096).unwrap();
    t.write(b"$ ");
    t.anchor_input().unwrap();
    for n in 0..20_000 {
        t.write(format!("{n}\r\n").as_bytes());
    }
    assert_eq!(t.anchor().unwrap(), None);
    t.anchor_input().unwrap();
    assert!(t.anchor().unwrap().is_some(), "and another one can be remembered");
}
