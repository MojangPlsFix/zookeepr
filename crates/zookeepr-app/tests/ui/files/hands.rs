//! What a hand does to the files: a pointer that travels to a button over code and rows, a press and its release between two
//! frames, and a user who goes on typing while the page is taken away. AC-FILES-33 to 36.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point, px};
use zookeepr_app::editor_plan::{Here, Start, find};
use zookeepr_app::ui::file_manager::{self, Desktop};
use zookeepr_app::vm::remove::HostOs;

use super::live::Repo;
use crate::conn::{App, Home};
use crate::harness::render::Driver;
use crate::menus;

/// The pointer goes from `from` to the middle of `id`, a frame every few px, and presses there. What a button needs to be
/// there has to stay while the pointer is on its way and on it.
fn walk(d: &mut Driver, from: (f32, f32), id: &str) {
    let to = {
        crate::splitter::move_to(d, from, false);
        let shot = d.layout();
        assert!(shot.has_id(id), "no {id} with the pointer at {from:?}");
        shot.bounds_of(id).center()
    };
    let far = (to.0 - from.0).hypot(to.1 - from.1);
    let steps = (far / 6.0).ceil().max(1.0) as u32;
    for step in 1..=steps {
        let part = step as f32 / steps as f32;
        let at = (from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
        crate::splitter::move_to(d, at, false);
        d.layout();
    }
    let shot = d.layout();
    assert!(shot.has_id(id), "{id} went away under the pointer");
    crate::splitter::press(d, to);
    d.layout();
    crate::splitter::release(d, to);
}

fn open(repo: &mut Repo) {
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
}

/// The middle of the row `down` lines below the header of a.txt, `x` px into the code view.
fn line(repo: &mut Repo, down: f32, x: f32) -> (f32, f32) {
    let shot = repo.app.driver.layout();
    let header = shot.bounds_of("page.file:unstaged/a.txt");
    let height = repo.app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        files.view().expect("the changes").metrics().line
    });
    (header.x + x, header.bottom() + (down + 0.5) * height)
}

fn text_of(a: &mut App) -> Option<String> {
    a.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        files.comments.open().map(|open| open.text.clone())
    })
}

fn notes(a: &mut App) -> Vec<(String, zookeepr_proto::notes::NoteState)> {
    a.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        let of = files.comments.notes().iter();
        of.map(|placed| (placed.note.text.clone(), placed.note.state)).collect()
    })
}

/// AC-FILES-33: each button that comes with the pointer stays until it is pressed, whichever way the pointer comes.
#[test]
fn every_button_that_shows_under_the_pointer_can_be_pressed() {
    let mut repo = Repo::start(true);
    repo.changes();
    open(&mut repo);

    // Line 5 is changed, after four others: from its code to the button at its end.
    let code = line(&mut repo, 5.0, 200.0);
    crate::splitter::move_to(&mut repo.app.driver, code, false);
    let shot = repo.app.driver.layout();
    let button = shot.ids_matching("page.change:")[0].id.clone();
    walk(&mut repo.app.driver, code, &button);
    repo.wait("the staged change", |a| {
        a.driver.layout().has_id("changes.row:staged/a.txt")
    });

    // The rows of the list: out again, then the menu.
    let row = |repo: &mut Repo, id: &str| {
        let row = repo.app.driver.layout().bounds_of(id);
        (row.x + 20.0, row.center().1)
    };
    let from = row(&mut repo, "changes.row:staged/a.txt");
    walk(&mut repo.app.driver, from, "changes.row:staged/a.txt.unstage");
    repo.wait("nothing staged", |a| {
        !a.driver.layout().has_id("changes.row:staged/a.txt")
    });
    let from = row(&mut repo, "changes.row:unstaged/a.txt");
    walk(&mut repo.app.driver, from, "changes.row:unstaged/a.txt.more");
    assert!(repo.app.read(|r, _| r.menu().is_some()), "the menu of the file");
    repo.app.driver.keys("escape");
    open(&mut repo);

    // The `+` of a comment, from the code beside it.
    let code = line(&mut repo, 2.0, 200.0);
    let numbers = line(&mut repo, 2.0, 20.0);
    crate::splitter::move_to(&mut repo.app.driver, code, false);
    walk(&mut repo.app.driver, numbers, "page.comment_add");
    assert_eq!(text_of(&mut repo.app).as_deref(), Some(""));
    repo.app.driver.type_text("mine").keys("enter");
    repo.wait("the comment", |a| notes(a).len() == 1);
    let id = repo.app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        format!("page.comment:{}", files.comments.notes()[0].note.id)
    });

    // Its own buttons.
    let shot = repo.app.driver.layout();
    let from = (shot.bounds_of(&id).x + 200.0, shot.bounds_of(&id).center().1);
    walk(&mut repo.app.driver, from, &format!("{id}.edit"));
    assert_eq!(text_of(&mut repo.app).as_deref(), Some("mine"));
    repo.app.driver.keys("escape");
    walk(&mut repo.app.driver, from, &format!("{id}.remove"));
    repo.wait("no comment", |a| notes(a).is_empty());

    // Out of the window nothing is pointed at any more.
    crate::splitter::move_to(&mut repo.app.driver, code, false);
    repo.app.driver.hover("changes.row:unstaged/a.txt");
    assert!(repo.app.driver.layout().ids_matching("page.change:").is_empty());
}

/// AC-FILES-34: a tap, whose press and release come before the next frame, on a number opens the box; a press on the box
/// brings the keyboard back to it, and so does the way back to the page.
#[test]
fn a_box_opens_by_a_tap_and_gets_the_keyboard_back() {
    let mut repo = Repo::start(true);
    repo.changes();
    open(&mut repo);
    let (x, y) = line(&mut repo, 2.0, 20.0);
    crate::splitter::move_to(&mut repo.app.driver, (x, y), false);
    repo.app.driver.layout();
    let position = point(px(x), px(y));
    let (button, modifiers, click_count) = (MouseButton::Left, Modifiers::default(), 1);
    let down = MouseDownEvent {
        button,
        position,
        modifiers,
        click_count,
        ..Default::default()
    };
    let up = MouseUpEvent {
        button,
        position,
        modifiers,
        click_count,
    };
    let d = &mut repo.app.driver;
    let tapped = d.cx.update_window(d.window, |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    });
    tapped.expect("window open");
    d.cx.run_until_parked();
    assert_eq!(text_of(&mut repo.app).as_deref(), Some(""), "a box");
    repo.app.driver.type_text("one");

    // Into the code and back into the text.
    let code = line(&mut repo, 9.0, 200.0);
    repo.app.driver.click_at(code);
    let shot = repo.app.driver.layout();
    let boxes = shot.ids_matching("page.comment:box");
    let whole = boxes
        .iter()
        .map(|b| (b.id.clone(), b.bounds))
        .find(|(id, _)| !id.contains(".save") && !id.contains(".discard"));
    let bounds = whole.expect("the box").1;
    repo.app.driver.click_at((bounds.x + 200.0, bounds.bottom() - 12.0));
    repo.app.driver.type_text(" n+two");
    assert_eq!(text_of(&mut repo.app).as_deref(), Some("one n+two"));

    // To the terminal and back.
    repo.app.driver.click("files.side.files").click("files.side.changes");
    let code = line(&mut repo, 9.0, 200.0);
    repo.app.driver.click_at(code);
    repo.app.driver.keys("escape").click("tabs.page").type_text(" three");
    assert_eq!(text_of(&mut repo.app).as_deref(), Some("one n+two three"));
}

/// AC-FILES-35: what is typed into a comment never reaches a terminal: not when the core connects again, which leaves the
/// page as it is, nor when the worktree goes and another one's terminal is in front.
#[test]
fn what_is_typed_into_a_comment_reaches_no_terminal() {
    let mut repo = Repo::start(true);
    let other = repo.dir.with_file_name("other");
    std::fs::create_dir_all(&other).expect("a second folder");
    let (dir, other) = (repo.dir.clone(), other.to_str().expect("UTF-8").to_owned());
    repo.home.cli(&["project", "add", "--folder", &other], &[]);
    let dir = dir.to_str().expect("UTF-8");
    let new = |repo: &mut Repo, args: &[&str]| {
        let args: Vec<&str> = ["terminal", "new"].iter().chain(args).copied().collect();
        repo.app.cli(&repo.home, &args)["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let active = |a: &mut App| a.read(|r, _| r.active_tab().map(str::to_owned));
    let far = new(&mut repo, &["--focus", "--cwd", &other]);
    repo.app.wait("the other folder's shell", |a| {
        active(a).as_deref() == Some(far.as_str())
    });
    let near = new(&mut repo, &["--focus", "--cwd", dir]);
    repo.app
        .wait("the shell", |a| active(a).as_deref() == Some(near.as_str()));
    repo.wait("git", |a| a.read(|r, cx| r.files_hub().read(cx).files().git()));
    repo.app.driver.click("files.side.changes");
    repo.wait("the list", |a| a.driver.layout().has_id("changes.row:unstaged/a.txt"));
    open(&mut repo);
    repo.app.driver.keys("c").type_text("echo half");

    let first = repo.app.read(|r, _| r.core_pid()).expect("a core");
    repo.home.restart_core();
    let mut typed = String::from("echo half");
    repo.app.wait("the new core", |a| {
        a.driver.type_text("x");
        typed.push('x');
        a.read(|r, _| r.core_pid()).is_some_and(|pid| pid != first)
    });
    repo.home.pids.extend(repo.app.read(|r, _| r.core_pid()));
    // The first lists come without a status.
    repo.app.wait("the lists", |a| {
        a.driver.type_text("y");
        typed.push('y');
        a.read(|r, cx| r.files_hub().read(cx).files().at_rest() && r.terminals().len() == 2)
    });
    assert!(repo.app.read(|r, _| r.files_page_shown()), "the page stays");
    assert_eq!(text_of(&mut repo.app), Some(typed));

    // The project goes: the page with it, and the other terminal is in front.
    let project = repo.home.cli(&["project", "list"], &[]);
    let project = project
        .as_array()
        .expect("projects")
        .iter()
        .find(|p| p["root"] == dir)
        .expect("the project");
    let project = project["id"].as_str().expect("an id").to_owned();
    repo.home.cli(&["project", "remove", &project, "--force"], &[]);
    repo.app.wait("the other shell in front", |a| {
        active(a).as_deref() == Some(far.as_str()) && a.read(|r, _| !r.files_page_shown())
    });
    repo.app
        .driver
        .type_text("echo stray-$((40+2))")
        .keys("enter")
        .type_text("more")
        .keys("enter");
    // Once he stopped for a moment it is a terminal as any.
    repo.app.driver.advance(std::time::Duration::from_secs(2));
    repo.app.driver.type_text("echo mine-$((40+3))").keys("enter");
    repo.app.wait("what he typed for it", |a| {
        a.screen().is_some_and(|s| s.contains("mine-43"))
    });
    let read = |repo: &Repo, id: &str| repo.home.cli(&["terminal", "read", id], &[]).to_string();
    let shown = read(&repo, &far);
    assert!(!shown.contains("stray") && !shown.contains("more"), "{shown}");
}

/// AC-FILES-36: the shortcut of the sidebar says why nothing opens in a window without room for it.
#[test]
fn a_window_too_narrow_for_the_sidebar_says_so() {
    let mut home = Home::new();
    let settings = zookeepr_proto::msg::Settings::default();
    let mut app = App::open_in(
        vec![home.spec()],
        None,
        settings,
        crate::harness::Backend::selected(),
        (700.0, 600.0),
    );
    app.connected(&mut home);
    let dir = home.add_project();
    app.wait("the worktree", |a| a.read(crate::conn::has_worktree));
    assert!(dir.exists());
    app.driver.keys("ctrl-shift-g");
    let told = app.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    assert_eq!(told.as_deref(), Some("This window is too narrow for the sidebar."));
    crate::narrow::resize_to(&mut app.driver, (1280.0, 800.0));
    assert!(app.read(|r, _| r.notice().is_none()), "no longer true");
}

/// AC-FILES-37: a picture is not decoded again while its file is the same; a name that turns the text around it is shown
/// harmless in what is said of it too.
#[test]
fn what_an_agent_leaves_does_no_harm() {
    let mut repo = Repo::start(true);
    let png = |shade: u8| image::RgbaImage::from_pixel(9, 9, image::Rgba([shade, 0, 0, 255]));
    png(1).save(repo.dir.join("p.png")).expect("a picture");
    let name = "txt.\u{202e}exe.exe";
    std::fs::write(repo.dir.join(name), "MZ").expect("a program");
    repo.refresh();
    repo.app.driver.click("files.side.files");
    repo.wait("the files", |a| a.driver.layout().has_id("files.tree.row:p.png"));
    repo.app.driver.click("files.tree.row:p.png");
    let shown = |a: &mut App| a.read(|r, cx| r.files_hub().read(cx).picture().flatten().map(|p| p.id));
    repo.wait("the picture", |a| shown(a).is_some());
    let first = shown(&mut repo.app);
    let read = |a: &mut App| a.read(|r, cx| r.files_hub().read(cx).files().picture().map(|p| p.as_ptr() as usize));
    let bytes = read(&mut repo.app);
    repo.refresh();
    repo.wait("the file read again", |a| read(a) != bytes);
    assert_eq!(shown(&mut repo.app), first);
    png(2).save(repo.dir.join("p.png")).expect("another picture");
    repo.refresh();
    repo.wait("the other picture", |a| shown(a).is_some_and(|now| Some(now) != first));

    repo.app.driver.click(&format!("files.tree.row:{name}"));
    repo.wait("the program's page", |a| a.driver.layout().has_id("page.more"));
    repo.app.driver.click("page.more").click("menu.row:file.open_editor");
    let told = repo.app.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    let told = told.expect("a refusal");
    assert!(told.contains("is a program") && !told.contains('\u{202e}'), "{told:?}");
}

/// AC-FILES-38: the menu names the editor, which opens the file at the line that stood under the pointer when the menu
/// opened, else at the top; a picture goes to its own program.
#[test]
fn ac_files_38_a_file_opens_in_the_editor_at_its_line() {
    let mut repo = Repo::start(true);
    std::fs::write(repo.dir.join("p.png"), "no picture").expect("a file");
    let opened: Rc<RefCell<Vec<Start>>> = Rc::default();
    let record = opened.clone();
    let desktop = Desktop {
        open: Box::new(move |start| {
            record.borrow_mut().push(start.clone());
            Ok(())
        }),
        find: Arc::new(|setting| {
            let program = if cfg!(windows) { r"C:\x\Code.exe" } else { "/x/code" };
            let here = Here {
                host: HostOs::from_os(std::env::consts::OS),
                var: &|_| None,
                runs: &|path| path == program,
            };
            assert_eq!(setting, "");
            find(program, &here)
        }),
    };
    repo.app.driver.cx.update(|cx| file_manager::install(cx, desktop));
    repo.changes();
    open(&mut repo);
    // The app looks for the editor as it starts, which was before this one was there, and with every menu.
    repo.app.driver.hover("changes.row:unstaged/a.txt");
    repo.app.driver.click("changes.row:unstaged/a.txt.more").keys("escape");
    let start = |repo: &mut Repo, title: &str| {
        let want = opened.borrow().len() + 1;
        let titles = menus::titles(&mut repo.app.driver);
        assert!(titles.iter().any(|row| row == title), "{titles:?}");
        menus::choose(&mut repo.app.driver, "file.open_editor");
        repo.wait("the program", |_| opened.borrow().len() == want);
        opened.borrow().last().cloned().expect("one")
    };
    let path = repo.dir.join("a.txt").to_str().expect("UTF-8").to_owned();
    let at = |line: u32| ["-g".to_owned(), format!("{path}:{line}")];

    // The rows are a gap, then the lines 2 to 4, then the old line 5 and the new one.
    let on = line(&mut repo, 3.5, 200.0);
    crate::splitter::move_to(&mut repo.app.driver, on, false);
    let under = repo.app.read(|r, cx| r.files_line("a.txt", cx)).expect("a line");
    assert!(under > 1, "{under}");
    repo.app.driver.keys("ctrl-shift-p");
    let menu = (on.0, on.1 + 40.0);
    crate::splitter::move_to(&mut repo.app.driver, menu, false);
    repo.app.driver.type_text("Open in VS Code").keys("enter");
    repo.wait("the program", |_| opened.borrow().len() == 1);
    assert_eq!(opened.borrow()[0].args, at(under));

    repo.app.driver.hover("changes.row:unstaged/a.txt");
    repo.app.driver.click("changes.row:unstaged/a.txt.more");
    let top = start(&mut repo, "Open in VS Code");
    assert_eq!(
        top.args,
        at(repo.app.read(|r, cx| r.files_line("a.txt", cx)).expect("a line"))
    );
    assert!(top.args[1] != at(under)[1], "{top:?}");

    repo.app.driver.click("files.side.files");
    repo.wait("the files", |a| a.driver.layout().has_id("files.tree.row:p.png"));
    repo.app.driver.click("files.tree.row:p.png");
    repo.wait("the page", |a| a.driver.layout().has_id("page.more"));
    repo.app.driver.click("page.more");
    let own = start(&mut repo, "Open in editor");
    assert!(own.program != top.program && own.args.len() == 1, "{own:?}");

    // Without that program it is not the file that is missing.
    let missing = Desktop {
        open: Box::new(|_| Err(std::io::ErrorKind::NotFound.into())),
        find: Arc::new(|_| Ok(None)),
    };
    repo.app.driver.cx.update(|cx| file_manager::install(cx, missing));
    repo.app.driver.click("page.more").click("menu.row:file.open_editor");
    repo.wait("why not", |a| {
        a.read(|r, _| {
            r.notice()
                .is_some_and(|told| told.text.ends_with("is not installed on this computer."))
        })
    });
}

/// AC-FILES-39: a double click on the button of a change is one stage, and no complaint.
#[test]
fn a_double_click_stages_once() {
    let mut repo = Repo::start(true);
    repo.changes();
    open(&mut repo);
    let code = line(&mut repo, 5.0, 200.0);
    crate::splitter::move_to(&mut repo.app.driver, code, false);
    let shot = repo.app.driver.layout();
    let button = shot.bounds_of(&shot.ids_matching("page.change:")[0].id).center();
    for _ in 0..2 {
        crate::splitter::press(&mut repo.app.driver, button);
        crate::splitter::release(&mut repo.app.driver, button);
    }
    repo.wait("the staged change", |a| {
        a.driver.layout().has_id("changes.row:staged/a.txt")
    });
    assert!(repo.app.read(|r, _| r.notice().is_none()));
}

/// AC-FILES-39: a second press on the same place, where another row stands by then, was meant for the first.
#[test]
fn a_second_press_does_not_take_the_row_that_moved_there() {
    let mut repo = Repo::start(true);
    repo.changes();
    repo.app.driver.hover("changes.row:unstaged/a.txt");
    let shot = repo.app.driver.layout();
    // Where the button of a file and that of a heading, which has no `⋯` behind it, both are.
    let plus = shot.bounds_of("changes.row:unstaged/a.txt.stage");
    let plus = (plus.right() - 2.0, plus.center().1);
    let press = |repo: &mut Repo| {
        crate::splitter::move_to(&mut repo.app.driver, plus, false);
        repo.app.driver.layout();
        crate::splitter::press(&mut repo.app.driver, plus);
        crate::splitter::release(&mut repo.app.driver, plus);
        repo.wait("git", |_| true);
    };
    let staged = |a: &mut App, file: &str| a.driver.layout().has_id(&format!("changes.row:staged/{file}"));
    press(&mut repo);
    repo.wait("the staged file", |a| staged(a, "a.txt"));
    // The heading of what is not staged has come under the pointer, with the button that stages all of it.
    press(&mut repo);
    // The core answers in order: a stage asked for before is in the list that another file brings.
    std::fs::write(repo.dir.join("new.txt"), "new").expect("a file");
    repo.refresh();
    repo.wait("the new file", |a| {
        a.driver.layout().has_id("changes.row:unstaged/new.txt") || staged(a, "new.txt")
    });
    assert!(!staged(&mut repo.app, "src/b.txt"), "too soon to be meant for it");
    repo.app.driver.advance(std::time::Duration::from_millis(600));
    press(&mut repo);
    repo.wait("its own press", |a| staged(a, "src/b.txt"));
}

/// A tooltip with a path that is wider than the window goes on in the next line.
#[test]
fn the_tooltip_of_a_long_path_stays_in_the_window() {
    let name = format!("{}.txt", "m".repeat(200));
    let (mut app, _home) = super::live::reading(&name, "text", crate::harness::Backend::NoGpu);
    crate::splitter::move_to(&mut app.driver, (400.0, 700.0), false);
    app.driver.hover(&format!("files.tree.row:{name}"));
    app.driver.advance(std::time::Duration::from_millis(600));
    let shot = app.driver.layout();
    shot.assert_inside("tooltip", "window");
    let tip = shot.bounds_of("tooltip");
    assert!(tip.w > 1000.0 && tip.h > 40.0, "{tip:?}");
}
