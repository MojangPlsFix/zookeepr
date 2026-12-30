//! The place on the main screen that a terminal remembers (what stands above it is from before a command).

use zookeepr_vt::text::{Gesture, Pos};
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

/// A cell someone holds on to stays with its text while the history drops its oldest rows, and is nowhere once it is dropped
/// itself, erased, or on the screen that is hidden.
#[test]
fn a_tracked_cell_stays_with_its_text() {
    let mut t = Terminal::with_scrollback(20, 5, Hooks::new(), 5000, 1 << 24).unwrap();
    let fill = |t: &mut Terminal, from: usize, rows: usize| {
        for n in from..from + rows {
            t.write(format!("{n}\r\n").as_bytes());
        }
    };
    fill(&mut t, 0, 6000);
    t.write(b"here\r\n");
    let row = t.scrollback_rows().unwrap() as u32 + 3;
    let place = t.track(Pos::screen(2, row)).unwrap();
    let mut dropped = false;
    for n in 0..20_000 {
        fill(&mut t, n, 1);
        let (x, y) = t.whereabouts(&place).unwrap().expect("still there");
        assert_eq!(x, 2);
        if y != row {
            assert!(y < row && t.text_from(y as usize).unwrap().starts_with("here\n0\n1\n"));
            dropped = true;
            break;
        }
    }
    assert!(dropped, "the history dropped nothing");
    t.write(b"\x1b[?1049h");
    assert_eq!(t.whereabouts(&place).unwrap(), None);
    t.write(b"\x1b[?1049l");
    assert!(t.whereabouts(&place).unwrap().is_some());
    t.write(b"\x1b[3J");
    assert_eq!(t.whereabouts(&place).unwrap(), None);
}

/// A selection whose text is gone is none, not the first cell of what is left; one cut short keeps the rest.
#[test]
fn a_selection_goes_with_its_text() {
    let select = |t: &mut Terminal, first: u32, last: u32| {
        assert!(
            t.select(Gesture::Cell, Pos::screen(0, first), Pos::screen(19, last), false)
                .unwrap()
        );
    };
    let numbers = |t: &mut Terminal, rows: usize| {
        for n in 0..rows {
            t.write(format!("line {n}\r\n").as_bytes());
        }
    };
    let mut t = Terminal::with_scrollback(20, 5, Hooks::new(), 1000, 1 << 20).unwrap();
    numbers(&mut t, 30);
    for upwards in [false, true] {
        let (a, b) = if upwards { (12, 10) } else { (10, 12) };
        select(&mut t, a, b);
        numbers(&mut t, 5000);
        assert_eq!(t.selection().unwrap(), None);
        assert_eq!(t.selection_format_alloc().unwrap(), None);
    }

    // Erased with the history, whole or in part.
    let history = t.scrollback_rows().unwrap() as u32;
    select(&mut t, history - 5, history - 3);
    t.write(b"\x1b[3J");
    assert_eq!(t.selection().unwrap(), None);
    numbers(&mut t, 30);
    let history = t.scrollback_rows().unwrap() as u32;
    select(&mut t, history - 2, history + 1);
    t.write(b"\x1b[3J");
    let left = t.selection_format_alloc().unwrap().expect("the rows of the screen");
    assert_eq!(left.lines().count(), 2);
}
