//! What is remembered of a worktree's files: those opened last, which `Find a file` offers first (AC-FILES-86), with the line
//! typed behind a name (AC-FILES-87).

use std::time::Duration;

use zookeepr_app::vm::files::state::Page;

use super::live::Repo;
use super::rendered::{open, with};

/// The rows of files in the sidebar's search, from the top.
fn rows(repo: &mut Repo) -> Vec<String> {
    let shot = repo.app.driver.layout();
    let mut rows = shot.ids_matching("files.found:");
    rows.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    let name = |id: &str| id.trim_start_matches("files.found:").to_owned();
    rows.iter().map(|row| name(&row.id)).collect()
}

fn page(repo: &mut Repo) -> Option<Page> {
    repo.wait("the page", |_| true);
    repo.page()
}

/// AC-FILES-86: the empty field has the files opened last over the tree, with their time; by key and by pointer they open,
/// and on from the last one is the tree. Typed, they come first among those that fit as well.
#[test]
fn the_files_opened_last_come_first() {
    let mut repo = with(&[
        ("README.md", "# one\n"),
        ("src/market.rs", "x\n"),
        ("src/main.rs", "x\n"),
        ("src/made.rs", "x\n"),
    ]);
    repo.app
        .driver
        .keys("ctrl-shift-p")
        .type_text("find a file")
        .keys("enter");
    assert_eq!(rows(&mut repo), Vec::<String>::new());
    assert!(!repo.app.driver.layout().has_id("files.last"), "none was opened yet");
    repo.app.driver.click("files.tree.row:src");
    repo.wait("the folder", |a| {
        a.driver.layout().has_id("files.tree.row:src/market.rs")
    });
    for name in ["src/market.rs", "README.md", "src/made.rs"] {
        open(&mut repo, name);
        repo.app.driver.advance(Duration::from_secs(61));
    }
    repo.app.driver.click("files.find.input");
    assert_eq!(
        rows(&mut repo),
        ["README.md", "src/market.rs"],
        "but for the one before him"
    );
    let told = repo.app.driver.text_dump();
    assert!(told.has("2m") && told.has("3m"));
    assert!(
        repo.app.driver.layout().has_id("files.tree.row:src/main.rs"),
        "over the tree"
    );
    repo.app.driver.keys("down enter");
    assert_eq!(page(&mut repo), Some(Page::File("src/market.rs".into())));
    repo.app.driver.click("files.find.input").click("files.found:README.md");
    assert_eq!(page(&mut repo), Some(Page::File("README.md".into())));

    repo.app.driver.click("files.find.input").type_text("ma");
    repo.wait("what fits", |a| {
        !a.driver.layout().ids_matching("files.found:").is_empty()
    });
    assert_eq!(rows(&mut repo), ["src/market.rs", "src/made.rs", "src/main.rs"]);
    // Emptied, and on into the tree.
    repo.app.driver.keys("escape down down");
    let focus = repo.app.driver.layout().focus().unwrap_or_default().to_owned();
    assert!(focus.starts_with("files.tree.row:"), "{focus}");
    assert!(!repo.app.driver.layout().has_id("files.last"));

    // They are there after the next start.
    let kept = repo.app.read(|r, cx| {
        let place = r.files_hub().read(cx).place().expect("a worktree").clone();
        r.ui_state().files.kept_in(&place.env, &place.worktree).recent
    });
    let paths: Vec<&str> = kept.iter().map(|opened| opened.path.as_str()).collect();
    assert_eq!(paths, ["README.md", "src/market.rs", "src/made.rs"]);
}

/// AC-FILES-87: `main.rs:42` opens the file at that line, as its code though it is one that is shown rendered.
#[test]
fn a_name_with_a_line_opens_there() {
    let text: String = (1..200).map(|n| format!("line {n}\n\n")).collect();
    let mut repo = with(&[("notes.md", &text), ("other.rs", "x\n")]);
    repo.app.driver.click("files.find.input").type_text("notes.md:42");
    repo.wait("the file", |a| a.driver.layout().has_id("files.found:notes.md"));
    assert!(repo.app.driver.text_dump().has("line 42"));
    repo.app.driver.keys("enter");
    repo.wait("the line", |a| a.driver.layout().has_id("page.code"));
    let marked = repo.app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        files.view().expect("its code").current()
    });
    assert_eq!(marked, Some((0, 41..42)));
}
