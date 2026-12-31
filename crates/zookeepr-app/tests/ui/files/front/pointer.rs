//! What he chooses with the pointer is his doing like what he chooses with a key, also where it lies over the window: a
//! menu, a step, a dialog.

use gpui::{ExternalPaths, FileDropEvent, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};

use super::walk::asks;
use super::*;

/// Presses that the elements under a menu never hear.
#[test]
fn a_row_he_clicks_comes_over_what_he_wrote() {
    let (mut repo, tabs) = tabs();
    let opened = |repo: &mut Repo| repo.app.read(|r, _| r.palette().is_some());
    repo.app.driver.keys("ctrl-shift-s").type_text("wo");
    repo.app.driver.right_click(&format!("panel.tree.row:{}", tabs.project));
    menus::choose(&mut repo.app.driver, "worktree.create");
    assert!(opened(&mut repo), "the step of the menu's row");

    again(&mut repo, &tabs);
    run(&mut repo, "settings.open");
    repo.app.driver.keys("ctrl-shift-o").type_text("beside");
    let row = repo.app.read(|r, cx| {
        let step = r.palette()?.read(cx).palette();
        Some(step.selected()?.id.to_string())
    });
    repo.app.driver.click(&format!("palette.row:{}", row.expect("a row")));
    // At once: his own doing is heard.
    repo.app.driver.type_text("z");
    assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.there));
    assert!(repo.app.read(|r, _| r.settings().is_none()));
    repo.app
        .wait("his letter", |a| a.screen().is_some_and(|s| s.contains('z')));
}

/// A click with Ctrl on the terminal's line `name`, `below` rows further down than its text says: a line before it that takes
/// two rows is one there.
fn ctrl_click(app: &mut App, name: &str, below: usize) {
    let screen = app.screen().expect("a screen");
    let row = screen.lines().position(|line| line.trim() == name).expect("the name");
    let row = u16::try_from(row + below).expect("a row");
    let (button, modifiers, click_count) = (MouseButton::Left, Modifiers::control(), 1);
    app.driver.cell_hover(5, row, modifiers);
    let position = app.driver.cell_at(5, row);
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

/// What only the pointer does, over a filter and a find line he has written in: the files he drops, the file he opens by its
/// name in the terminal, and the second click on a row.
#[test]
fn what_only_the_pointer_does_happens_over_what_he_wrote() {
    let (mut repo, tabs) = tabs();
    repo.app.driver.keys("enter").type_text("echo src/b.txt").keys("enter");
    runs(&mut repo, "src/b.txt");
    for keys in ["ctrl-shift-s", "ctrl-shift-f"] {
        // No Escape between two rounds: the terminal has the keyboard by then, and a shell can take it as one for itself (bash
        // lists its commands after two of them, and what is dropped next answers its question).
        let writes = |repo: &mut Repo| {
            repo.app.driver.keys(keys).type_text("b");
            assert!(!crate::pal::terminal_focused(&mut repo.app.driver), "{keys}");
        };
        writes(&mut repo);
        // As a file manager's drag.
        let position = repo.app.driver.cell_at(20, 8);
        let paths = ExternalPaths([repo.dir.join("a.txt")].into_iter().collect());
        repo.app
            .driver
            .dispatch(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }));
        repo.app
            .driver
            .dispatch(PlatformInput::FileDrop(FileDropEvent::Pending { position }));
        repo.app
            .driver
            .dispatch(PlatformInput::FileDrop(FileDropEvent::Submit { position }));
        repo.app.wait("the path of the file he dropped", |a| {
            a.screen().is_some_and(|s| s.contains("a.txt"))
        });
        for _ in 0..160 {
            repo.app.driver.keys("backspace");
        }

        writes(&mut repo);
        // The core looks whether there is such a file while the pointer is on its name.
        repo.wait("the file he opens by its name", |a| {
            (0..4).any(|below| {
                ctrl_click(a, "src/b.txt", below);
                front(a)
            })
        });
        repo.app.driver.click(&format!("tabs.tab:{}", tabs.here));
        assert!(!front(&mut repo.app));

        writes(&mut repo);
        repo.app.driver.double_click("files.tree.row:a.txt");
        repo.wait("the file he clicked twice", front);
        repo.app.driver.click(&format!("tabs.tab:{}", tabs.here));
    }
}

/// What he pastes into a field or takes out of it is written like what he types; and nothing says that a question waits once
/// nobody asks it any more.
#[test]
fn what_he_pastes_is_written() {
    let (mut repo, _tabs) = tabs();
    let copied = gpui::ClipboardItem::new_string("wo".to_owned());
    repo.app.driver.cx.update(|cx| cx.write_to_clipboard(copied));
    let told = |repo: &mut Repo| notice(&mut repo.app).is_some_and(|told| told.starts_with("A question waits for you"));
    let asked = |repo: &mut Repo| repo.app.read(|r, cx| r.dialog(cx).is_some());
    for writes in ["ctrl-v", "ctrl-a ctrl-x", "ctrl-v backspace"] {
        repo.app.driver.keys("ctrl-shift-s").keys(writes);
        repo.app.driver.advance(Duration::from_secs(3));
        asks(&mut repo, true);
        assert!(!asked(&mut repo) && told(&mut repo), "{writes}");

        asks(&mut repo, false);
        assert!(!told(&mut repo), "{writes}: nobody asks");
        asks(&mut repo, true);
        assert!(!asked(&mut repo) && told(&mut repo), "{writes}: asked again");
        // The first may only empty the field.
        repo.app.driver.keys("escape");
        if !asked(&mut repo) {
            repo.app.driver.keys("escape");
        }
        assert!(asked(&mut repo) && !told(&mut repo), "{writes}: he left the field");
        asks(&mut repo, false);
        repo.app.driver.cx.update(|cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("wo".to_owned()));
        });
    }
}

/// AC-CONFIG-07: a click where the settings page is empty leaves it the keys.
#[test]
fn escape_closes_the_settings_after_a_click_on_an_empty_place() {
    let (mut repo, _tabs) = tabs();
    run(&mut repo, "settings.open");
    let page = repo.app.driver.bounds_now("settings.page");
    repo.app.driver.click_at((page.right() - 40.0, page.bottom() - 10.0));
    assert!(repo.app.read(|r, _| r.settings().is_some()));
    repo.app.driver.keys("escape");
    assert!(repo.app.read(|r, _| r.settings().is_none()));
    assert!(crate::pal::terminal_focused(&mut repo.app.driver));
}
