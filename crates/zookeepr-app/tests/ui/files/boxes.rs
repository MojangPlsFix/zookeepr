//! The box a comment is written in takes every key, whatever becomes of the row it stands in (AC-FILES-20, AC-FILES-22).

use zookeepr_app::vm::files::changes::Key;
use zookeepr_app::vm::files::state::{Files, Page};
use zookeepr_proto::files::{Against, ChangeGroup};

use super::live::{Repo, git};
use crate::conn::{App, Home};
use crate::harness::report::untimed;

fn act(repo: &mut Repo, act: impl FnOnce(&mut Files, u64)) {
    let hub = repo.app.read(|r, _| r.files_hub().clone());
    repo.app
        .driver
        .cx
        .update(|cx| hub.update(cx, |hub, cx| hub.act(cx, act)));
}

fn files<R>(a: &mut App, of: impl FnOnce(&Files) -> R) -> R {
    a.read(|r, cx| of(r.files_hub().read(cx).files()))
}

fn text(a: &mut App) -> Option<String> {
    files(a, |files| files.comments.open().map(|open| open.text.clone()))
}

fn on(a: &mut App, page: &Page) -> bool {
    files(a, |files| files.page() == Some(page))
}

/// The box is drawn, and what is drawn of it is in sight.
fn is_in_sight(a: &mut App) -> bool {
    let layout = a.driver.layout();
    let page = layout.bounds_of("page.bar");
    let boxes = layout.ids_matching("page.comment:box");
    boxes
        .iter()
        .any(|of| of.visible && of.id.ends_with(".save") && of.bounds.y >= page.y + page.h - 1.0)
}

fn repo_git(repo: &Repo, args: &[&str]) {
    git(&repo.home, &repo.dir, args);
    repo.refresh();
}

/// What makes the row go, how to tell that it did, and whether the box stands on the file's own page then.
type Way = (&'static str, fn(&mut Repo), fn(&mut App) -> bool, bool);

fn staged(a: &mut App) -> bool {
    files(a, |files| {
        files
            .list
            .files()
            .iter()
            .all(|file| file.path != "a.txt" || file.group == ChangeGroup::Staged)
    })
}

const WAYS: [Way; 12] = [
    (
        "scrolled away",
        |repo| {
            repo.app.driver.wheel("page.code", -3000.0);
            assert!(files(&mut repo.app, |files| files.changes.position() > 1000.0));
            assert!(!is_in_sight(&mut repo.app));
        },
        |_| true,
        false,
    ),
    (
        "the agent stages the file",
        |repo| repo_git(repo, &["add", "a.txt"]),
        staged,
        false,
    ),
    (
        "he stages it",
        |repo| {
            act(repo, |files, _| {
                assert_eq!(files.stage(vec!["a.txt".to_owned()], true), None)
            })
        },
        staged,
        false,
    ),
    (
        "staged and out again",
        |repo| {
            repo_git(repo, &["add", "a.txt"]);
            repo_git(repo, &["reset", "-q"]);
        },
        |a| files(a, |files| files.list.count() == 2),
        false,
    ),
    (
        "the agent commits everything",
        |repo| {
            repo_git(
                repo,
                &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "done"],
            )
        },
        |a| on(a, &Page::File("a.txt".to_owned())),
        true,
    ),
    (
        "the agent commits this file",
        |repo| {
            repo_git(
                repo,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-qm",
                    "done",
                    "a.txt",
                ],
            )
        },
        |a| on(a, &Page::File("a.txt".to_owned())),
        true,
    ),
    (
        "the change is discarded",
        |repo| repo_git(repo, &["checkout", "-q", "a.txt"]),
        |a| on(a, &Page::File("a.txt".to_owned())),
        true,
    ),
    (
        "file and change are gone",
        |repo| {
            repo_git(
                repo,
                &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "done"],
            );
            std::fs::remove_file(repo.dir.join("a.txt")).expect("the file");
            repo_git(
                repo,
                &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "gone"],
            );
        },
        |a| {
            on(a, &Page::File("a.txt".to_owned()))
                && files(a, |files| files.comments.open().is_some_and(|open| open.gone))
        },
        true,
    ),
    (
        "another comparison, where the file is not",
        |repo| {
            act(repo, |files, now| {
                files.compare_with(Against::Branch("main".to_owned()), now)
            })
        },
        |a| files(a, |files| files.listed() == Some(Ok(()))),
        false,
    ),
    (
        "its group is folded",
        |repo| act(repo, |files, _| files.toggle_change(&Key::Group(ChangeGroup::Unstaged))),
        |_| true,
        false,
    ),
    (
        "side by side",
        |repo| {
            let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
            let cx = &mut repo.app.driver.cx;
            cx.update_window(window, |_, window, cx| {
                root.update(cx, |r, cx| assert!(r.hand(cx).run_action("changes.split", window, cx)));
            })
            .expect("the window");
        },
        |_| true,
        false,
    ),
    (
        "spacing hidden",
        |repo| act(repo, |files, now| files.set_ignore_spacing(true, now)),
        |a| files(a, |files| files.listed() == Some(Ok(()))),
        false,
    ),
];

/// The changes of `a.txt`, all of whose 300 lines are new, with a box on one of the first of them.
fn writing() -> Repo {
    let long: String = (1..=300).map(|n| format!("new line {n}\n")).collect();
    let mut repo = Repo::start_with(&long);
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| {
        files(a, |files| {
            files.changes.blocks.first().is_some_and(|block| block.doc.is_some())
        })
    });
    repo.app.driver.keys("n c");
    assert_eq!(text(&mut repo.app).as_deref(), Some(""));
    repo
}

#[test]
fn no_key_is_lost_whatever_becomes_of_the_row() {
    for (name, way, done, own_page) in WAYS {
        let mut repo = writing();
        repo.app.driver.type_text("before ");
        way(&mut repo);
        repo.app.driver.type_text("during ");
        repo.wait(name, done);
        repo.app.driver.type_text("after");
        assert_eq!(text(&mut repo.app).as_deref(), Some("before during after"), "{name}");
        assert!(is_in_sight(&mut repo.app), "{name}: the box is not in sight");
        assert_eq!(on(&mut repo.app, &Page::File("a.txt".to_owned())), own_page, "{name}");
        // And Enter saves it.
        repo.app.driver.keys("enter");
        repo.wait(name, |a| files(a, |files| files.comments.notes().len() == 1));
        let kept = files(&mut repo.app, |files| files.comments.notes()[0].note.text.clone());
        assert_eq!(kept, "before during after", "{name}");
    }
}

/// AC-FILES-20: he looks something up in another file, and at a picture. The box is above them, not over them, and still
/// takes his words.
#[test]
fn over_another_file_the_box_has_its_own_room() {
    let mut repo = writing();
    let png = image::RgbaImage::from_pixel(9, 9, image::Rgba([1, 0, 0, 255]));
    png.save(repo.dir.join("p.png")).expect("a picture");
    repo.app.driver.type_text("words");
    for (path, drawn) in [("src/b.txt", "page.code"), ("p.png", "page.picture")] {
        act(&mut repo, |files, now| files.open_file(path, None, now));
        repo.wait(path, |a| {
            on(a, &Page::File(path.to_owned())) && a.driver.layout().has_id(drawn)
        });
        assert!(is_in_sight(&mut repo.app), "{path}: the box is not in sight");
        let layout = repo.app.driver.layout();
        let boxes = layout.ids_matching("page.comment:box");
        let end = boxes.iter().map(|of| of.bounds.bottom()).fold(0.0, f32::max);
        let below = layout.bounds_of(drawn).y;
        assert!(below >= end - 0.5, "{path} begins at {below}, the box ends at {end}");
        repo.app.driver.type_text("!");
    }
    assert_eq!(text(&mut repo.app).as_deref(), Some("words!!"));

    // A long one leaves the picture its half, and shows where he writes.
    for _ in 0..40 {
        repo.app.driver.keys("shift-enter").type_text("more");
    }
    let layout = repo.app.driver.layout();
    let (page, bar) = (layout.bounds_of("page"), layout.bounds_of("page.bar"));
    let boxes = layout.ids_matching("page.comment:box");
    let end = boxes.iter().map(|of| of.bounds.bottom()).fold(0.0, f32::max);
    assert!(
        end <= bar.bottom() + (page.bottom() - bar.bottom()) / 2.0 + 1.0,
        "the box ends at {end} of {page:?}"
    );
    assert!(layout.has_id("page.picture"));
}

/// AC-FILES-22: the file is renamed while he writes. The box goes with it, and so does the comment.
#[test]
fn the_box_goes_with_a_renamed_file() {
    let mut repo = writing();
    repo.app.driver.type_text("words");
    // Git tells a rename by what stays the same.
    let rest: String = (1..30).map(|n| format!("line {n}\n")).collect();
    std::fs::write(repo.dir.join("a.txt"), rest.replace("line 5\n", "line five\n")).expect("the file");
    repo_git(&repo, &["mv", "a.txt", "z.txt"]);
    let path = |a: &mut App| files(a, |files| files.comments.open().map(|open| open.anchor.path.clone()));
    repo.wait("the new name", |a| path(a).as_deref() == Some("z.txt"));
    assert!(is_in_sight(&mut repo.app));
    repo.app.driver.keys("enter");
    repo.wait("the comment", |a| files(a, |files| files.comments.notes().len() == 1));
    assert_eq!(
        files(&mut repo.app, |files| files.comments.notes()[0].note.path.clone()),
        "z.txt"
    );
}

/// Another worktree and back: the box is open again, with the keyboard.
#[test]
fn the_box_is_there_again_after_another_worktree() {
    let mut repo = writing();
    let beside = repo.dir.with_file_name("beside");
    let path = beside.to_str().expect("UTF-8").to_owned();
    git(&repo.home, &repo.dir, &["worktree", "add", "-q", "-b", "beside", &path]);
    repo.refresh();
    let ids = |a: &mut App| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            let all: Vec<String> = tree.worktrees().iter().map(|w| w.id.as_str().to_owned()).collect();
            all
        })
    };
    repo.app.wait("the other worktree", |a| ids(a).len() == 2);
    let here = repo.app.read(|r, cx| r.selected_worktree(cx)).expect("a worktree");
    let other = ids(&mut repo.app).into_iter().find(|id| *id != here).expect("another");
    repo.app.driver.type_text("before ");
    for to in [&other, &here] {
        let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
        let cx = &mut repo.app.driver.cx;
        cx.update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.hand(cx).open_worktree(to, window, cx))
        })
        .expect("the window");
        repo.app.wait("the worktree", |a| {
            a.read(|r, cx| {
                r.files_hub()
                    .read(cx)
                    .place()
                    .is_some_and(|place| place.worktree == *to)
            })
        });
    }
    assert_eq!(text(&mut repo.app).as_deref(), Some("before "));
    repo.app.driver.click("tabs.page");
    repo.app.driver.type_text("after");
    assert_eq!(text(&mut repo.app).as_deref(), Some("before after"));
}

/// AC-FILES-24: `n` goes to a box that is closed and not saved too, wherever its file is.
#[test]
fn the_next_comment_may_be_one_that_is_not_saved() {
    let mut repo = writing();
    repo.app.driver.type_text("words").keys("escape");
    repo_git(
        &repo,
        &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "done"],
    );
    repo.wait("nothing changed", |a| files(a, |files| files.list.files().is_empty()));
    act(&mut repo, |files, now| assert!(files.step_comment(true, now)));
    assert!(on(&mut repo.app, &Page::File("a.txt".to_owned())));
    repo.app.driver.keys("enter").type_text(" more");
    assert_eq!(text(&mut repo.app).as_deref(), Some("words more"));
}

/// The connection to the server he looks at is lost while he writes. `Try now` is no way to go anywhere: the page, the box
/// and the keyboard stay.
#[test]
fn try_now_leaves_him_where_he_writes() {
    let home = Home::new();
    untimed(|| home.start_core());
    let dir = home.root.join("fakehome").join("work");
    std::fs::create_dir_all(&dir).expect("the folder");
    std::fs::write(dir.join("a.txt"), "one\n").expect("a file");
    git(&home, &dir, &["init", "-q", "-b", "main"]);
    git(&home, &dir, &["add", "."]);
    git(&home, &dir, &["commit", "-qm", "first"]);
    std::fs::write(dir.join("a.txt"), "two\n").expect("a change");
    home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]);
    let mut launch = home.spec().launch.expect("a launch");
    launch.zookeepr = None;
    let servers = "[servers.build]\ndestination = \"build\"\nname = \"Build box\"\n";
    let app = crate::servers::App::launching(servers, Vec::new(), move |_| launch.clone());
    let crate::servers::App { d, root, _home, .. } = app;
    let mut app = App {
        driver: d,
        root,
        cores: Vec::new(),
    };
    app.driver.click("rail.env:ssh:build");
    app.wait("the worktree", |a| {
        a.read(|r, cx| r.selected_env() == Some("ssh:build") && r.files_hub().read(cx).place().is_some())
    });
    app.driver.keys("ctrl-shift-.");
    app.wait("the diff", |a| {
        files(a, |files| {
            files.changes.blocks.first().is_some_and(|block| block.doc.is_some())
        })
    });
    app.driver.keys("n c").type_text("before ");

    home.cli(&["core", "stop"], &[]);
    app.wait("the loss", |a| {
        a.banner().is_some_and(|banner| {
            banner
                .actions()
                .iter()
                .any(|act| act == "Try now" || act == "Start again")
        })
    });
    app.driver.type_text("during ");
    let act = app.banner().expect("the banner").actions()[0].clone();
    app.driver.click(&format!("term.banner.action:{act}"));
    assert!(app.read(|r, _| r.files_page_shown()), "the page went");
    app.driver.type_text("after");
    assert_eq!(text(&mut app).as_deref(), Some("before during after"));
}
