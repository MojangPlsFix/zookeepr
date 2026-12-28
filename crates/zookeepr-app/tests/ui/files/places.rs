//! What he does in one worktree stays there, whichever other one he looks at: two of one repository, and one of another
//! environment.

use std::path::{Path, PathBuf};

use zookeepr_app::vm::files::state::Files;

use super::live::git;
use crate::conn::{App, Home};
use crate::env_switch::{FAKE, switch, two_envs};
use crate::harness::report::untimed;

/// A repository with `a.txt` changed and 60 new files, as a project of `home`'s core.
fn repository(home: &Home) -> PathBuf {
    let dir = home.root.join("fakehome").join("work");
    std::fs::create_dir_all(&dir).expect("the folder");
    std::fs::write(dir.join("a.txt"), "one\n").expect("a file");
    git(home, &dir, &["init", "-q", "-b", "main"]);
    git(home, &dir, &["add", "."]);
    git(home, &dir, &["commit", "-qm", "first"]);
    change(&dir);
    dir
}

fn change(dir: &Path) {
    std::fs::write(dir.join("a.txt"), "two\n").expect("a change");
    for n in 0..60 {
        std::fs::write(dir.join(format!("new{n:02}.txt")), "new\n").expect("a file");
    }
}

fn files<R>(app: &mut App, of: impl FnOnce(&Files) -> R) -> R {
    app.read(|r, cx| of(r.files_hub().read(cx).files()))
}

fn text(app: &mut App) -> Option<String> {
    files(app, |files| files.comments.open().map(|open| open.text.clone()))
}

fn go(app: &mut App, (env, name): (&str, &str)) {
    switch(app, env);
    let id = |a: &mut App| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            let of = tree.worktrees().iter().find(|w| w.path.0.ends_with(name));
            of.map(|w| w.id.as_str().to_owned())
        })
    };
    app.wait("the worktree is listed", |a| {
        a.read(|r, _| r.selected_env() == Some(env)) && id(a).is_some()
    });
    let to = id(app).expect("the worktree");
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.open_worktree(&to, window, cx))
        })
        .expect("the window");
    app.wait("the worktree is in front", |a| {
        a.read(|r, cx| {
            let hub = r.files_hub().read(cx);
            hub.place()
                .is_some_and(|place| place.env == env && place.worktree == to)
                && hub.files().at_rest()
        })
    });
}

/// AC-FILES-20: a comment that is not saved is there again, with its own words, and is saved where it was written. And the
/// list of changes is where he had scrolled it.
#[test]
fn every_worktree_keeps_its_own_words_and_places() {
    let (mut app, home, other) = two_envs();
    let dirs = [repository(&home), repository(&other)];
    let beside = dirs[0].with_file_name("beside");
    let path = beside.to_str().expect("UTF-8");
    git(&home, &dirs[0], &["worktree", "add", "-q", "-b", "beside", path]);
    change(&beside);
    for (home, dir) in [&home, &other].into_iter().zip(&dirs) {
        untimed(|| home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]));
    }
    let places = [("native", "work"), ("native", "beside"), (FAKE, "work")];
    let top = "changes.row:unstaged/a.txt";

    for (at, place) in places.into_iter().enumerate() {
        go(&mut app, place);
        if !app.driver.layout().has_id("files.side.changes") {
            app.driver.keys("ctrl-shift-g");
        }
        app.driver.click("files.side.changes");
        app.wait("the list", |a| a.driver.layout().has_id("changes.list"));
        app.driver.keys("ctrl-shift-.");
        app.wait("the diff", |a| {
            files(a, |files| {
                files.changes.blocks.first().is_some_and(|block| block.doc.is_some())
            })
        });
        assert!(
            app.driver.layout().has_id(top),
            "{place:?}: its own list begins at the top"
        );
        app.driver.keys("n c");
        assert_eq!(text(&mut app).as_deref(), Some(""), "{place:?}");
        app.driver.type_text(&format!("words {at}"));
        if at == 0 {
            app.driver.wheel("changes.list", -600.0);
            assert!(!app.driver.layout().has_id(top));
        }
    }
    for (at, place) in places.into_iter().enumerate() {
        go(&mut app, place);
        let at_top = app.driver.layout().has_id(top);
        app.driver.click("tabs.page");
        app.driver.type_text(" and more");
        assert_eq!(text(&mut app), Some(format!("words {at} and more")), "{place:?}");
        assert_eq!(at_top, at != 0, "{place:?}");
        app.driver.keys("enter");
        app.wait("the comment", |a| files(a, |files| files.comments.notes().len() == 1));
    }
    for (at, (home, dir)) in [(&home, &dirs[0]), (&home, &beside), (&other, &dirs[1])]
        .into_iter()
        .enumerate()
    {
        let of = dir.to_str().expect("UTF-8");
        let notes = home.cli(&["changes", "notes", "--worktree", of], &[]);
        assert_eq!(
            notes["notes"][0]["text"],
            format!("words {at} and more"),
            "{dir:?}: {notes}"
        );
    }
}
