//! What the hands do with a terminal, through the real root and a real core: the text of a selection copied at once
//! (AC-TERM-32) and the word that says so (AC-TERM-35), a file's name as a link (AC-TERM-37) and its menu (AC-TERM-38), and
//! clearing (AC-TERM-28).

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};

use zookeepr_app::ui::terminal_view::TerminalEvent;
use zookeepr_app::vm::conn_state::Phase;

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

/// Writes `line 1 of the output` to `line <n> of the output`.
fn lines_command(n: usize) -> String {
    if cfg!(windows) {
        format!("1..{n} | % {{ \"line $_ of the output\" }}")
    } else {
        format!("for i in $(seq 1 {n}); do echo \"line $i of the output\"; done")
    }
}

fn lines(range: std::ops::RangeInclusive<usize>) -> String {
    let all: Vec<String> = range.map(|i| format!("line {i} of the output")).collect();
    all.join("\n")
}

/// Waits until line `n` stands above the next prompt.
fn printed(app: &mut App, n: usize) {
    app.wait("the output", |a| {
        let screen = a.screen().unwrap_or_default();
        let mut rows = screen.lines().map(str::trim);
        rows.any(|line| line == format!("line {n} of the output")) && rows.any(|line| !line.is_empty())
    });
}

/// Three clicks as a hand does them, then `Ctrl+C`; what is on the clipboard after that.
fn three_clicks(app: &mut App, at: (u16, u16)) -> String {
    let old = gpui::ClipboardItem::new_string("what was copied before".to_owned());
    app.driver.cx.update(|cx| cx.write_to_clipboard(old));
    for n in 1..=3 {
        click(app, at, MouseButton::Left, n, Modifiers::default());
    }
    app.driver.keys("ctrl-c");
    clipboard(app).unwrap_or_default()
}

fn assert_whole(got: &str, want: &str, what: &str) {
    let ends = |text: &str| (text.lines().count(), text.lines().next().map(str::to_owned));
    assert!(got == want, "{what}: {:?} instead of {:?}", ends(got), ends(want));
}

/// Runs `wait` until the new core has the visible tab again.
fn restart(app: &mut App, home: &mut Home) {
    let before = app.read(|r, _| r.core_pid());
    home.restart_core();
    app.wait("the new core", |a| {
        a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid().is_some() && r.core_pid() != before)
    });
    home.pids.extend(app.read(|r, _| r.core_pid()));
    app.wait("the tab's paint", |a| {
        a.read(|r, cx| {
            let view = r.active_tab().and_then(|id| r.terminal_view(id));
            view.is_some_and(|view| !view.read(cx).input_held())
        })
    });
}

/// AC-TERM-34: three clicks take the whole output, however little of it is on the screen and whatever happened to the tab
/// since; `Ctrl+C` copies all of it.
#[test]
fn ac_term_34_a_long_output_is_copied_whole() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    for n in [400, 3000] {
        app.driver.type_text(&lines_command(n)).keys("enter");
        printed(&mut app, n);
        for at in [(3, 1), (3, 15)] {
            assert_whole(&three_clicks(&mut app, at), &lines(1..=n), "at the newest line");
        }
        app.driver.keys("ctrl-shift-pageup ctrl-shift-pageup");
        assert_whole(&three_clicks(&mut app, (3, 5)), &lines(1..=n), "scrolled back");
    }
    // A right click leaves what is selected alone, and so does scrolling.
    for n in 1..=3 {
        click(&mut app, (3, 5), MouseButton::Left, n, Modifiers::default());
    }
    click(&mut app, (3, 8), MouseButton::Right, 1, Modifiers::default());
    app.driver.keys("ctrl-shift-home ctrl-shift-end ctrl-shift-c");
    assert_whole(
        &clipboard(&mut app).unwrap_or_default(),
        &lines(1..=3000),
        "after a right click",
    );
    // A third click that came too late is a first one: nothing is selected, and nothing says that it was copied.
    app.driver.advance(std::time::Duration::from_millis(1200));
    app.driver
        .cx
        .update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".to_owned())));
    for n in [1, 2, 1] {
        click(&mut app, (3, 5), MouseButton::Left, n, Modifiers::default());
    }
    app.driver.keys("ctrl-shift-c");
    assert_eq!(clipboard(&mut app).as_deref(), Some("old"));
    app.driver.capture().assert_absent(COPIED);
    // A selection dragged from the first line of the history to the last.
    app.driver.keys("ctrl-shift-home");
    let (from, to) = (app.driver.cell_at(0, 0), app.driver.cell_at(60, 28));
    app.driver.dispatch(PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: from,
        click_count: 1,
        ..Default::default()
    }));
    app.driver.keys("ctrl-shift-end");
    app.driver.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        ..Default::default()
    }));
    app.driver.dispatch(PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
        position: to,
        click_count: 1,
        ..Default::default()
    }));
    app.driver.keys("ctrl-c");
    let dragged = clipboard(&mut app).unwrap_or_default();
    assert!(dragged.contains(&lines(1..=400)) && dragged.contains(&lines(1..=2900)));

    app.driver.keys("ctrl-shift-1");
    app.wait("another tab", |a| {
        let there = a.read(|r, cx| r.tab_ids(cx).len() == 2 && r.active_tab().is_some_and(|id| id.starts_with("t_")));
        there
            && a.screen()
                .is_some_and(|s| !s.trim().is_empty() && !s.contains("of the output"))
    });
    app.driver.keys("ctrl-tab");
    printed(&mut app, 3000);
    assert_whole(&three_clicks(&mut app, (3, 5)), &lines(1..=3000), "after another tab");
    restart(&mut app, &mut home);
    printed(&mut app, 3000);
    assert_whole(
        &three_clicks(&mut app, (3, 5)),
        &lines(1..=3000),
        "after a restart of the core",
    );
}

/// AC-TERM-34: the clicks may come while the command still runs: what it writes until it is copied belongs to it.
#[test]
fn ac_term_34_an_output_that_goes_on_is_copied_until_now() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let wait = if cfg!(windows) { "Read-Host" } else { "read -r" };
    let command = format!("{}; {wait}; {}", lines_command(60), lines_command(300));
    app.driver.type_text(&command).keys("enter");
    app.wait("the first part", |a| {
        a.screen()
            .is_some_and(|s| s.lines().any(|line| line.trim() == "line 60 of the output"))
    });
    for n in 1..=3 {
        click(&mut app, (3, 5), MouseButton::Left, n, Modifiers::default());
    }
    // From a hand elsewhere, as typing here would end the selection.
    let id = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("a tab");
    home.cli(&["terminal", "send", &id, "--force", "go on"], &[]);
    printed(&mut app, 300);
    app.driver.keys("ctrl-c");
    let got = clipboard(&mut app).unwrap_or_default();
    assert!(got.starts_with("line 1 of the output\n"), "{:.60}", got);
    assert!(got.ends_with(&lines(1..=300)), "{} lines", got.lines().count());
}

/// AC-PROTO-23: a window that fell behind a flood of output gets the history afterwards, so scrolling back and three
/// clicks reach all that the core has.
#[cfg(unix)]
#[test]
fn a_window_that_fell_behind_has_the_history_afterwards() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    // The window does nothing meanwhile: 1 MiB is sent, 4 more wait and are dropped, and only some 500 lines follow.
    app.driver
        .type_text("seq -f 'line %.0f of the output' 1 198800; echo > flood-is-over")
        .keys("enter");
    let over = home.root.join("fakehome/work/flood-is-over");
    let start = std::time::Instant::now();
    while !over.exists() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "the flood goes on"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    printed(&mut app, 198_800);
    let held = |a: &mut App| {
        a.read(|r, cx| {
            let view = r.active_tab().and_then(|id| r.terminal_view(id));
            view.and_then(|view| view.read(cx).scrollbar().ok())
                .map_or(0, |at| at.total)
        })
    };
    app.wait("the history", |a| held(a) > 5_000);
    let got = three_clicks(&mut app, (3, 5));
    let count = got.lines().count();
    assert!(count > 5_000, "{count}");
    assert_whole(&got, &lines(198_801 - count..=198_800), "after the flood");
}

/// A copy that another program kept from the clipboard is said, and never `Copied`.
#[test]
fn ac_term_35_a_copy_that_failed_is_said() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let view = app.read(|r, _| r.active_tab().and_then(|id| r.terminal_view(id)).expect("a view"));
    app.driver
        .cx
        .update(|cx| view.update(cx, |_, cx| cx.emit(TerminalEvent::Copied(false))));
    app.driver.cx.run_until_parked();
    app.driver.capture().assert_absent(COPIED);
    let said = app.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    assert_eq!(said.as_deref(), Some(zookeepr_app::vm::clipboard::NOT_COPIED));
}
