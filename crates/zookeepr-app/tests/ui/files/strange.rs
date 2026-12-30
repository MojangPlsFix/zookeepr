//! Files that nobody would write, or that somebody wrote to do harm: none of them ends the app or holds its window
//! (AC-FILES-49).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, Bounds, Context, IntoElement, Render, Styled as _, Window, canvas};
use zookeepr_app::ui::guard::{caught, fault, held, masked, work};
use zookeepr_app::vm::files::doc::Row;
use zookeepr_app::vm::files::state::Files;
use zookeepr_app::vm::files::state::shown::Look;
use zookeepr_app::vm::markdown::{self, Page};

use super::live::Repo;
use super::rendered::{look, open, shown, with, write};
use crate::conn::App;
use crate::harness::Backend;
use crate::harness::render::{Driver, new_context};

#[path = "../../../src/vm/markdown/tests/strange.rs"]
mod pages;

fn files<R>(app: &mut App, act: impl FnOnce(&mut Files) -> R) -> R {
    let hub = app.read(|r, _| r.files_hub().clone());
    app.driver
        .cx
        .update(|cx| hub.update(cx, |hub, cx| hub.act(cx, |files, _| act(files))))
}

/// The page stands in the place of what the file on the page says.
fn put(app: &mut App, page: Page) {
    files(app, |files| {
        let doc = files.file.blocks[0].doc.clone().expect("a file");
        files.drawn(&doc, Ok(Some(Arc::new(page))));
    });
}

fn why(app: &mut App) -> Option<String> {
    files(app, |files| files.undrawable().map(str::to_owned))
}

/// AC-FILES-49: pages out of pieces of Markdown and HTML, whole and broken, in the scripts that are written in other ways: each
/// is laid out and drawn from its beginning to its end, with everything selected and a letter looked for.
#[test]
fn strange_pages_are_drawn() {
    let mut repo = with(&[("a.md", "# A\n")]);
    open(&mut repo, "a.md");
    let app = &mut repo.app;
    for seed in 0..120 {
        let Ok(page) = markdown::read(&pages::page(seed), &|| false) else {
            continue;
        };
        put(app, page);
        files(app, |files| {
            files.shown.text.select_all();
            files.look_for("e");
        });
        app.driver.layout();
        files(app, |files| files.shown.text.scroll_to(f64::MAX));
        app.driver.layout();
        assert_eq!(why(app), None, "seed {seed}: {:?}", pages::page(seed));
    }
}

/// AC-FILES-49: where laying out or drawing fails all the same, the file is its code with a line that says so, and where that
/// fails too, that line; the app goes on and the next version of the file is drawn.
#[test]
fn a_page_that_breaks_the_painter_is_its_code() {
    let mut repo = with(&[("a.md", "| aa |\n|---|\n| bb |\n"), ("b.rs", "let a = 1;\n")]);
    open(&mut repo, "a.md");
    let page = |app: &mut App| files(app, |files| Page::clone(files.shown.text.page()));
    // A cell that is not in its row: what the reader once made of an HTML table.
    let mut broken = page(&mut repo.app);
    broken.blocks[1].cells[0] = 0..99;
    put(&mut repo.app, broken);
    repo.app.driver.layout();
    let shot = repo.app.driver.layout();
    assert_eq!(
        why(&mut repo.app).as_deref(),
        Some("Shown as code: it cannot be laid out")
    );
    assert!(shot.has_id("page.code") && shot.has_id("page.note:a.md:0"));
    write(&repo, &[("a.md", "# Mended\n")]);
    open(&mut repo, "b.rs");
    open(&mut repo, "a.md");
    repo.wait("the page", |a| shown(a).1 == Look::Text);
    assert!(repo.app.driver.layout().has_id("page.text.block:0"));

    // While it is painted: a row of a line that is not there.
    open(&mut repo, "b.rs");
    files(&mut repo.app, |files| files.file.blocks[0].rows = vec![Row::Line(99)]);
    repo.app.driver.layout();
    let shot = repo.app.driver.layout();
    assert!(shot.has_id("page.note:b.rs:0"), "a line in its place");
    open(&mut repo, "a.md");
    assert!(repo.app.driver.text_dump().has("Mended"));
}

/// AC-FILES-49: what reads a file on another thread fails the same way: the file is its code or a line that says so, nothing is
/// asked for ever, and the next look at it is whole.
#[test]
fn a_reader_that_breaks_leaves_the_code_or_a_line() {
    const DOT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><path d="M0 0H9V9"/></svg>"#;
    let mut repo = with(&[
        ("a.rs", "let a = 1;\n"),
        ("b.md", "# B\n```rust\nlet b = 1;\n```\n"),
        ("c.csv", "a,b\n1,2\n"),
        ("d.svg", DOT),
        ("e.png", ""),
        ("f.pdf", ""),
        ("z.txt", "z\n"),
    ]);
    image::RgbaImage::new(4, 4)
        .save(repo.dir.join("e.png"))
        .expect("a picture");
    std::fs::write(repo.dir.join("f.pdf"), super::papers::long(2)).expect("a PDF");
    let note = |name: &str| format!("page.note:{name}:0");
    for (what, name, broken, whole) in [
        ("answer", "a.rs", note("a.rs"), "page.code".to_owned()),
        ("colours", "a.rs", "page.code".to_owned(), "page.code".to_owned()),
        ("text", "b.md", note("b.md"), "page.text".to_owned()),
        ("inks", "b.md", "page.text".to_owned(), "page.text".to_owned()),
        ("table", "c.csv", note("c.csv"), "page.table".to_owned()),
        ("drawing", "d.svg", note("d.svg"), "page.picture".to_owned()),
        ("picture", "e.png", String::new(), "page.picture".to_owned()),
        ("pages", "f.pdf", note("f.pdf"), "page.sheets".to_owned()),
    ] {
        fault::set(Some(what));
        repo.app.driver.click(&format!("files.tree.row:{name}"));
        repo.wait(&format!("{name} without its {what}"), |a| {
            let says = match what {
                "picture" => a.driver.text_dump().has("This picture cannot be shown"),
                _ => a.driver.layout().has_id(&broken),
            };
            shown(a).0 == name && says && files(a, |files| files.at_rest())
        });
        fault::set(None);
        open(&mut repo, "z.txt");
        open(&mut repo, name);
        repo.wait(&format!("{name} with its {what}"), |a| {
            let shot = a.driver.layout();
            shot.has_id(&whole) && !shot.has_id(&note(name))
        });
        open(&mut repo, "z.txt");
    }
}

/// What draws within masks or changes an entity leaves both in order when it panics.
#[test]
fn a_panic_leaves_the_window_in_order() {
    struct Breaks(Rc<Cell<bool>>);
    impl Render for Breaks {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (sound, count) = (Rc::clone(&self.0), cx.new(|_| 7));
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    let before = window.content_mask();
                    let part = Bounds::new(bounds.origin, bounds.size / 2.0);
                    let drawn = caught(|| {
                        masked(bounds, window, |window| {
                            masked(part, window, |_| panic!("within two masks"))
                        });
                    });
                    let changed = caught(|| held(&count, cx, |_, _| panic!("with an entity in hand")));
                    let whole = window.content_mask().bounds == before.bounds && *count.read(cx) == 7;
                    sound.set(drawn.is_none() && changed.is_none() && whole);
                },
            )
            .size_full()
        }
    }
    let sound = Rc::new(Cell::new(false));
    let (mut cx, _) = new_context(Backend::selected());
    let view = Breaks(Rc::clone(&sound));
    Driver::open_view(&mut cx, (64.0, 64.0), Rc::default(), |_, cx| cx.new(|_| view));
    cx.run_until_parked();
    assert!(sound.get());
}

/// What a frame takes with `text` in the file `name` and `needle` looked for, at the beginning and at the right end.
fn costs(repo: &mut Repo, name: &str, text: &str, needle: &str) -> usize {
    write(repo, &[(name, text)]);
    open(repo, "z.txt");
    open(repo, name);
    files(&mut repo.app, |files| files.look_for(needle));
    repo.app.driver.layout();
    let mut most = 0;
    for left in [0.0, 1e6] {
        files(&mut repo.app, |files| files.file.scroll_left(left, 100.0));
        work::take();
        repo.app.driver.layout();
        most = most.max(work::take());
    }
    most
}

/// AC-FILES-49: the work of a frame is that of what is in sight, however much there is to be marked. Counted, not timed: the
/// first of these took 200 seconds for each frame.
#[test]
fn no_file_holds_the_window() {
    let mut repo = with(&[("a.md", "a\n"), ("a.js", "a\n"), ("z.txt", "z\n")]);
    let row = |cell: &str| format!("| a |\n|---|\n| {cell} |\n");
    for (what, name, text) in [
        ("code in a cell", "a.md", row(&"`e` ".repeat(1_900))),
        (
            "keys in cells of many lines",
            "a.md",
            row(&"<kbd>e</kbd><br>".repeat(900)),
        ),
        ("code in a paragraph", "a.md", "`e` ".repeat(20_000)),
        (
            "a long line of code in a text",
            "a.md",
            format!("```\n{}\n```\n", "e".repeat(1_000_000)),
        ),
        (
            "a diagram without end",
            "a.md",
            format!("```mermaid\n{}```\n", "x\n".repeat(900_000)),
        ),
        ("a long line", "a.js", "e".repeat(1_500_000)),
        (
            "many long lines",
            "a.js",
            format!("{}\n", "e".repeat(5_000)).repeat(200),
        ),
    ] {
        let cost = costs(&mut repo, name, &text, "e");
        assert!(cost < 250_000, "{what}: {cost}");
    }
}

/// AC-FILES-49: an SVG of which the core sends the beginning alone is too large, not broken.
#[test]
fn an_svg_that_is_cut_says_that_it_is_too_large() {
    let text = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><!--{}--></svg>",
        "x".repeat(2_200_000)
    );
    let mut repo = with(&[("a.svg", &text)]);
    open(&mut repo, "a.svg");
    repo.wait("why", |a| why(a).is_some());
    assert_eq!(why(&mut repo.app).as_deref(), Some("Shown as code: it is too large"));
    assert_eq!(look(&mut repo), Look::Code);
}

/// A file that is empty, binary or gone has its line, as code has.
#[test]
fn a_file_without_text_says_so() {
    let mut repo = with(&[("a.md", "# A\n"), ("b.csv", ""), ("c.svg", ""), ("d.md", "a\0b")]);
    for (name, line) in [
        ("b.csv", "Empty file"),
        ("c.svg", "Empty file"),
        ("d.md", "Binary file, 3 bytes"),
    ] {
        open(&mut repo, name);
        assert!(repo.app.driver.text_dump().has(line), "{name}");
    }
    open(&mut repo, "a.md");
    assert!(repo.app.driver.layout().has_id("page.text"));
    std::fs::remove_file(repo.dir.join("a.md")).expect("removed");
    repo.app.driver.click("files.tree.row:a.md");
    repo.wait("the line", |a| a.driver.layout().has_id("page.note:a.md:0"));
    assert!(!repo.app.driver.layout().has_id("page.text"));
}
