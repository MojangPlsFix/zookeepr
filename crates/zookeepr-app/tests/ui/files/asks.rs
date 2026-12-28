//! How often the core is asked, which over SSH costs him time: once for every change there really is (AC-FILES-41).

use super::live::Repo;

/// What was asked since the last look, by method and how often.
#[track_caller]
fn asks(repo: &mut Repo, step: &str, want: &[(&str, usize)]) {
    repo.wait(step, |_| true);
    let mut asked = repo.app.read(|r, cx| r.files_hub().read(cx).take_asked());
    asked.sort_unstable();
    let mut found: Vec<(&str, usize)> = Vec::new();
    for method in asked {
        match found.last_mut() {
            Some((last, times)) if *last == method => *times += 1,
            _ => found.push((method, 1)),
        }
    }
    assert_eq!(found, want, "{step}");
}

#[test]
fn the_core_is_asked_once_for_every_change() {
    let mut repo = Repo::start(true);
    let first = [("changes.list", 1), ("changes.notes", 1), ("files.list", 1)];
    asks(&mut repo, "the sidebar opens", &first);
    repo.changes();
    asks(&mut repo, "its other side", &[("changes.bases", 1)]);
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    asks(&mut repo, "a file opens", &[("changes.diff", 1)]);

    let path = repo.dir.join("a.txt");
    let text = std::fs::read_to_string(&path).expect("the file");
    std::fs::write(&path, text.replace("line 7\n", "line seven\n")).expect("an edit");
    repo.refresh();
    repo.wait("the edit", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().list.lines().added == 4)
    });
    let edit = [("changes.diff", 1), ("changes.list", 1)];
    asks(&mut repo, "an agent edits a file", &edit);

    repo.app.driver.keys("n c").type_text("words").keys("enter");
    repo.wait("the comment", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().comments.notes().len() == 1)
    });
    // The file is read once for the box: whether the code stands in it once.
    asks(&mut repo, "a comment", &[("changes.note_add", 1), ("files.read", 1)]);

    // His comments may stand elsewhere after an edit: that is another question.
    let text = std::fs::read_to_string(&path).expect("the file");
    std::fs::write(&path, text.replace("line 8\n", "line eight\n")).expect("an edit");
    repo.refresh();
    repo.wait("the edit", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().list.lines().added == 5)
    });
    let edit = [("changes.diff", 1), ("changes.list", 1), ("changes.notes", 1)];
    asks(&mut repo, "an edit with a comment there", &edit);
}
