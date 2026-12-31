//! What he does in one worktree stays there, whichever other one he looks at: two of one repository, and one of another
//! environment.

use std::path::{Path, PathBuf};

use gpui::NavigationDirection;
use zookeepr_app::vm::files::ask::{Ask, Call};
use zookeepr_app::vm::files::state::{Files, Page};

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
            root.update(cx, |r, cx| r.hand(cx).open_worktree(&to, window, cx))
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

/// The changes of `place` are in front, compared.
fn compared(app: &mut App, place: (&str, &str)) {
    go(app, place);
    app.driver.keys("ctrl-shift-.");
    app.wait("the diff", |a| {
        files(a, |files| {
            files.changes.blocks.first().is_some_and(|block| block.doc.is_some())
        })
    });
}

/// AC-FILES-20, AC-FILES-41: a comment that is saved while he goes elsewhere is saved, once, and nothing says otherwise. What is
/// refused meanwhile is told where he is, with the name of the environment.
#[test]
fn what_he_did_in_a_worktree_ends_there_while_he_is_elsewhere() {
    let (mut app, home, other) = two_envs();
    let dirs = [repository(&home), repository(&other)];
    let beside = dirs[0].with_file_name("beside");
    let path = beside.to_str().expect("UTF-8");
    git(&home, &dirs[0], &["worktree", "add", "-q", "-b", "beside", path]);
    for (home, dir) in [&home, &other].into_iter().zip(&dirs) {
        untimed(|| home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]));
    }
    go(&mut app, ("native", "beside"));
    compared(&mut app, ("native", "work"));
    app.driver.keys("n c").type_text("my words");
    let hub = app.read(|r, _| r.files_hub().clone());
    let there = app
        .read(|r, cx| r.files_hub().read(cx).place().cloned())
        .expect("a worktree");
    let elsewhere = app.read(|r, cx| {
        let tree = r.projects().read(cx).tree();
        let beside = tree.worktrees().iter().find(|w| w.path.0.ends_with("beside"));
        beside.map(|w| w.id.as_str().to_owned())
    });
    let elsewhere = elsewhere.expect("the other worktree");
    // Everything within one turn of the app: no answer can be here before he is gone.
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            hub.update(cx, |hub, cx| {
                assert!(hub.act(cx, |files, _| files.save_writing()));
                hub.stage(vec!["not/there.txt".to_owned()], true, cx);
            });
            root.update(cx, |r, cx| r.hand(cx).open_worktree(&elsewhere, window, cx));
            assert_eq!(hub.read(cx).place().map(|place| &place.worktree), Some(&elsewhere));
        })
        .expect("the window");
    app.wait("the refusal", |a| {
        a.read(|r, _| {
            r.notice()
                .is_some_and(|notice| notice.text.contains("Could not stage not/there.txt: "))
        })
    });
    let of = dirs[0].to_str().expect("UTF-8");
    app.wait("the comment", |_| {
        let notes = untimed(|| home.cli(&["changes", "notes", "--worktree", of], &[]));
        notes["notes"].as_array().is_some_and(|notes| notes.len() == 1)
    });
    go(&mut app, ("native", "work"));
    app.wait("the comment in its place", |a| {
        files(a, |files| {
            files.comments.notes().len() == 1 && !files.comments.has_unsaved()
        })
    });

    // Another environment shows by then: the name of this one is in front.
    go(&mut app, (FAKE, "work"));
    let ask = Ask {
        worktree: there.worktree,
        serial: 0,
        call: Call::RemoveComment("n_1".into()),
    };
    app.driver.cx.update(|cx| {
        hub.update(cx, |hub, cx| {
            hub.answered(&there.env, ask, Err("it is busy".into()), cx)
        });
    });
    let told = app.read(|r, _| r.notice().map(|notice| notice.text.clone()));
    let told = told.expect("the refusal");
    assert!(told.ends_with(": Could not remove the comment: it is busy."), "{told}");
}

/// AC-FILES-43: the drawing of a worktree is its own, also where another one has a file of that name, and is there again.
#[test]
fn every_worktree_shows_its_own_drawing() {
    let (mut app, home, other) = two_envs();
    let svg = |width: u32| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="40"><path d="M0 0H9V9"/></svg>"#)
    };
    for (home, width) in [(&home, 80), (&other, 120)] {
        let dir = repository(home);
        std::fs::write(dir.join("a.svg"), svg(width)).expect("a file");
        untimed(|| home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]));
    }
    let drawn = |app: &mut App, width: f32| {
        app.wait("the drawing", |a| {
            let shot = a.driver.layout();
            shot.has_id("page.picture") && shot.bounds_of("page.picture").w == width
        });
    };
    for (env, width) in [("native", 80.0), (FAKE, 120.0)] {
        go(&mut app, (env, "work"));
        if !app.driver.layout().has_id("files.side.files") {
            app.driver.keys("ctrl-shift-g");
        }
        app.driver.click("files.side.files");
        app.wait("the file", |a| a.driver.layout().has_id("files.tree.row:a.svg"));
        app.driver.click("files.tree.row:a.svg");
        drawn(&mut app, width);
    }
    for (env, width) in [("native", 80.0), (FAKE, 120.0)] {
        go(&mut app, (env, "work"));
        app.driver.click("tabs.page");
        drawn(&mut app, width);
    }
}

/// AC-TABS-45: a file and the changes are places too, each of its worktree, and back finds them in another environment. Those
/// of a tab that was closed are none any more.
#[test]
fn back_goes_to_a_file_in_another_environment() {
    let (mut app, home, other) = two_envs();
    let dirs = [repository(&home), repository(&other)];
    for (home, dir) in [&home, &other].into_iter().zip(&dirs) {
        untimed(|| home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]));
    }
    let at = |app: &mut App| {
        app.read(|r, cx| {
            let hub = r.files_hub().read(cx);
            let env = hub.place().map(|place| place.env.clone()).unwrap_or_default();
            (env, r.files_page_shown().then(|| hub.files().page().cloned()).flatten())
        })
    };
    let arrives = |app: &mut App, env: &str, page: Option<Page>| {
        let want = (env.to_owned(), page);
        app.wait(&format!("{want:?}"), |a| at(a) == want);
    };
    let a_file = || Some(Page::File("a.txt".into()));

    go(&mut app, ("native", "work"));
    app.driver.keys("ctrl-shift-.");
    arrives(&mut app, "native", Some(Page::Changes));
    app.driver.keys("ctrl-shift-g");
    app.driver.click("files.side.files");
    app.wait("the files", |a| a.driver.layout().has_id("files.tree.row:a.txt"));
    app.driver.click("files.tree.row:a.txt");
    arrives(&mut app, "native", a_file());
    go(&mut app, (FAKE, "work"));
    app.driver.keys("ctrl-shift-.");
    arrives(&mut app, FAKE, Some(Page::Changes));

    app.driver.side_button("rail", NavigationDirection::Back);
    arrives(&mut app, "native", a_file());
    app.driver.side_button("rail", NavigationDirection::Back);
    arrives(&mut app, "native", Some(Page::Changes));
    app.driver.side_button("rail", NavigationDirection::Forward);
    arrives(&mut app, "native", a_file());

    app.driver.click("tabs.page.close");
    arrives(&mut app, "native", None);
    app.driver.side_button("rail", NavigationDirection::Back);
    arrives(&mut app, "native", None);
    app.driver.side_button("rail", NavigationDirection::Forward);
    arrives(&mut app, FAKE, Some(Page::Changes));
}
