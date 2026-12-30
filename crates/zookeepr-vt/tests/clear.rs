//! Taking away the history and what stands above the prompt (`Terminal::clearing`), and which rows are one command's
//! output (`Terminal::output_rows`).

use zookeepr_vt::text::{Gesture, Pos, Scroll};
use zookeepr_vt::{Hooks, Keep, Terminal};

const PROMPT: &str = "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\";
const RUNS: &str = "\x1b]133;C\x1b\\";

fn terminal(bytes: &str) -> Terminal {
    let mut terminal = Terminal::new(20, 6, Hooks::default()).unwrap();
    terminal.write(bytes.as_bytes());
    terminal
}

fn lines(count: usize) -> String {
    (0..count).map(|line| format!("line {line}\r\n")).collect()
}

/// Clears `terminal`, and says what is left with the place of the cursor and the rows of the history.
fn cleared(terminal: &mut Terminal, keep: Keep) -> (String, (u16, u16), usize) {
    assert!(terminal.at_ground().unwrap());
    let clearing = terminal.clearing(keep).unwrap().expect("the main screen");
    terminal.write(clearing.bytes.as_bytes());
    let text = terminal.read_text(100).unwrap();
    (text, terminal.cursor().unwrap(), terminal.scrollback_rows().unwrap())
}

/// AC-VT-35
#[test]
fn the_prompt_stays_with_what_is_typed_there_and_goes_to_the_top() {
    for (typed, left, cursor) in [
        ("", "$", (2, 0)),
        ("cargo test", "$ cargo test", (12, 0)),
        // Over two rows, and the cursor went back into the first one.
        ("cargo test --workspace\x1b[A", "$ cargo test --workspace", (4, 0)),
    ] {
        let mut t = terminal(&format!("{}{PROMPT}{typed}", lines(20)));
        assert_eq!(cleared(&mut t, Keep::Prompt), (left.to_owned(), cursor, 0), "{typed:?}");
        // The shell goes on where it was, and its mark is still one.
        t.write(b"!");
        assert_eq!(t.prompt_top().unwrap(), Some(0), "{typed:?}");
    }
    // A prompt of two rows.
    let mut t = terminal(&format!(
        "{}\x1b]133;A\x1b\\~/shop\r\n\x1b]133;P;k=c\x1b\\> \x1b]133;B\x1b\\",
        lines(9)
    ));
    assert_eq!(cleared(&mut t, Keep::Prompt), ("~/shop\n>".to_owned(), (2, 1), 0));
}

/// AC-VT-35
#[test]
fn a_program_that_runs_keeps_the_line_it_is_writing() {
    let mut t = terminal(&format!("{}{RUNS}half a line that wraps", lines(9)));
    assert_eq!(
        cleared(&mut t, Keep::Prompt),
        ("half a line that wraps".to_owned(), (2, 1), 0)
    );
    t.write(b" on\r\nnext");
    assert_eq!(t.read_text(9).unwrap(), "half a line that wraps on\nnext");
    // What stands below the cursor belongs to the program too.
    let mut t = terminal(&format!("{}a\r\nb\x1b[A", lines(2)));
    assert_eq!(cleared(&mut t, Keep::Prompt), ("a\nb".to_owned(), (1, 0), 0));
}

/// AC-VT-35: what cmd reads goes to the top from the row it begins in, with all of its rows.
#[test]
fn a_console_that_draws_the_line_again_keeps_all_of_it() {
    for (typed, left, cursor, height) in [
        ("", "$", (2, 0), 1),
        ("dir", "$ dir", (5, 0), 1),
        ("copy one.txt two.txt", "$ copy one.txt two.txt", (2, 1), 2),
        ("copy one.txt two.txt\x1b[A", "$ copy one.txt two.txt", (2, 0), 2),
    ] {
        let mut t = terminal(&format!("{}{PROMPT}{typed}", lines(20)));
        assert_eq!(cleared(&mut t, Keep::Typed), (left.to_owned(), cursor, 0), "{typed:?}");
        assert_eq!(t.typed_height().unwrap(), height, "{typed:?}");
        assert!(t.in_typed_line().unwrap(), "{typed:?}");
    }
}

/// AC-VT-35: what cmd's programs print looks typed, as it marks no command. It stands in lines of its own.
#[test]
fn output_behind_an_unmarked_command_is_no_typed_line() {
    for (typed, line) in [
        ("dir\r\n", false),
        ("dir\r\none\r\ntwo", false),
        ("copy one.txt two.txt\r\none", false),
        ("eighteen.character", true),
        ("eighteen.character\r\n", true),
        ("eighteen.character\r\none\r\n", false),
    ] {
        let t = terminal(&format!("{}{PROMPT}{typed}", lines(9)));
        assert_eq!(t.in_typed_line().unwrap(), line, "{typed:?}");
    }
    assert!(!terminal("$ dir").in_typed_line().unwrap(), "no marks");
}

/// AC-VT-35: ConPTY keeps the row of its cursor alone.
#[test]
fn a_console_keeps_the_row_of_the_cursor() {
    let mut t = terminal(&format!("{}over\r\n{PROMPT}dir\r\nbelow\x1b[A", lines(9)));
    assert_eq!(cleared(&mut t, Keep::CursorRow), ("$ dir".to_owned(), (5, 0), 0));
    let mut t = Terminal::new(20, 1, Hooks::default()).unwrap();
    t.write(b"a\r\nb");
    assert_eq!(cleared(&mut t, Keep::CursorRow), ("b".to_owned(), (1, 0), 0));
}

/// AC-VT-35: where moving rows would show, or the program counts them, the history goes alone.
#[test]
fn a_screen_that_cannot_be_moved_loses_its_history_only() {
    let screen = "line 5\nline 6\nline 7\nline 8";
    for (state, keep) in [
        ("", Keep::Screen),
        ("\x1b[2;4r\x1b[6H", Keep::Prompt),
        ("\x1b[41m", Keep::Prompt),
        ("\x1b[?6h\x1b[6H", Keep::Prompt),
    ] {
        let mut t = terminal(&format!("{}{state}", lines(9)));
        let cursor = t.cursor().unwrap();
        assert!(!t.clearing(keep).unwrap().unwrap().moves, "{state:?}");
        let (text, after, history) = cleared(&mut t, keep);
        assert!(text.ends_with(screen), "{state:?}: {text}");
        assert_eq!((after, history), (cursor, 0), "{state:?}");
    }
    // A full row, where the next character opens the row below.
    let mut t = terminal(&format!("{}{}", lines(9), "x".repeat(20)));
    cleared(&mut t, Keep::Prompt);
    t.write(b"y");
    assert!(t.read_text(1).unwrap().ends_with("xy"));
}

/// AC-VT-35: what is selected goes with the text it was, and moves with the prompt's.
#[test]
fn a_selection_above_the_prompt_goes_with_it() {
    let select = |t: &mut Terminal, first: u32, last: u32| {
        let (first, last) = (Pos::active(0, first), Pos::active(19, last));
        assert!(t.select(Gesture::Cell, first, last, false).unwrap());
    };
    let mut t = terminal(&format!("{}{PROMPT}ls", lines(20)));
    select(&mut t, 1, 3);
    cleared(&mut t, Keep::Prompt);
    assert_eq!(t.selection_format_alloc().unwrap(), None);

    let mut t = terminal(&format!("{}{PROMPT}ls", lines(20)));
    select(&mut t, 5, 5);
    cleared(&mut t, Keep::Prompt);
    assert_eq!(t.selection_format_alloc().unwrap().as_deref(), Some("$ ls"));
}

/// AC-VT-35
#[test]
fn a_full_screen_program_and_its_hidden_screen_are_left_alone() {
    let t = terminal(&format!("{}\x1b[?1049hvim", lines(20)));
    assert_eq!(t.clearing(Keep::Prompt).unwrap(), None);
    assert!(!terminal("a\x1b[3").at_ground().unwrap());
}

/// AC-VT-35: a viewer that parses the same bytes shows the same, wherever it was scrolled to.
#[test]
fn who_shows_it_ends_up_with_the_same_screen() {
    let mut t = terminal(&format!("{}{PROMPT}ls", lines(20)));
    let mut viewer = Terminal::new(20, 6, Hooks::default()).unwrap();
    viewer.write(&t.repaint_final(100).unwrap().bytes);
    viewer.scroll_viewport(Scroll::Top).unwrap();
    let bytes = t.clearing(Keep::Prompt).unwrap().unwrap().bytes;
    for screen in [&mut t, &mut viewer] {
        screen.write(bytes.as_bytes());
        assert_eq!(screen.read_text(9).unwrap(), "$ ls");
        assert!(screen.scrollbar().unwrap().at_bottom());
    }
    assert_eq!(t.cursor().unwrap(), viewer.cursor().unwrap());
}

/// AC-TERM-34: the same from the marks of a live shell and from those a repaint keeps.
#[test]
fn the_output_of_a_command_lies_between_two_prompts() {
    let bytes = format!(
        "hello\r\n{PROMPT}make all of it with a long line\r\n{RUNS}one\r\n\r\ntwo\r\n\r\n{PROMPT}ls\r\n{RUNS}a b\r\n\r\n"
    );
    let live = terminal(&bytes);
    let mut painted = Terminal::new(20, 6, Hooks::default()).unwrap();
    painted.write(&live.repaint_final(100).unwrap().bytes);
    for (t, name) in [(&live, "live"), (&painted, "painted")] {
        let rows: Vec<_> = (0..12).map(|at| t.output_rows(at, false).unwrap()).collect();
        let (first, second) = (Some((3, 5)), Some((8, 8)));
        assert_eq!(
            rows,
            [
                Some((0, 0)),
                // The prompt, the rest of its long line, and the empty row under the output.
                None,
                None,
                first,
                first,
                first,
                None,
                None,
                second,
                None,
                None,
                None
            ],
            "{name}"
        );
    }
    let bare = terminal("a\r\nb\r\n");
    assert_eq!(bare.output_rows(0, false).unwrap(), None, "no marks");
    assert_eq!(
        bare.output_rows(0, true).unwrap(),
        Some((0, 1)),
        "they fell out of the history"
    );
}
