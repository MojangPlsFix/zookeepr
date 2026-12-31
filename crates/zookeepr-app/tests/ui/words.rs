//! A double click selects the word in every text field of the app, with the keyboard in it before or not: what is typed then
//! takes the word's place. The field that hides its text is in `ask.rs`.

use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point, px};
use zookeepr_app::vm::keymap::{Chord, Key, KeyLayout};

use crate::conn::{App, Home};
use crate::harness::{Backend, Scenario, fake_core, render::Driver};

fn open(id: &str) -> Driver {
    Scenario::new(id).backend(Backend::NoGpu).open()
}

/// Two words into the field `id`, whose text begins `inset` px behind its left edge, and the first one is replaced.
pub(crate) fn word(d: &mut Driver, id: &str, inset: f32) {
    for left in [false, true] {
        d.click(id).keys("ctrl-a").type_text("alpha beta");
        if left {
            d.keys("tab");
        }
        assert!(d.layout().has_id(id), "{id}: gone with the keyboard");
        let field = d.bounds_now(id);
        d.double_click_at((field.x + inset + 12.0, field.y + field.h.min(24.0) / 2.0));
        d.type_text("Z");
        let dump = d.text_dump();
        assert!(dump.has("Z beta"), "{id}, left before: {left}: {:?}", dump.strings());
    }
}

#[test]
fn in_the_panel_the_palette_and_the_terminal() {
    let mut d = open("c3-main");
    d.keys("ctrl-shift-s");
    word(&mut d, "panel.filter.input", 0.0);
    d.keys("ctrl-shift-f");
    word(&mut d, "term.find.input", 0.0);
    // Two scenes at once would wait for each other's cores.
    drop(d);
    let mut d = open("c3-main");
    for chord in ["ctrl-shift-p", "ctrl-shift-o"] {
        d.keys(chord);
        word(&mut d, "palette.query.input", 0.0);
        d.keys("escape");
    }
}

#[test]
fn in_the_edit_dialog() {
    word(&mut open("c3-edit-project"), "modal.name", 24.0);
    // What finds a sign is one word.
    for left in ["", "tab"] {
        let mut d = open("c3-edit-custom-icon");
        d.click("modal.glyph_search")
            .keys("ctrl-a")
            .type_text("rust")
            .keys(left);
        let field = d.bounds_now("modal.glyph_search");
        d.double_click_at((field.x + 30.0, field.center().1));
        d.type_text("zoom");
        let dump = d.text_dump();
        assert!(dump.has("zoom"), "{left}: {:?}", dump.strings());
    }
    // A colour is one word behind its `#`.
    for left in [false, true] {
        let mut d = open("c3-edit-custom-color");
        d.click(if left { "modal.name" } else { "modal.picker.hex" });
        let field = d.bounds_now("modal.picker.hex");
        d.double_click_at((field.x + 30.0, field.center().1));
        d.type_text("abc");
        let dump = d.text_dump();
        assert!(dump.has("#abc") || dump.has("abc"), "{left}: {:?}", dump.strings());
    }
}

#[test]
fn in_the_dialogs_of_a_server() {
    let mut app = crate::servers::App::start("# mine\n");
    app.d.click("rail.add");
    word(&mut app.d, "server.address", 0.0);
    word(&mut app.d, "server.name", 0.0);
    drop(app);
    let file = "[servers.bee]\ndestination = \"dev@bee\"\n";
    let mut app = crate::servers::App::start(file);
    app.d.right_click("rail.env:ssh:bee");
    app.d.click("menu.row:env.edit");
    word(&mut app.d, "modal.address", 0.0);
    word(&mut app.d, "modal.name", 0.0);
}

#[test]
fn on_the_settings_page() {
    let mut d = open("s-rail-settings");
    word(&mut d, "settings.search", 24.0);
    d.keys("ctrl-a backspace");
    for (title, kind) in [("Environment variables", "variables"), ("Programs", "programs")] {
        d.click(&format!("settings.category:{title}"));
        word(&mut d, &format!("{kind}.find"), 24.0);
        d.keys("escape").click(&format!("{kind}.add"));
        word(&mut d, "modal.name", if kind == "programs" { 24.0 } else { 0.0 });
        word(&mut d, "modal.second", if kind == "programs" { 0.0 } else { 8.0 });
        d.keys("escape");
    }
}

#[test]
fn in_the_files() {
    let mut repo = crate::files::live::Repo::start(true);
    let files = |repo: &mut crate::files::live::Repo| {
        repo.wait("the files", |a| a.driver.layout().has_id("files.find.input"));
    };
    files(&mut repo);
    word(&mut repo.app.driver, "files.find.input", 0.0);
    repo.app.driver.keys("escape");
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    repo.app.driver.keys("ctrl-shift-f");
    word(&mut repo.app.driver, "page.find.input", 0.0);
    repo.app.driver.keys("escape n c");
    let text = |a: &mut App| {
        a.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            files.comments.open().map(|open| open.text.clone())
        })
    };
    // Behind the numbers of the lines.
    let first = |repo: &mut crate::files::live::Repo| {
        let shot = repo.app.driver.layout();
        let at = shot.ids_matching("page.comment:box").first().expect("the box").bounds;
        (at.x + 80.0, at.center().1)
    };
    for left in [false, true] {
        repo.app.driver.keys("ctrl-a").type_text("alpha beta");
        if left {
            // The keyboard goes into the find line over the page.
            repo.app.driver.keys("ctrl-shift-f");
        }
        let at = first(&mut repo);
        repo.app.driver.double_click_at(at);
        repo.app.driver.type_text("Z");
        assert_eq!(text(&mut repo.app).as_deref(), Some("Z beta"), "left before: {left}");
    }
}

/// A press that moves a little is a drag to GPUI and no click; the next one, still fast, opens the row all the same.
#[test]
fn a_click_after_a_shaky_one_counts() {
    let place = crate::tree::row(&fake_core::real_id("base-c3", "w_login"));
    let rows = [(place.as_str(), "c3-main"), ("panel.pinned.row:", "s-pinned")];
    for (row, scene) in rows {
        let mut d = open(scene);
        let last = d.layout().ids_matching(row).last().map(|row| row.id.clone());
        let row = last.expect("a row");
        let seen = |d: &mut Driver| {
            let root = crate::tree::root_of(d);
            let tab = d.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned));
            (crate::pal::current(d), tab)
        };
        let before = seen(&mut d);
        let (x, y) = d.hold(&row);
        d.drag_to((x + 3.0, y)).release((x + 3.0, y));
        assert_eq!(seen(&mut d), before, "{row}: a drag");
        d.click_on_at((x + 3.0, y), 2);
        assert_ne!(seen(&mut d), before, "{row}");
    }
}

/// An input method takes a press for itself: the repeats that come after it are no strays of the last press that was heard.
#[test]
fn repeats_without_their_press_are_typed() {
    let mut d = open("c3-main");
    d.keys("ctrl-shift-s").type_text("alpha");
    let elsewhere = d.bounds_now("panel.filter.input");
    d.keys("ctrl-shift-f").type_text("beta").keys("backspace");
    d.dispatch(PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: point(px(elsewhere.right() - 4.0), px(elsewhere.center().1)),
        click_count: 1,
        ..Default::default()
    }));
    d.dispatch(PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
        position: point(px(elsewhere.right() - 4.0), px(elsewhere.center().1)),
        click_count: 1,
        ..Default::default()
    }));
    d.repeat_key("backspace", 2);
    assert!(d.text_dump().has("alp"), "{:?}", d.text_dump().strings());
}

/// A dead key's accent goes with the letter it is for.
#[test]
fn the_accent_of_a_dead_key_goes_with_its_letter() {
    use gpui::EntityInputHandler as _;
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let view = app
        .read(|r, _| r.active_tab().and_then(|id| r.terminal_view(id)))
        .expect("a terminal");
    let window = app.driver.window;
    let marked = |app: &mut App| {
        let marked = |v: &mut _, w: &mut gpui::Window, cx: &mut gpui::Context<_>| {
            zookeepr_app::ui::terminal_view::TerminalView::marked_text_range(v, w, cx)
        };
        let cx = &mut app.driver.cx;
        cx.update_window(window, |_, w, cx| view.update(cx, |v, cx| marked(v, w, cx)))
            .expect("the window")
    };
    let cx = &mut app.driver.cx;
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |v, cx| v.replace_and_mark_text_in_range(None, "´", None, w, cx));
    })
    .expect("the window");
    assert_eq!(marked(&mut app), Some(0..1));
    app.driver.type_text("é");
    assert_eq!(marked(&mut app), None);
}

/// A key that is held is one press: it does not answer the question it opened (AC-KEY-17).
#[test]
fn a_held_enter_answers_no_question_that_it_opened() {
    let mut d = open("c3-main");
    d.settle_cores();
    d.keys("ctrl-shift-p").type_text("stops terminals").keys("enter");
    // It asks once the core told what runs.
    d.settle_cores();
    assert!(d.layout().has_id("dialog.scrim"));
    d.repeat_key("enter", 5);
    assert!(d.layout().has_id("dialog.scrim"), "it stays open");
    // A press of its own answers it, once.
    d.keys("enter");
    assert!(!d.layout().has_id("dialog.scrim"));
}

/// AC-KEY-17: nor does it type into the terminal it opened, also when Ctrl and Shift are let go before it: on X11 it has
/// another name then.
#[test]
fn a_held_chord_types_nothing_into_its_new_terminal() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let root = app.root.clone();
    let layout = KeyLayout::new([('1', Chord::ctrl(Key::Char('!')))]);
    let cx = &mut app.driver.cx;
    cx.update(|cx| root.update(cx, |root, cx| root.set_key_layout(layout, cx)));
    let active = |app: &mut App| app.read(|r, _| r.active_tab().map(str::to_owned));
    let before = active(&mut app);
    app.driver.hold_key_on("ctrl-!", "1", 5);
    app.wait("the new tab", |a| active(a) != before);
    // It runs only when nothing stands before it.
    app.driver.type_text("echo done").keys("enter");
    app.wait("the shell", |a| {
        a.screen().is_some_and(|s| s.lines().any(|l| l.trim() == "done"))
    });
}
