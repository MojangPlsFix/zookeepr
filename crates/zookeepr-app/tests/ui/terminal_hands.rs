//! What the hands do with a terminal, through the real root and a real core: the text of a selection copied at once
//! (AC-TERM-32) and the word that says so (AC-TERM-35), a file's name as a link (AC-TERM-37) and its menu (AC-TERM-38), and
//! clearing (AC-TERM-28).

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};

use crate::conn::{App, Home, add_work_project};
use crate::harness::fake_core;

const COPIED: &str = "term.copied";

fn click(app: &mut App, (col, row): (u16, u16), button: MouseButton, click_count: usize, modifiers: Modifiers) {
    app.driver.cell_hover(col, row, modifiers);
    let position = app.driver.cell_at(col, row);
    app.driver.dispatch(PlatformInput::MouseDown(MouseDownEvent {
        button,
        position,
        modifiers,
        click_count,
        first_mouse: false,
    }));
    app.driver.dispatch(PlatformInput::MouseUp(MouseUpEvent {
        button,
        position,
        modifiers,
        click_count,
    }));
}

fn clipboard(app: &mut App) -> Option<String> {
    app.driver
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// The row where a double click at its beginning selects `word`, once the shell has answered with `line`. A shell's prompt may
/// wrap, so the lines of the text do not tell the rows.
fn row_of(app: &mut App, line: &str, word: &str) -> u16 {
    let mut found = None;
    app.wait(line, |a| {
        let screen = a.screen().unwrap_or_default();
        let mut lines = screen.lines().map(str::trim);
        // Until the next prompt stands below it, it may move.
        if lines.any(|shown| shown == line) && lines.any(|below| !below.is_empty()) {
            found = (0..20).find(|row| {
                click(a, (3, *row), MouseButton::Left, 2, Modifiers::default());
                clipboard(a).as_deref() == Some(word)
            });
        }
        found.is_some()
    });
    found.expect("a row")
}

#[test]
fn a_terminal_in_the_hands_of_the_user() {
    let mut home = Home::new();
    let config = fake_core::config_with("[terminal]\ncopy_on_select = true\n", Vec::new());
    let mut app = App::open_with_config(&home, Some(config));
    app.connected(&mut home);
    let work = std::path::PathBuf::from(add_work_project(&app.cores[0].1));
    std::fs::create_dir_all(work.join("sub")).expect("folder");
    std::fs::write(work.join("sub").join("notes.txt"), "a line\n".repeat(300)).expect("file");
    app.new_tab_and_run("echo ready", "ready");
    app.driver.type_text("cd sub").keys("enter");
    app.driver.type_text("echo notes.txt:2").keys("enter");

    // What a double click selects is on the clipboard, and the pill says so.
    app.driver.capture().assert_absent(COPIED);
    let row = row_of(&mut app, "notes.txt:2", "notes.txt");
    assert!(app.driver.capture().has_id(COPIED));
    app.driver.advance(std::time::Duration::from_millis(1200));
    app.driver.capture().assert_absent(COPIED);

    // A right click asks the core, which knows the folder of the shell; the menu copies the whole path.
    click(&mut app, (3, row), MouseButton::Right, 1, Modifiers::default());
    let row_id = |a: &mut App| {
        a.read(|r, cx| {
            let palette = r.palette()?.read(cx).palette();
            palette.selected().map(|row| row.id.to_string())
        })
    };
    app.wait("the menu", |a| {
        row_id(a).as_deref() == Some("link:file:2:sub/notes.txt")
    });
    app.driver.keys("down enter");
    let path = clipboard(&mut app).expect("a path");
    assert_eq!(
        std::fs::canonicalize(path).expect("the file"),
        std::fs::canonicalize(work.join("sub").join("notes.txt")).expect("the file")
    );
    assert!(app.driver.capture().has_id(COPIED));

    // The history and the output go, the shell and its folder stay.
    app.driver.keys("ctrl-shift-l");
    app.wait("a clear screen", |a| a.screen().is_some_and(|s| !s.contains("notes")));
    let selected = app.read(|r, cx| {
        let view = r.active_tab().and_then(|id| r.terminal_view(id));
        view.expect("a terminal").read(cx).selection_text().expect("selection")
    });
    assert_eq!(selected, None, "what was selected is gone");
    app.driver.type_text("echo notes.txt:150").keys("enter");

    // Ctrl+click opens the page of the file at the line.
    let row = row_of(&mut app, "notes.txt:150", "notes.txt");
    app.wait("the page of the file", |a| {
        click(a, (3, row), MouseButton::Left, 1, Modifiers::control());
        a.read(|r, _| r.files_page_shown())
    });
    app.wait("the line", |a| {
        // The line under the pointer, so one near it.
        let line = a.read(|r, cx| r.files_line("sub/notes.txt", cx));
        line.is_some_and(|line| line.abs_diff(150) < 40)
    });
}
