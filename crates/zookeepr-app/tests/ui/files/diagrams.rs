//! Diagrams: in a Markdown text and as files of their own.

use zookeepr_app::vm::files::state::shown::{Kind, Look};

use super::live::Repo;
use super::rendered::{as_code, look, open, shown, with, write};
use crate::conn::App;

const FLOW: &str = "flowchart TD\n  A[one] --> B[two]";

fn block(text: &str) -> String {
    format!("```mermaid\n{text}\n```\n")
}

fn id(number: u32) -> String {
    format!("page.text.picture:diagram:{number}")
}

/// What is said to be wrong, in the order of the page.
fn wrong(app: &mut App) -> Vec<String> {
    let shot = app.driver.layout();
    let said = shot.ids_matching("page.text.wrong:");
    said.iter()
        .map(|of| of.id["page.text.wrong:".len()..].to_owned())
        .collect()
}

fn copied(repo: &mut Repo) -> String {
    repo.app.driver.keys("ctrl-c");
    let item = repo.app.driver.cx.update(|cx| cx.read_from_clipboard());
    item.and_then(|item| item.text()).unwrap_or_default()
}

/// AC-FILES-78: in place of its code, wherever a block of code can stand, and what is copied is its text.
#[test]
fn a_diagram_is_drawn_in_the_text_and_copied_as_text() {
    let indented = block(FLOW).replace('\n', "\n   ");
    let quoted: String = block(FLOW).lines().map(|line| format!("> {line}\n")).collect();
    let details = format!("<details>\n<summary>More</summary>\n\n{}\n</details>\n", block(FLOW));
    let long: String = (0..60).map(|at| format!("  n{at} --> n{}\n", at / 2)).collect();
    let long = format!("flowchart LR\n{}", long.trim_end());
    let text = format!(
        "before\n\n{}\n1. {indented}\n\n{quoted}\n{details}\n```rust\nlet x = 1;\n```\n\n{}\nafter\n",
        block(FLOW),
        block(&long),
    );
    let mut repo = with(&[("a.md", &text)]);
    open(&mut repo, "a.md");
    repo.wait("the drawing", |a| a.driver.layout().has_id(&id(0)));
    let shot = repo.app.driver.layout();
    let (text, own) = (shot.bounds_of("page.text.block:0"), shot.bounds_of(&id(0)));
    assert_eq!(own.x, text.x, "from the left of the text");
    assert!(own.w < text.w && own.h > 20.0, "in its own size: {own:?}");
    // Two clicks on it select it alone.
    repo.app.driver.double_click(&id(0));
    assert_eq!(copied(&mut repo), FLOW);
    repo.app.driver.keys("ctrl-a");
    let all = copied(&mut repo);
    assert!(all.starts_with(&format!("before\n\n{FLOW}\n\n")), "{all}");
    assert!(
        all.contains(&long) && all.ends_with("\n\nafter"),
        "a long one whole: {all}"
    );
    // In the list, the quote and the details, and one whose code is several blocks.
    for at in 1..5 {
        repo.wait("the next", |a| {
            let is_there = a.driver.layout().has_id(&id(at));
            if !is_there {
                a.driver.keys("down");
            }
            is_there
        });
        assert!(wrong(&mut repo.app).is_empty(), "{at}");
    }
}

/// AC-FILES-79: a kind that is not known and a mistake stay code, with a line that says what is wrong and where.
#[test]
fn what_is_wrong_with_a_diagram_is_said_below_its_code() {
    let text = format!(
        "{}\n{}\n{}",
        block("gitGraph\n  commit"),
        block("pie\n  A[x"),
        block(FLOW)
    );
    let mut repo = with(&[("a.md", &text)]);
    open(&mut repo, "a.md");
    repo.wait("the drawing", |a| a.driver.layout().has_id(&id(2)));
    let said = wrong(&mut repo.app);
    assert_eq!(said[0], "the kind gitGraph is not supported");
    assert_eq!(said.len(), 2, "{said:?}");
    let shot = repo.app.driver.layout();
    assert!(!shot.has_id(&id(0)) && !shot.has_id(&id(1)));
    let (code, line) = (
        shot.bounds_of("page.text.block:0"),
        shot.bounds_of(&format!("page.text.wrong:{}", said[0])),
    );
    assert!(
        code.h > 2.0 * line.h && line.bottom() <= code.bottom(),
        "{code:?} {line:?}"
    );
}

/// AC-FILES-79: while somebody writes the block its last good drawing stays, with what is wrong until there is another.
#[test]
fn the_last_good_drawing_stays_while_the_block_is_written() {
    let mut repo = Repo::start(true);
    write(&repo, &[("a.md", &block(FLOW))]);
    repo.refresh();
    repo.wait("the file", |a| a.driver.layout().has_id("files.tree.row:a.md"));
    open(&mut repo, "a.md");
    repo.wait("the drawing", |a| a.driver.layout().has_id(&id(0)));
    let before = repo.app.driver.bounds_now(&id(0));
    // The block has no end yet.
    write(&repo, &[("a.md", &format!("```mermaid\n{FLOW}\n  B --> C[thr"))]);
    repo.refresh();
    repo.wait("what is wrong", |a| !wrong(a).is_empty());
    assert_eq!(repo.app.driver.bounds_now(&id(0)), before);
    write(&repo, &[("a.md", &block(&format!("{FLOW}\n  B --> C[three]")))]);
    repo.refresh();
    repo.wait("the new drawing", |a| {
        wrong(a).is_empty() && a.driver.bounds_now(&id(0)).h > before.h
    });
}

/// AC-FILES-81: one that is wider than the text is made smaller while its words can be read, and scrolled from there.
#[test]
fn a_wide_diagram_is_scrolled_to_the_side() {
    let chain = |count: usize| {
        let all: String = (0..count)
            .map(|at| format!("  n{at}[some words] --> n{}[some words]\n", at + 1))
            .collect();
        block(&format!("flowchart LR\n{}", all.trim_end()))
    };
    let mut repo = with(&[("a.md", &chain(40))]);
    open(&mut repo, "a.md");
    repo.wait("the drawing", |a| a.driver.layout().has_id(&id(0)));
    let text = repo.app.driver.bounds_now("page.text.block:0");
    let drawn = repo.app.driver.bounds_now(&id(0));
    assert!(drawn.w > 2.0 * text.w, "{drawn:?} in {text:?}");
    let left = |repo: &mut Repo| {
        repo.app.driver.layout();
        repo.app.read(|r, cx| r.files_hub().read(cx).files().shown.text.left(0))
    };
    repo.app.driver.keys("right");
    assert!(left(&mut repo) > 0.0);
    (0..400).for_each(|_| {
        repo.app.driver.keys("right");
    });
    assert!(
        (left(&mut repo) - (drawn.w - text.w)).abs() < 2.0,
        "to its end and no further"
    );
}

/// AC-FILES-82: a file of a diagram opens drawn and turns to its code; it has all of the room, and one with a mistake is its
/// code with what is wrong.
#[test]
fn a_file_of_a_diagram_opens_drawn() {
    let wide: String = (0..40)
        .map(|at| format!("  n{at}[words] --> n{}[words]\n", at + 1))
        .collect();
    let mut repo = with(&[
        ("a.mmd", FLOW),
        ("b.mermaid", &format!("flowchart LR\n{wide}")),
        ("bad.mmd", "flowchart LR\n  A[x --> B\n"),
    ]);
    open(&mut repo, "a.mmd");
    repo.wait("the drawing", |a| a.driver.layout().has_id(&id(0)));
    assert_eq!(look(&mut repo), Look::Text);
    let shot = repo.app.driver.layout();
    let (page, drawn) = (shot.bounds_of("page.text"), shot.bounds_of(&id(0)));
    assert!(
        (page.center().0 - drawn.center().0).abs() < 2.0,
        "{drawn:?} in {page:?}"
    );
    repo.app.driver.keys("ctrl-a");
    assert_eq!(copied(&mut repo), FLOW);
    repo.app.driver.click("page.look");
    assert_eq!((look(&mut repo), as_code(&mut repo)), (Look::Code, vec![Kind::Diagram]));
    repo.app.driver.keys("v");
    open(&mut repo, "b.mermaid");
    repo.wait("the drawing", |a| {
        shown(a).1 == Look::Text && a.driver.layout().has_id(&id(0))
    });
    let (page, drawn) = (
        repo.app.driver.bounds_now("page.text"),
        repo.app.driver.bounds_now(&id(0)),
    );
    assert!(
        drawn.w > 2.0 * page.w && drawn.x > page.x,
        "read by scrolling: {drawn:?} in {page:?}"
    );
    open(&mut repo, "bad.mmd");
    repo.wait("why", |a| wrong(a) == ["line 2: unterminated node label (missing `]`)"]);
    assert!(!repo.app.driver.layout().has_id(&id(0)));
}
