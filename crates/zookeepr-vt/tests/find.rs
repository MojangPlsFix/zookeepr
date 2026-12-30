//! Finding text in the screen and the scrollback, and the line and address around a cell.

use zookeepr_vt::find::{FIND_MAX, Match, Toward};
use zookeepr_vt::text::Scroll;
use zookeepr_vt::{Hooks, Terminal};

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, Hooks::new()).unwrap()
}

fn numbered(range: std::ops::RangeInclusive<usize>) -> String {
    range.map(|i| format!("line {i}\r\n")).collect()
}

/// Runs the search to its end; the turns it took.
fn finish(t: &mut Terminal) -> usize {
    let mut turns = 1;
    while t.find_step().unwrap() {
        turns += 1;
    }
    turns
}

fn total(t: &mut Terminal) -> usize {
    t.found().unwrap().expect("a search").total
}

/// The matches in the viewport as `(row, first column, last column)`.
fn marks(t: &mut Terminal) -> Vec<(u16, u16, u16)> {
    let found = t.found().unwrap().expect("a search");
    assert!(found.matches.iter().all(|m| m.start.1 == m.end.1), "{found:?}");
    found.matches.iter().map(|m| (m.start.1, m.start.0, m.end.0)).collect()
}

#[test]
fn a_search_finds_the_screen_and_the_scrollback_in_either_case() {
    let mut t = term(40, 5);
    t.write(numbered(1..=300).as_bytes());
    assert_eq!(t.found().unwrap(), None);
    t.find("LINE 29").unwrap();
    finish(&mut t);
    // 29 and 290 to 299.
    assert_eq!(total(&mut t), 11);
    // The screen shows 297 to 300 and the empty last row.
    assert_eq!(marks(&mut t), [(0, 0, 6), (1, 0, 6), (2, 0, 6)]);
    t.find("no such text").unwrap();
    finish(&mut t);
    assert_eq!((total(&mut t), marks(&mut t)), (0, vec![]));
    t.find("").unwrap();
    assert_eq!(t.found().unwrap(), None);
    assert!(!t.find_step().unwrap());
}

/// A full scrollback is read a page at a time: no turn finds more than one page of rows holds.
#[test]
fn a_full_scrollback_is_read_in_bounded_turns() {
    let mut t = term(80, 24);
    t.write(numbered(1..=20_000).as_bytes());
    let rows = t.scrollback_rows().unwrap() + 23;
    assert!(rows > 9_000, "{rows}");
    t.find("line").unwrap();
    let (mut before, mut most, mut turns) = (0, 0, 0);
    loop {
        let more = t.find_step().unwrap();
        turns += 1;
        // Nothing changed, so reading it adds nothing to the turn's work.
        let now = total(&mut t);
        most = most.max(now - before);
        before = now;
        if !more {
            break;
        }
    }
    assert_eq!(before, rows, "every line has one match");
    assert!(most <= 1_000, "{most} rows in one turn");
    assert!(turns >= rows / most, "{turns} turns");
}

/// A letter that is everywhere ends the reading at the limit, with the newest matches found and steps among them.
#[test]
fn a_search_stops_reading_at_the_limit() {
    let mut t = term(100, 24);
    t.write(format!("{}\r\n", "e".repeat(100)).repeat(5_000).as_bytes());
    t.find("e").unwrap();
    finish(&mut t);
    let found = t.found().unwrap().unwrap().clone();
    assert!(found.total >= FIND_MAX && found.total < 500_000, "{}", found.total);
    assert!(!found.complete && !found.reading());
    assert_eq!(found.matches.len(), 23 * 100);
    assert!(t.find_select(Toward::Older).unwrap().is_some());
}

#[test]
fn a_match_goes_over_wrapped_rows_and_wide_characters() {
    let mut t = term(10, 6);
    t.write("12345needle\r\n漢字 needle 漢字".as_bytes());
    t.find("needle").unwrap();
    finish(&mut t);
    let found = t.found().unwrap().unwrap().clone();
    let at = |start, end| Match { start, end };
    assert_eq!(found.matches, [at((5, 0), (0, 1)), at((5, 2), (0, 3))]);
    t.find("漢字").unwrap();
    finish(&mut t);
    // Both cells of a wide character belong to it.
    let found = t.found().unwrap().unwrap().clone();
    assert_eq!(found.total, 2);
    assert_eq!(found.matches[0].start, (0, 2));
    assert!((2..=3).contains(&found.matches[0].end.0), "{found:?}");
}

#[test]
fn the_marks_follow_new_output_a_scroll_a_resize_and_a_clear() {
    let mut t = term(40, 5);
    t.write(numbered(1..=20).as_bytes());
    t.find("line 1").unwrap();
    finish(&mut t);
    assert_eq!(
        (total(&mut t), marks(&mut t)),
        (11, vec![(0, 0, 5), (1, 0, 5), (2, 0, 5)])
    );
    t.write(b"line 1 again\r\n");
    assert_eq!(
        (total(&mut t), marks(&mut t)),
        (12, vec![(0, 0, 5), (1, 0, 5), (3, 0, 5)])
    );
    t.scroll_viewport(Scroll::Top).unwrap();
    assert_eq!(marks(&mut t), [(0, 0, 5)]);
    t.scroll_viewport(Scroll::Bottom).unwrap();
    t.resize(40, 3, 8, 16).unwrap();
    finish(&mut t);
    assert_eq!((total(&mut t), marks(&mut t)), (12, vec![(1, 0, 5)]));
    // The screen and the scrollback go.
    t.write(b"\x1b[H\x1b[2J\x1b[3J");
    finish(&mut t);
    assert_eq!((total(&mut t), marks(&mut t)), (0, vec![]));
}

/// The alternate screen has no scrollback, and leaving it brings the main screen's matches back.
#[test]
fn a_full_screen_program_is_searched_on_its_screen_only() {
    let mut t = term(40, 5);
    t.write(numbered(1..=50).as_bytes());
    t.find("line").unwrap();
    finish(&mut t);
    assert_eq!(total(&mut t), 50);
    t.write(b"\x1b[?1049h\x1b[Hone line");
    finish(&mut t);
    assert_eq!((total(&mut t), marks(&mut t)), (1, vec![(0, 4, 7)]));
    t.write(b"\x1b[?1049l");
    finish(&mut t);
    assert_eq!(total(&mut t), 50);
}

#[test]
fn steps_go_from_the_newest_match_to_older_ones_and_around() {
    let mut t = term(40, 5);
    t.write(numbered(1..=30).as_bytes());
    t.find("line 2").unwrap();
    finish(&mut t);
    // Rows 1 (line 2) and 19 to 28 (lines 20 to 29).
    assert_eq!(total(&mut t), 11);
    let selected = |t: &mut Terminal| t.found().unwrap().unwrap().selected;
    assert_eq!(selected(&mut t), None);
    assert_eq!(t.find_select(Toward::Older).unwrap(), Some((28, 28)));
    assert_eq!(selected(&mut t), Some(0));
    assert_eq!(t.found().unwrap().unwrap().current.map(|m| m.start), Some((0, 2)));
    assert_eq!(t.find_select(Toward::Older).unwrap(), Some((27, 27)));
    assert_eq!(t.find_select(Toward::Newer).unwrap(), Some((28, 28)));
    assert_eq!(t.find_select(Toward::Newer).unwrap(), Some((1, 1)));
    // The step did not scroll, so the match is not in view.
    assert_eq!(
        (selected(&mut t), t.found().unwrap().unwrap().current),
        (Some(10), None)
    );
    assert!(t.scrollbar().unwrap().at_bottom());
    assert_eq!(t.find_select(Toward::Older).unwrap(), Some((28, 28)));
    // New output keeps the match stepped to.
    t.write(b"line 2\r\n");
    assert_eq!(selected(&mut t), Some(1));
    t.find("nothing").unwrap();
    assert_eq!(t.find_select(Toward::Older).unwrap(), None);
}

/// The first cell of a full-screen program is searched like the rest, for one-cell and two-cell characters; a step
/// goes among what its screen shows and stays on its match while the screen changes elsewhere.
#[test]
fn a_full_screen_program_is_searched_from_its_first_cell() {
    let mut t = term(20, 4);
    t.write("\x1b[?1049h\x1b[HX\x1b[2;1H漢".as_bytes());
    for needle in ["X", "漢"] {
        t.find(needle).unwrap();
        finish(&mut t);
        assert_eq!(
            (total(&mut t), t.found().unwrap().unwrap().matches.len()),
            (1, 1),
            "{needle}"
        );
        assert!(t.find_select(Toward::Older).unwrap().is_some(), "{needle}");
    }
    t.write(b"\x1b[HXX\x1b[4;1HX\x1b[2;1H\x1b[K");
    t.find("X").unwrap();
    assert_eq!(total(&mut t), 3);
    let selected = |t: &mut Terminal| {
        let found = t.found().unwrap().unwrap().clone();
        (found.selected, found.current.map(|m| m.start))
    };
    assert_eq!(selected(&mut t), (None, None));
    assert_eq!(t.find_select(Toward::Newer).unwrap(), Some((0, 0)));
    assert_eq!(selected(&mut t), (Some(2), Some((0, 0))));
    assert_eq!(t.find_select(Toward::Older).unwrap(), Some((3, 3)));
    assert_eq!(selected(&mut t), (Some(0), Some((0, 3))));
    t.find_select(Toward::Older).unwrap();
    assert_eq!(selected(&mut t), (Some(1), Some((1, 0))));
    t.write(b"\x1b[3;1HX");
    assert_eq!(selected(&mut t), (Some(2), Some((1, 0))));
    // Its match is overwritten: the newest one, as on the main screen.
    t.write(b"\x1b[1;2Ho");
    assert_eq!(selected(&mut t), (Some(0), Some((0, 3))));
    t.write(b"\x1b[H\x1b[2J");
    assert_eq!(selected(&mut t), (None, None));
    assert_eq!(t.find_select(Toward::Older).unwrap(), None);
}

/// Matches the search of the main screen holds, whatever screen is shown.
fn held(t: &mut Terminal) -> usize {
    t.write(b"\x1b[?1049l");
    total(t)
}

/// The history behind a full-screen program is not read for it.
#[test]
fn a_full_screen_program_does_not_read_the_history_behind_it() {
    let mut t = term(100, 24);
    t.write(format!("{}\r\n", "e".repeat(100)).repeat(8_000).as_bytes());
    t.write(b"\x1b[?1049h\x1b[He");
    t.find("e").unwrap();
    assert_eq!(finish(&mut t), 1);
    assert_eq!(total(&mut t), 1);
    let behind = held(&mut t);
    assert!(behind < FIND_MAX, "{behind}");
    finish(&mut t);
    assert!(total(&mut t) >= FIND_MAX, "it is read once it shows");
}

/// Output that keeps bringing matches does not collect them without end: the search starts over instead, also when it
/// had stopped at its limit.
#[test]
fn moving_output_stays_within_the_limit() {
    let page = format!("{}\r\n", "e".repeat(100)).repeat(300);
    let mut t = term(100, 24);
    t.write(page.repeat(20).as_bytes());
    t.find("e").unwrap();
    finish(&mut t);
    let mut most = 0;
    for _ in 0..30 {
        t.write(page.as_bytes());
        most = most.max(total(&mut t));
        if t.found().unwrap().unwrap().reading() {
            finish(&mut t);
        }
    }
    assert!(most <= 3 * FIND_MAX, "{most}");
    assert!(total(&mut t) >= FIND_MAX);
}

/// Pages the search knows are freed while output flows past the scrollback limit.
#[test]
fn a_search_survives_a_flood_that_drops_the_scrollback() {
    let mut t = Terminal::with_scrollback(80, 24, Hooks::new(), 1_000, 1 << 20).unwrap();
    t.find("line 7").unwrap();
    for block in 0..60 {
        let from = block * 500 + 1;
        t.write(numbered(from..=from + 499).as_bytes());
        t.find_step().unwrap();
        t.find_select(if block % 2 == 0 { Toward::Older } else { Toward::Newer })
            .unwrap();
        t.scroll_viewport(Scroll::Delta(-40)).unwrap();
        t.found().unwrap();
    }
    finish(&mut t);
    let shown = t.read_text(usize::MAX).unwrap().matches("line 7").count();
    assert_eq!(total(&mut t), shown);
    // The search ends with its terminal.
    drop(t);
}

#[test]
fn a_line_joins_its_wrapped_rows_and_skips_the_padding_of_wide_characters() {
    let mut t = term(5, 6);
    t.write("abcd漢ef\r\nnext".as_bytes());
    let line = t.line_around((1, 1), 10).unwrap().unwrap();
    let text: String = line.cells.iter().map(|c| c.text.as_str()).collect();
    // 漢 does not fit the first row's last column.
    assert_eq!(text, "abcd漢ef");
    let at = &line.cells[line.at];
    assert_eq!((at.text.as_str(), at.x, at.y), ("漢", 0, 1));
    let next = t.line_around((0, 2), 10).unwrap().unwrap();
    assert_eq!(
        next.cells[..4].iter().map(|c| c.text.as_str()).collect::<String>(),
        "next"
    );
    assert_eq!(next.at, 0);
    // At most the rows asked for.
    let row = t.line_around((0, 0), 0).unwrap().unwrap();
    assert!(row.cells.iter().all(|c| c.y == 0));
    for outside in [(5, 0), (0, 6)] {
        assert_eq!(t.line_around(outside, 1).unwrap(), None);
    }
}

/// A link on the screen's last row can be followed although the row says that it goes on: below a scroll region a
/// line that wraps there stays on that row, and no row follows.
#[test]
fn a_last_row_with_a_wrap_mark_is_still_a_line() {
    let mut t = term(5, 3);
    t.write(b"\x1b[1;2r\x1b[3;1Habcdef");
    assert!(t.line_around((0, 2), 10).unwrap().is_some());
}

#[test]
fn a_cell_tells_its_osc_8_address() {
    let mut t = term(20, 3);
    t.write("\x1b]8;;https://a.example/\x1b\\here\x1b]8;;\x1b\\ no".as_bytes());
    assert_eq!(t.hyperlink((3, 0), 100).unwrap().as_deref(), Some("https://a.example/"));
    assert_eq!(t.hyperlink((3, 0), 18).unwrap().as_deref(), Some("https://a.example/"));
    assert_eq!(t.hyperlink((3, 0), 17).unwrap(), None);
    assert_eq!(t.hyperlink((5, 0), 100).unwrap(), None);
    assert_eq!(t.hyperlink((99, 0), 100).unwrap(), None);
}

/// `cargo test --release -- --ignored`: what a turn and a frame of the worst search cost.
#[test]
#[ignore = "a measurement"]
fn cost() {
    for (needle, row) in [("line", "line 123456"), ("e", &"e".repeat(200)[..])] {
        let mut t = term(200, 50);
        t.write(format!("{row}\r\n").repeat(20_000).as_bytes());
        t.find(needle).unwrap();
        let (mut worst, mut turns) = (std::time::Duration::ZERO, 0);
        loop {
            let at = std::time::Instant::now();
            let more = t.find_step().unwrap();
            worst = worst.max(at.elapsed());
            turns += 1;
            if !more {
                break;
            }
        }
        t.found().unwrap();
        let at = std::time::Instant::now();
        for _ in 0..20 {
            t.write(b"x\r\n");
            t.found().unwrap();
        }
        println!(
            "{needle}: {turns} turns, worst {worst:?}, frame {:?}, total {}",
            at.elapsed() / 20,
            total(&mut t)
        );
    }
}

/// What is typed at a marked prompt is told from the prompt itself: an emptied input area is empty, a recalled
/// command is not, and a program's output is no prompt.
#[test]
fn a_marked_prompt_tells_whether_something_is_typed_at_it() {
    let mut t = term(20, 4);
    assert_eq!(t.prompt_input_empty().unwrap(), None);
    assert!(!t.has_prompts().unwrap());
    t.write(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_eq!(t.prompt_input_empty().unwrap(), Some(true));
    t.write(b"abc");
    assert_eq!(t.prompt_input_empty().unwrap(), Some(false));
    t.write(b"\x08\x08\x08\x1b[K");
    assert_eq!(t.prompt_input_empty().unwrap(), Some(true));
    t.write(b"ls\r\n\x1b]133;C\x07out\r\n");
    assert_eq!(t.prompt_input_empty().unwrap(), None);
    assert!(t.has_prompts().unwrap());
}

/// AC-NOTIF-23: what was typed is read above what its command prints, over the rows it wrapped to, without the prompt before
/// and beside it; the line of an earlier prompt is not mistaken for it.
#[test]
fn the_line_whose_command_began_is_read_from_the_screen() {
    let mut t = term(12, 8);
    let read = |t: &zookeepr_vt::Terminal, max| t.typed_line(max).unwrap();
    assert_eq!(read(&t, 99), None);
    t.write(b"\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
    assert_eq!(read(&t, 99).as_deref(), Some("ls"));
    // Two lines of prompt, one drawn at the right, a line that wraps and one that goes on.
    t.write(b"\x1b]133;A\x07top\r\n$ \x1b]133;P;k=r\x07\x1b[10Gzz\x1b[3G\x1b]133;B\x07");
    t.write("npm\x1b[K\r\n\x1b]133;P;k=s\x07> \x1b]133;B\x07run bü1234567\r\n\x1b]133;C\x07more\r\n".as_bytes());
    assert_eq!(read(&t, 99).as_deref(), Some("npm run bü1234567"));
    assert_eq!(read(&t, 5).as_deref(), Some("npm r"));
    t.write(b"\x1b[?1049h");
    assert_eq!(read(&t, 99), None, "a program draws");
}

/// A view that stands between two rows shows a part of one more: its matches count too, wherever it stands.
#[test]
fn the_row_below_the_viewport_is_searched_with_it() {
    // Wide, so that a page holds few rows.
    let mut t = term(200, 5);
    let rows = 800;
    for n in 0..rows {
        t.write(format!("row {n}\r\n").as_bytes());
    }
    t.find("row").unwrap();
    while t.find_step().unwrap() {}
    for top in 0..rows - 5 {
        t.scroll_viewport(Scroll::Row(top)).unwrap();
        let whole = t.found().unwrap().unwrap().matches.len();
        let found = t.found_in_view(true).unwrap().unwrap();
        let starts: Vec<u16> = found.matches.iter().map(|m| m.start.1).collect();
        assert_eq!((whole, starts), (5, vec![0, 1, 2, 3, 4, 5]), "from row {top}");
        assert_eq!(found.total, rows);
        assert_eq!(t.scrollbar().unwrap().offset, top as u64);
    }
    t.scroll_viewport(Scroll::Bottom).unwrap();
    assert_eq!(
        t.found_in_view(true).unwrap().unwrap().matches.len(),
        4,
        "nothing is below"
    );
}
