//! Markdown files and SVGs on the page: rendered or as code, their links, their pictures and what a stranger's file can not do.

use std::cell::RefCell;
use std::rc::Rc;

use zookeepr_app::ui::files::hub::HubEvent;
use zookeepr_app::vm::files::goes::Goes;
use zookeepr_app::vm::files::state::shown::{Kind, Look};

use super::live::Repo;
use crate::conn::App;

const FLOW: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><path d="M4 20H76" stroke="black" stroke-width="4"/></svg>"#;

/// A folder with `files` and the sidebar open.
pub(super) fn with(files: &[(&str, &str)]) -> Repo {
    let mut repo = Repo::start(false);
    write(&repo, files);
    // A folder without git is looked at anew by its button.
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g");
    let first = format!("files.tree.row:{}", files[0].0.split('/').next().unwrap_or_default());
    repo.wait("the files", |a| a.driver.layout().has_id(&first));
    repo
}

pub(super) fn write(repo: &Repo, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = repo.dir.join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
        std::fs::write(path, text).expect("a file");
    }
}

pub(super) fn open(repo: &mut Repo, name: &str) {
    repo.app.driver.click(&format!("files.tree.row:{name}"));
    repo.wait(name, |a| shown(a).0 == name);
}

/// The file on the page and how it looks.
pub(super) fn shown(app: &mut App) -> (String, Look) {
    app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        let path = match files.page() {
            Some(zookeepr_app::vm::files::state::Page::File(path)) => path.clone(),
            _ => String::new(),
        };
        (path, files.look())
    })
}

pub(super) fn look(repo: &mut Repo) -> Look {
    shown(&mut repo.app).1
}

pub(super) fn as_code(repo: &mut Repo) -> Vec<Kind> {
    repo.app.read(|r, _| r.ui_state().files.code.clone())
}

/// The links pressed from now on.
fn follows(repo: &mut Repo) -> Rc<RefCell<Vec<Goes>>> {
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let into = Rc::clone(&pressed);
    let hub = repo.app.read(|r, _| r.files_hub().clone());
    repo.app.driver.cx.update(|cx| {
        cx.subscribe(&hub, move |_, event: &HubEvent, _| {
            if let HubEvent::Follow(goes) = event {
                into.borrow_mut().push(goes.clone());
            }
        })
        .detach();
    });
    pressed
}

/// AC-FILES-43: rendered at first; the button, the key and the palette turn it, for every file of its kind and no other.
#[test]
fn a_markdown_file_and_an_svg_open_rendered_and_turn_to_their_code() {
    let mut repo = with(&[
        ("one.md", "# One\n\ntext\n"),
        ("two.markdown", "# Two\n"),
        ("flow.svg", FLOW),
        ("plain.txt", "# no\n"),
    ]);
    open(&mut repo, "one.md");
    let shot = repo.app.driver.layout();
    assert!(shot.has_id("page.text.block:0") && !shot.has_id("page.code"));
    repo.app.driver.click("page.look");
    let shot = repo.app.driver.layout();
    assert!(shot.has_id("page.code") && !shot.has_id("page.text"));
    assert_eq!(as_code(&mut repo), [Kind::Markdown], "for the next start");

    open(&mut repo, "two.markdown");
    assert_eq!(look(&mut repo), Look::Code, "another of the kind");
    open(&mut repo, "flow.svg");
    assert_eq!(look(&mut repo), Look::Drawing, "of another kind");
    repo.app.driver.click("page.look");
    assert_eq!(
        (look(&mut repo), as_code(&mut repo)),
        (Look::Code, vec![Kind::Markdown, Kind::Svg])
    );

    // The key, and the palette by the name of what it does.
    repo.app.driver.keys("v");
    assert_eq!(
        (look(&mut repo), as_code(&mut repo)),
        (Look::Drawing, vec![Kind::Markdown])
    );
    open(&mut repo, "one.md");
    repo.app
        .driver
        .keys("ctrl-shift-p")
        .type_text("show rendered")
        .keys("enter");
    repo.wait("rendered", |a| shown(a).1 == Look::Text);
    assert!(as_code(&mut repo).is_empty());

    open(&mut repo, "plain.txt");
    assert!(!repo.app.driver.layout().has_id("page.look"), "it is its code alone");
}

/// AC-FILES-43: turning it keeps the place, both ways.
#[test]
fn what_he_reads_stays_when_the_page_turns() {
    let text: String = (0..200).map(|n| format!("## Part {n}\n\nwords\n\n")).collect();
    let mut repo = with(&[("long.md", &text)]);
    open(&mut repo, "long.md");
    repo.app.driver.keys("pagedown pagedown pagedown");
    let line = |repo: &mut Repo| {
        repo.app.driver.layout();
        repo.app.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            match files.look() {
                Look::Text => files.shown.text.line(),
                _ => files.file.top_line(),
            }
        })
    };
    let before = line(&mut repo);
    assert!(before > 40, "{before}");
    repo.app.driver.keys("v");
    assert_eq!((look(&mut repo), line(&mut repo)), (Look::Code, before));
    repo.app.driver.keys("v");
    repo.wait("rendered", |a| shown(a).1 == Look::Text);
    assert!(
        line(&mut repo).abs_diff(before) <= 2,
        "{} and {before}",
        line(&mut repo)
    );
}

/// AC-FILES-44: whatever names a line shows it, and the next file is rendered all the same.
#[test]
fn a_line_that_is_named_shows_the_code() {
    let mut repo = Repo::start(true);
    write(
        &repo,
        &[("a.md", "# A\n\nto [b](b.md:3)\n"), ("b.md", "# B\n\nthree\n")],
    );
    repo.refresh();
    repo.wait("the files", |a| a.driver.layout().has_id("files.tree.row:b.md"));
    open(&mut repo, "a.md");
    assert_eq!(look(&mut repo), Look::Text);
    // A comment.
    repo.app.driver.keys("c");
    repo.wait("the box", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().comments.open().is_some())
    });
    assert_eq!(look(&mut repo), Look::Code);
    let on = repo.app.read(|r, cx| {
        r.files_hub()
            .read(cx)
            .files()
            .comments
            .open()
            .map(|open| open.anchor.first)
    });
    assert_eq!(on, Some(1), "on the line he read");
    repo.app.driver.type_text("why").keys("enter");
    repo.wait("the comment", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().comments.notes().len() == 1)
    });
    // The next comment, from the rendered file.
    repo.app.driver.keys("v");
    repo.wait("rendered", |a| shown(a).1 == Look::Text);
    repo.app.driver.keys("n");
    assert_eq!(look(&mut repo), Look::Code);
    // A link, and an agent.
    repo.app.driver.keys("v");
    repo.wait("rendered", |a| shown(a).1 == Look::Text);
    repo.app.driver.click("page.text.link:0");
    repo.wait("b.md", |a| shown(a) == ("b.md".into(), Look::Code));
    open(&mut repo, "a.md");
    assert_eq!(look(&mut repo), Look::Text);
    assert!(as_code(&mut repo).is_empty(), "he chose nothing");
}

/// AC-FILES-45: a file and a heading open by a click, an address with Ctrl alone, anything else not at all.
#[test]
fn links_lead_where_they_say_and_nowhere_else() {
    let text = "[file](docs/b.md) [far](docs/b.md#end) [here](#end) [web](https://a.example/x) \
                [disk](file:///etc/passwd) [up](../../x) [run](javascript:x)\n\n";
    let long = "word\n\n".repeat(80);
    let mut repo = with(&[
        ("a.md", &format!("{text}{long}# End\n\n{long}")),
        ("docs/b.md", &format!("{long}# End\n\n{long}")),
    ]);
    open(&mut repo, "a.md");
    let pressed = follows(&mut repo);
    let web = "page.text.link:3";
    repo.app
        .driver
        .click(web)
        .click("page.text.link:4")
        .click("page.text.link:5")
        .click("page.text.link:6");
    assert_eq!(
        *pressed.borrow(),
        [],
        "without Ctrl no address, and never another scheme or a way out"
    );
    let top = |repo: &mut Repo| {
        repo.app.driver.layout();
        repo.app.read(|r, cx| {
            let text = &r.files_hub().read(cx).files().shown.text;
            let block = &text.page().blocks[text
                .page()
                .blocks
                .iter()
                .position(|b| b.line == text.line())
                .expect("a block")];
            block.text.to_string()
        })
    };
    repo.app.driver.click("page.text.link:2");
    assert_eq!(top(&mut repo), "End", "the heading is at the top");
    repo.app.driver.keys("home").click("page.text.link:0");
    repo.wait("b.md", |a| shown(a).0 == "docs/b.md");
    assert_eq!(top(&mut repo), "word");
    open(&mut repo, "a.md");
    repo.app.driver.keys("home").click("page.text.link:1");
    repo.wait("b.md", |a| shown(a).0 == "docs/b.md");
    assert_eq!(top(&mut repo), "End");
    assert_eq!(pressed.borrow().len(), 3);
}

/// AC-FILES-46: the pointer selects over blocks, Ctrl+A everything, and what is copied is plain.
#[test]
fn text_is_selected_and_copied_as_plain_text() {
    let mut repo = with(&[("a.md", "# Head\n\none **two**\n\n- `x y` z\n")]);
    open(&mut repo, "a.md");
    let copied = |repo: &mut Repo| {
        repo.app.driver.keys("ctrl-c");
        let item = repo.app.driver.cx.update(|cx| cx.read_from_clipboard());
        item.and_then(|item| item.text()).unwrap_or_default()
    };
    repo.app.driver.keys("ctrl-a");
    assert_eq!(copied(&mut repo), "Head\n\none two\n\n- x y z");
    let (from, to) = (
        repo.app.driver.bounds_now("page.text.block:1"),
        repo.app.driver.bounds_now("page.text.block:2"),
    );
    // From the left of the paragraph to the right of the item.
    let driver = &mut repo.app.driver;
    driver.click_still((from.x + 1.0, from.bottom() - 8.0));
    crate::splitter::press(driver, (from.x + 1.0, from.bottom() - 8.0));
    driver.drag_to((to.right() - 1.0, to.y + 30.0));
    driver.release((to.right() - 1.0, to.y + 30.0));
    let text = copied(&mut repo);
    assert!(text.starts_with("one two\n\n- x y"), "{text:?}");
}

/// AC-FILES-47: while an agent writes the file what he reads stays, and the new text is there.
#[test]
fn the_page_follows_a_file_that_is_written() {
    let part = |n: u32| format!("## Part {n}\n\nwords of {n}\n\n");
    let text: String = (0..60).map(part).collect();
    let mut repo = Repo::start(true);
    write(&repo, &[("a.md", &text)]);
    repo.refresh();
    repo.wait("the file", |a| a.driver.layout().has_id("files.tree.row:a.md"));
    open(&mut repo, "a.md");
    repo.app.driver.keys("pagedown pagedown");
    // The first heading in sight and where it is.
    let reads = |repo: &mut Repo| {
        let shot = repo.app.driver.layout();
        let page = repo
            .app
            .read(|r, cx| std::sync::Arc::clone(r.files_hub().read(cx).files().shown.text.page()));
        let blocks = shot.ids_matching("page.text.block:");
        let of = |id: &str| {
            page.blocks[id
                .rsplit(':')
                .next()
                .and_then(|at| at.parse::<usize>().ok())
                .expect("a block")]
            .text
            .to_string()
        };
        blocks
            .iter()
            .map(|b| (of(&b.id), b.bounds.y))
            .find(|(text, _)| text.starts_with("Part"))
            .expect("a heading")
    };
    let before = reads(&mut repo);
    write(&repo, &[("a.md", &format!("# New\n\nmore\n\n{text}## Last\n"))]);
    repo.refresh();
    repo.wait("the new text", |a| {
        a.read(|r, cx| {
            r.files_hub()
                .read(cx)
                .files()
                .shown
                .text
                .page()
                .anchor("last")
                .is_some()
        })
    });
    assert_eq!(reads(&mut repo), before);
}

/// AC-FILES-48: a picture beside the file is drawn, one in the web is a link; both ways nothing but the core is asked, and
/// for no file out of the folder.
#[test]
fn pictures_come_from_the_worktree_alone() {
    let mut repo = with(&[
        (
            "a.md",
            "![flow](img/flow.svg)\n\n![gone](img/gone.png)\n\n![web](https://a.example/x.png)\n\n![out](../out.svg)\n\n![link](img/link.svg)\n",
        ),
        ("img/flow.svg", FLOW),
    ]);
    std::fs::write(repo.dir.with_file_name("out.svg"), FLOW).expect("a file outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink("../../out.svg", repo.dir.join("img/link.svg")).expect("a link");
    repo.app.read(|r, cx| r.files_hub().read(cx).take_asked());
    open(&mut repo, "a.md");
    let picture = |a: &mut App| a.driver.layout().has_id("page.text.picture:flow");
    repo.wait("the picture", picture);
    let shot = repo.app.driver.layout();
    for name in ["gone", "web", "out", "link"] {
        assert!(!shot.has_id(&format!("page.text.picture:{name}")), "{name}");
    }
    // Black on nothing, it stands on its ground: 80 px and 16 on each side of it, from the left of the text.
    let (text, flow) = (
        shot.bounds_of("page.text.block:0"),
        shot.bounds_of("page.text.picture:flow"),
    );
    assert_eq!((flow.w, flow.h, flow.x - text.x), (80.0, 40.0, 16.0));
    // The file, and the three that may be in the folder.
    let asked = repo.app.read(|r, cx| r.files_hub().read(cx).take_asked());
    assert_eq!(
        asked.iter().filter(|method| **method == "files.read").count(),
        4,
        "{asked:?}"
    );
    assert!(shot.has_id("page.text.link:0"), "the one in the web");
}

/// AC-FILES-47: a picture that is written anew is drawn anew, though the text beside it is the same.
#[test]
fn a_picture_that_changes_is_drawn_anew() {
    let svg = |width: u32| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="40"/>"#);
    let mut repo = with(&[("a.md", "![x](x.svg)\n"), ("x.svg", &svg(80))]);
    open(&mut repo, "a.md");
    let wide = |a: &mut App| {
        let shot = a.driver.layout();
        shot.id("page.text.picture:x").map(|picture| picture.bounds.w)
    };
    repo.wait("the picture", |a| wide(a) == Some(80.0));
    write(&repo, &[("x.svg", &svg(120))]);
    open(&mut repo, "a.md");
    repo.wait("the new one", |a| wide(a) == Some(120.0));
    std::fs::remove_file(repo.dir.join("x.svg")).expect("removed");
    open(&mut repo, "a.md");
    repo.wait("its text", |a| wide(a).is_none());
}

/// AC-FILES-49: what cannot be drawn is shown as its code, with one line that says why, and the app goes on.
#[test]
fn a_file_that_cannot_be_drawn_shows_its_code_and_why() {
    let deep = ">".repeat(10_000);
    let svg = |inside: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{inside}</svg>"#);
    let mut repo = with(&[
        ("deep.md", &deep),
        ("broken.svg", "<svg"),
        ("good.svg", FLOW),
        ("nested.svg", &svg(&"<g>".repeat(5_000))),
    ]);
    let why = |a: &mut App| a.read(|r, cx| r.files_hub().read(cx).files().undrawable().map(str::to_owned));
    for name in ["deep.md", "broken.svg", "nested.svg"] {
        open(&mut repo, name);
        repo.wait("why", |a| why(a).is_some());
        assert_eq!(look(&mut repo), Look::Code, "{name}");
        let said = why(&mut repo.app).unwrap_or_default();
        assert!(said.starts_with("Shown as code: it"), "{said}");
        let shot = repo.app.driver.layout();
        assert!(
            shot.has_id(&format!("page.note:{name}:0")) && shot.has_id("page.code"),
            "{name}"
        );
        // Turning it does nothing.
        repo.app.driver.keys("v").click("page.look");
        assert!(look(&mut repo) == Look::Code && as_code(&mut repo).is_empty(), "{name}");
    }
    // Mended, it is drawn.
    write(&repo, &[("broken.svg", FLOW)]);
    open(&mut repo, "good.svg");
    repo.wait("the drawing", |a| a.driver.layout().has_id("page.picture"));
    open(&mut repo, "broken.svg");
    repo.wait("the drawing", |a| {
        shown(a).1 == Look::Drawing && a.driver.layout().has_id("page.picture")
    });
}

/// AC-FILES-49: another file is drawn although the one before it was not done, and an SVG is read once.
#[test]
fn a_file_opened_while_another_is_drawn_is_drawn_too() {
    let mut repo = with(&[("a.svg", "<svg"), ("b.svg", FLOW), ("c.md", "# C\n")]);
    for _ in 0..3 {
        repo.app.driver.click("files.tree.row:a.svg");
        repo.app.driver.click("files.tree.row:b.svg");
        repo.wait("b.svg", |a| {
            shown(a).0 == "b.svg" && a.driver.layout().has_id("page.picture")
        });
        repo.app.driver.click("files.tree.row:a.svg");
        repo.app.driver.click("files.tree.row:c.md");
        repo.wait("c.md", |a| {
            shown(a) == ("c.md".into(), Look::Text) && a.driver.layout().has_id("page.text.block:0")
        });
    }
    repo.app.read(|r, cx| r.files_hub().read(cx).take_asked());
    open(&mut repo, "b.svg");
    repo.wait("the drawing", |a| a.driver.layout().has_id("page.picture"));
    let asked = repo.app.read(|r, cx| r.files_hub().read(cx).take_asked());
    assert_eq!(
        asked.iter().filter(|method| **method == "files.read").count(),
        1,
        "{asked:?}"
    );
}

/// AC-FILES-50: an SVG has its own size and no more, and less where there is no room.
#[test]
fn an_svg_is_drawn_in_its_own_size() {
    let of = |attributes: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" {attributes}><rect width="100%" height="100%" fill="white"/></svg>"#
        )
    };
    let mut repo = with(&[
        ("own.svg", &of(r#"width="120" height="60""#)),
        ("none.svg", &of(r#"viewBox="0 0 24 24""#)),
        ("wide.svg", &of(r#"width="4000" height="1000""#)),
    ]);
    for (name, size) in [
        ("own.svg", Some((120.0, 60.0))),
        ("none.svg", Some((320.0, 320.0))),
        ("wide.svg", None),
    ] {
        open(&mut repo, name);
        repo.wait("the drawing", |a| a.driver.layout().has_id("page.picture"));
        let shot = repo.app.driver.layout();
        let (page, picture) = (shot.bounds_of("page"), shot.bounds_of("page.picture"));
        match size {
            Some(size) => assert_eq!((picture.w, picture.h), size, "{name}"),
            None => {
                assert!(
                    (picture.w - (page.w - 24.0)).abs() < 1.0,
                    "{name}: {picture:?} in {page:?}"
                );
                assert!((picture.w / picture.h - 4.0).abs() < 0.05, "{name}: {picture:?}");
            }
        }
    }
}

/// AC-FILES-51: nothing is drawn or asked while nothing changes.
#[test]
fn a_rendered_page_rests() {
    let mut repo = with(&[
        ("a.md", "# A\n\n![flow](flow.svg)\n\n```rust\nlet a = 1;\n```\n"),
        ("flow.svg", FLOW),
    ]);
    open(&mut repo, "a.md");
    repo.wait("the picture", |a| a.driver.layout().has_id("page.text.picture:flow"));
    // Off the row in the list, which names its file after a moment.
    repo.app.driver.hover("page");
    repo.app.driver.app_draws();
    repo.app.driver.advance(std::time::Duration::from_secs(2));
    assert_eq!(repo.app.driver.app_draws(), 0);
}
