//! The find line over the page of the files: in the changes, a file, a Markdown text and a table (AC-FILES-84), and what it
//! begins with, there and over a terminal (AC-FILES-85).

use zookeepr_app::vm::files::state::shown::Look;
use zookeepr_app::vm::find::told;

use super::live::Repo;
use super::rendered::{look, open, with};
use crate::conn::App;

/// What the line counts, as it is drawn; `None` while it is closed.
fn count(app: &mut App) -> Option<String> {
    let dump = app.driver.text_dump();
    app.driver.layout().id("page.find.count")?;
    let told = app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        let tally = files.tally();
        let told = || told(tally.total, tally.at, tally.reading, tally.more);
        files.looks().then(told).unwrap_or_default()
    });
    assert!(told.is_empty() || dump.has(&told), "{told} is drawn");
    Some(told)
}

/// The text he copies from the page.
fn selected(app: &mut App) -> Option<String> {
    app.read(|r, cx| r.files_hub().read(cx).files().view()?.copy())
}

/// AC-FILES-84: `Ctrl+F` in the changes: over all files, from one to the next and round, while the header of the file stays
/// in sight; Escape closes the line and the second one leads back to the terminal.
#[test]
fn the_changes_are_looked_through() {
    let mut repo = Repo::start(true);
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt").keys("ctrl-f");
    assert_eq!(count(&mut repo.app).as_deref(), Some(""));
    repo.app.driver.type_text("LINE NIN");
    repo.wait("the first match", |a| count(a).as_deref() == Some("1 of 1"));
    let shot = repo.app.driver.layout();
    let (line, header) = (shot.bounds_of("page.find"), shot.bounds_of("page.bar"));
    assert!(
        line.y >= header.bottom() + 30.0,
        "below the header of the file: {line:?}"
    );

    for _ in 0..4 {
        repo.app.driver.keys("backspace");
    }
    // `line 1` to `line 8` and `line five` of the one, eight lines of the other: each of one side counts once.
    repo.wait("every line", |a| count(a).is_some_and(|text| text.ends_with(" of 18")));
    assert_eq!(count(&mut repo.app).as_deref(), Some("5 of 18"), "it stays where he is");
    repo.app.driver.keys("enter down shift-enter");
    assert_eq!(count(&mut repo.app).as_deref(), Some("6 of 18"));
    repo.app.driver.keys("up").click("page.find.prev").keys("up up up up");
    assert_eq!(count(&mut repo.app).as_deref(), Some("18 of 18"), "round");
    repo.app.driver.click("page.find.next");
    assert_eq!(count(&mut repo.app).as_deref(), Some("1 of 18"));

    repo.app.driver.keys("escape");
    assert_eq!(count(&mut repo.app), None);
    assert_eq!(
        selected(&mut repo.app).as_deref(),
        Some("line"),
        "what he went to is selected"
    );
    assert!(repo.app.read(|r, _| r.files_page_shown()));
    repo.app.driver.keys("escape");
    assert!(!repo.app.read(|r, _| r.files_page_shown()));
}

/// AC-FILES-84: the same line in a rendered text, in its code and in a table, over which it stays when the page turns or
/// another file comes; a picture has no text and says so.
#[test]
fn every_kind_of_text_is_looked_through() {
    let far: String = (0..200).map(|n| format!("Paragraph {n}.\n\n")).collect();
    let text = format!("# Total\n\n{far}The **to**tal is `total`.\n");
    let rows: String = (0..300).map(|n| format!("{n},x\n")).collect();
    let mut repo = with(&[
        ("a.md", text.as_str()),
        ("b.csv", &format!("n,total\n{rows}total,y\n")),
        (
            "c.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"/>",
        ),
    ]);
    open(&mut repo, "a.md");
    // The chord that finds in a terminal finds what stands in its place.
    repo.app.driver.keys("ctrl-shift-f").type_text("total");
    assert_eq!(
        count(&mut repo.app).as_deref(),
        Some("1 of 3"),
        "in words that are written in two ways, too"
    );
    repo.app.driver.keys("enter");
    let at = |repo: &mut Repo| {
        repo.app.driver.layout();
        repo.app
            .read(|r, cx| r.files_hub().read(cx).files().shown.text.position())
    };
    assert!(at(&mut repo) > 1_000.0, "far below");
    repo.app.driver.click("page.look");
    assert_eq!(look(&mut repo), Look::Code);
    // `**to**tal` is none there.
    assert!(count(&mut repo.app).is_some_and(|text| text.ends_with(" of 2")));

    open(&mut repo, "b.csv");
    repo.wait("its cells", |a| count(a).as_deref() == Some("1 of 2"));
    repo.app.driver.click("page.find.input").keys("enter");
    repo.app.driver.layout();
    let top = repo
        .app
        .read(|r, cx| r.files_hub().read(cx).files().shown.table.position());
    assert!(top > 1_000.0, "{top}");

    open(&mut repo, "c.svg");
    assert_eq!(count(&mut repo.app), None, "nothing to look in");
    repo.app.driver.keys("ctrl-f");
    let said = "Find does not look into pictures and PDFs.";
    assert!(repo.app.driver.text_dump().has(said));
}

/// AC-FILES-85: the line begins with what is selected, on the page and in a terminal; with more lines selected, and when he
/// is in it already, it stays as it was.
#[test]
fn it_begins_with_what_is_selected() {
    let mut repo = with(&[("a.txt", "one timeout\ntwo\ntimeout three\n")]);
    open(&mut repo, "a.txt");
    let at = |repo: &mut Repo, x: f32, line: f32| {
        let area = repo.app.driver.layout().bounds_of("page.code");
        let height = repo.app.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            files.view().expect("the file").metrics().line
        });
        (area.x + x, area.y + (line + 0.5) * height)
    };
    let input = |repo: &mut Repo| repo.app.driver.text_dump().has("timeout");
    let word = at(&mut repo, 100.0, 0.0);
    repo.app.driver.double_click_at(word);
    assert_eq!(selected(&mut repo.app).as_deref(), Some("timeout"));
    repo.app.driver.keys("ctrl-f");
    assert_eq!(
        count(&mut repo.app).as_deref(),
        Some("1 of 2"),
        "at the one he selected"
    );
    assert!(input(&mut repo));
    repo.app.driver.keys("enter").type_text("two");
    assert_eq!(count(&mut repo.app).as_deref(), Some("1 of 1"));
    repo.app.driver.keys("ctrl-f");
    assert_eq!(count(&mut repo.app).as_deref(), Some("1 of 1"), "he is in it");
    // All of the file: no text to look for.
    repo.app.driver.keys("escape ctrl-a ctrl-f");
    assert_eq!(count(&mut repo.app).as_deref(), Some(""));

    repo.app.driver.keys("escape escape");
    repo.app.new_tab_and_run("clear; echo needle$((1+1))x", "needle2x");
    let view = repo.app.read(|r, _| {
        let tab = r.active_tab().expect("a tab");
        r.terminal_view(tab).expect("its terminal")
    });
    let on_top = |a: &mut App| a.screen().is_some_and(|text| text.trim_start().starts_with("needle2x"));
    repo.app.wait("a clear screen", on_top);
    let at = repo.app.driver.cell_at(2, 0);
    repo.app.driver.double_click_at((f32::from(at.x), f32::from(at.y)));
    repo.app.driver.keys("ctrl-shift-f");
    repo.app.driver.capture();
    let counted = repo
        .app
        .driver
        .cx
        .update(|cx| view.read(cx).find_count().map(str::to_owned));
    assert_eq!(counted.as_deref(), Some("1 match"));
}
