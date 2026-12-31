//! The changed files as a tree under their folders and as a list, by pointer and by keys; and what the bar over the changes
//! keeps in a narrow window.

use zookeepr_app::vm::files::state::Page;

use super::live::{Repo, git};
use super::rendered::write;
use crate::menus;

const FILES: [(&str, &str); 6] = [
    ("app/src/ui/files/rows.rs", "one\n"),
    ("app/src/ui/rows.rs", "one\ntwo\n"),
    ("app/src/vm/rows.rs", "one\n"),
    ("app/Zed.toml", "one\n"),
    ("app/build.rs", "one\n"),
    ("docs/guide/start.md", "one\n"),
];

/// A repository in which [`FILES`] are new, beside `a.txt` and `src/b.txt`, which changed.
fn start() -> Repo {
    let mut repo = Repo::start(true);
    write(&repo, &FILES);
    repo.refresh();
    repo.changes();
    repo.wait("the new files", |a| {
        a.driver.layout().has_id("changes.row:unstaged/app/Zed.toml")
    });
    repo
}

/// The rows from the top, without what they all begin with.
fn rows(repo: &mut Repo) -> Vec<String> {
    let shot = repo.app.driver.layout();
    let mut rows = shot.ids_matching("changes.row:");
    rows.retain(|row| !row.id.ends_with(".stage") && !row.id.ends_with(".unstage") && !row.id.ends_with(".more"));
    rows.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    let name = |id: &str| id.trim_start_matches("changes.row:").replace("unstaged/", "");
    rows.iter().map(|row| name(&row.id)).collect()
}

fn staged(repo: &Repo) -> Vec<String> {
    let told = git(&repo.home, &repo.dir, &["diff", "--cached", "--name-only"]);
    told.lines().map(str::to_owned).collect()
}

const TREE: [&str; 14] = [
    "app/",
    "app/src/",
    "app/src/ui/",
    "app/src/ui/files/",
    "app/src/ui/files/rows.rs",
    "app/src/ui/rows.rs",
    "app/src/vm/",
    "app/src/vm/rows.rs",
    "app/build.rs",
    "app/Zed.toml",
    "docs/guide/",
    "docs/guide/start.md",
    "src/",
    "src/b.txt",
];

/// AC-FILES-96: folders stand in each other with the names they have there, one that holds nothing but a folder shares its
/// row, and by pointer a folder folds, is staged with all below it and has its menu.
#[test]
fn the_changes_stand_as_a_tree() {
    let mut repo = start();
    assert_eq!(rows(&mut repo)[..14], TREE);
    let told = repo.app.driver.text_dump();
    assert!(
        told.has("docs/guide") && !told.has("app/src"),
        "only what holds one folder"
    );
    let shot = repo.app.driver.layout();
    let left = |id: &str| shot.bounds_of(&format!("changes.row:unstaged/{id}")).x;
    assert_eq!(
        left("app/"),
        left("app/src/ui/files/"),
        "the rows are as wide as the sidebar"
    );

    repo.app.driver.click("changes.row:unstaged/app/src/ui/");
    let folded = rows(&mut repo);
    assert_eq!(folded[..4], ["app/", "app/src/", "app/src/ui/", "app/src/vm/"]);
    repo.app.driver.hover("changes.row:unstaged/app/src/ui/");
    repo.app.driver.click("changes.row:unstaged/app/src/ui/.stage");
    repo.wait("the staged folder", |a| {
        a.driver.layout().has_id("changes.row:staged/app/src/ui/rows.rs")
    });
    assert_eq!(staged(&repo), ["app/src/ui/files/rows.rs", "app/src/ui/rows.rs"]);

    // The menu is of the group the row is in: this folder stands in both.
    repo.app.driver.right_click("changes.row:staged/app/src/ui/");
    let titles = menus::titles(&mut repo.app.driver);
    assert!(titles.iter().any(|title| title == "Unstage"), "{titles:?}");
    assert!(
        !titles.iter().any(|title| title == "Stage" || title == "Open"),
        "{titles:?}"
    );
    menus::choose(&mut repo.app.driver, "changes.unstage");
    repo.wait("nothing staged", |a| {
        a.driver.layout().ids_matching("changes.row:staged").is_empty()
    });
    assert_eq!(staged(&repo), Vec::<String>::new());
}

/// AC-FILES-96: the same by keys: into a folder and out of it, folded, staged and taken back with what is below it.
#[test]
fn the_tree_of_changes_is_used_with_the_keys() {
    let mut repo = start();
    // On the first file; to the folders around it, the outermost folded and opened again, and into it.
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g home");
    let on = |repo: &mut Repo| {
        let shot = repo.app.driver.layout();
        shot.focus().unwrap_or_default().replace("changes.row:unstaged/", "")
    };
    assert_eq!(on(&mut repo), "app/");
    for (keys, to) in [
        ("right", "app/src/"),
        ("right right", "app/src/ui/files/"),
        ("down", "app/src/ui/files/rows.rs"),
        ("left", "app/src/ui/files/"),
        ("left left", "app/src/ui/"),
        ("left left", "app/src/"),
    ] {
        repo.app.driver.keys(keys);
        assert_eq!(on(&mut repo), to, "{keys}");
    }
    assert!(
        !rows(&mut repo).contains(&"app/src/ui/rows.rs".to_owned()),
        "folded by the keys"
    );
    repo.app.driver.keys("+");
    repo.wait("the staged folder", |a| {
        a.driver.layout().has_id("changes.row:staged/app/src/vm/rows.rs")
    });
    assert_eq!(staged(&repo).len(), 3, "also what is folded");
    // The next key is about what was below it, not about a row that moved there.
    assert_eq!(on(&mut repo), "app/build.rs");
    repo.app.driver.keys("space");
    repo.wait("the next file", |a| {
        a.driver.layout().has_id("changes.row:staged/app/build.rs")
    });
    assert_eq!((staged(&repo).len(), on(&mut repo)), (4, "app/Zed.toml".to_owned()));
}

/// AC-FILES-97: the list has a file in each row, in the order of the tree, and behind its name as much of its folder as tells
/// it from the others. The menu at the head and the palette choose; the check is at what is in force, and it is kept.
#[test]
fn the_changes_stand_as_a_list() {
    let mut repo = start();
    let page = |repo: &mut Repo| {
        repo.app.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            files
                .changes
                .blocks
                .iter()
                .map(|block| format!("{:?}", block.key))
                .collect::<Vec<_>>()
        })
    };
    let before = page(&mut repo);
    repo.app.driver.click("changes.menu");
    assert_eq!(menus::titles(&mut repo.app.driver), ["Show as list", "Show as tree"]);
    let shot = repo.app.driver.layout();
    assert!(shot.has_id("menu.row.check:changes.as_tree") && !shot.has_id("menu.row.check:changes.as_list"));
    // The one in force is marked; the row above it is the other.
    repo.app.driver.keys("up enter");
    let listed = rows(&mut repo);
    let files: Vec<&str> = TREE.iter().copied().filter(|row| !row.ends_with('/')).collect();
    assert_eq!(listed[..8], [files, vec!["a.txt"]].concat());
    let told = repo.app.driver.text_dump();
    for folder in ["…/ui/files", "…/src/ui", "…/src/vm", "docs/guide"] {
        assert!(told.has(folder), "{folder}");
    }
    assert_eq!(page(&mut repo), before, "one order");
    assert!(repo.app.read(|r, _| r.ui_state().files.as_list));

    // In every worktree, and what an agent or a branch brings later.
    write(&repo, &[("app/src/ui/new.rs", "x\n")]);
    repo.refresh();
    repo.wait("the new file", |a| {
        a.driver.layout().has_id("changes.row:unstaged/app/src/ui/new.rs")
    });
    assert!(!rows(&mut repo).iter().any(|row| row.ends_with('/')));

    repo.app.driver.click("changes.row:unstaged/app/src/vm/rows.rs");
    repo.wait("the page", |_| true);
    assert_eq!(repo.page(), Some(Page::Changes));
    repo.app
        .driver
        .keys("ctrl-shift-p")
        .type_text("changes as tree")
        .keys("enter");
    let tree = rows(&mut repo);
    assert!(tree.contains(&"app/src/vm/".to_owned()), "{tree:?}");
    assert!(!repo.app.read(|r, _| r.ui_state().files.as_list));
}

/// AC-FILES-97: the list stays whatever is compared, whoever chose that, and after the core was away.
#[test]
fn the_list_stays_whatever_is_compared() {
    let mut repo = Repo::start(true);
    write(&repo, &FILES);
    for args in [
        &["branch", "topic"][..],
        &["checkout", "-q", "-b", "work"],
        &["add", "app"],
        &["commit", "-qm", "the app"],
    ] {
        git(&repo.home, &repo.dir, args);
    }
    let path = repo.dir.to_str().expect("UTF-8").to_owned();
    let made = repo.home.cli(&["terminal", "new", "--cwd", &path], &[]);
    let terminal = made["id"].as_str().expect("an id").to_owned();
    repo.app.wait("the tab", |a| a.read(|r, _| r.active_tab().is_some()));
    repo.refresh();
    repo.changes();
    repo.wait("the usual branch", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().base() == Some("main"))
    });
    repo.app.driver.click("changes.menu").click("menu.row:changes.as_list");

    let listed = |repo: &mut Repo, when: &str, file: &str| {
        let row = format!("changes.row:{file}");
        repo.wait(when, |a| a.driver.layout().has_id(&row));
        let folders: Vec<String> = rows(repo).into_iter().filter(|row| row.ends_with('/')).collect();
        assert_eq!(folders, Vec::<String>::new(), "{when}");
    };
    listed(&mut repo, "at first", "unstaged/docs/guide/start.md");
    repo.app.driver.click("changes.against");
    listed(&mut repo, "against main", "branch/app/build.rs");
    repo.app.driver.click("changes.against").click("menu.row:base:topic");
    listed(&mut repo, "against another branch", "branch/app/build.rs");
    repo.app.driver.click("changes.not_committed");
    listed(&mut repo, "not committed", "unstaged/docs/guide/start.md");
    let said = repo.run(&terminal, &["changes", "open", "--against", "main", "--focus"]);
    assert_eq!(said["ok"], serde_json::json!(true), "{said}");
    listed(&mut repo, "as an agent compares", "branch/app/build.rs");

    repo.home.cli(&["core", "stop"], &[]);
    repo.app.wait("the loss", |a| {
        a.banner().is_some_and(|banner| !banner.actions().is_empty())
    });
    let act = repo.app.banner().expect("the banner").actions()[0].clone();
    repo.app.driver.click(&format!("term.banner.action:{act}"));
    write(&repo, &[("app/late.rs", "x\n")]);
    listed(&mut repo, "after a lost link", "branch/app/late.rs");
}

/// AC-FILES-07: in a narrow window the number of files gives way, then the lines; every button stays whole.
#[test]
fn the_bar_over_the_changes_keeps_its_buttons() {
    let mut repo = start();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the page", |_| true);
    let mut seen = Vec::new();
    for width in (900..=1500).rev().step_by(20) {
        crate::narrow::resize_to(&mut repo.app.driver, (width as f32, 600.0));
        repo.app
            .wait("the layout", |a| a.read(|r, cx| r.files_hub().read(cx).at_rest()));
        let shot = repo.app.driver.layout();
        if !shot.has_id("page.menu") {
            continue;
        }
        let (menu, page) = (shot.bounds_of("page.menu"), shot.bounds_of("page"));
        assert!(
            menu.right() <= page.right() && menu.w == 24.0,
            "{width}: {menu:?} {page:?}"
        );
        let here = (shot.has_id("page.count"), shot.has_id("page.lines"));
        assert!(here != (true, false), "{width}: the lines went first");
        if seen.last() != Some(&here) {
            seen.push(here);
        }
    }
    assert_eq!(seen[0], (true, true));
    assert!(seen.contains(&(false, true)), "{seen:?}");
}

/// AC-FILES-39: the second press of a double click on `+` takes nothing back, however late it comes.
#[test]
fn a_slow_double_click_stages_once() {
    let mut repo = start();
    repo.app.driver.hover("changes.row:unstaged/a.txt");
    repo.app.driver.layout();
    let at = repo
        .app
        .driver
        .layout()
        .bounds_of("changes.row:unstaged/a.txt.stage")
        .center();
    repo.app.driver.click_at(at);
    repo.wait("the staged file", |a| {
        a.driver.layout().has_id("changes.row:staged/a.txt")
    });
    repo.app.driver.advance(std::time::Duration::from_millis(700));
    // Wherever the `−` of the same file is by now.
    repo.app.driver.hover("changes.row:staged/a.txt");
    let minus = repo
        .app
        .driver
        .layout()
        .bounds_of("changes.row:staged/a.txt.unstage")
        .center();
    repo.app.driver.second_click_at(minus);
    repo.wait("git", |_| true);
    // The core answers in order: what was asked for before is in the list with the new file.
    write(&repo, &[("later.txt", "x\n")]);
    repo.refresh();
    repo.wait("the new file", |a| {
        a.driver.layout().has_id("changes.row:unstaged/later.txt")
    });
    assert_eq!(staged(&repo), ["a.txt"]);
    repo.app.driver.click_at(minus);
    repo.wait("a press of its own", |a| {
        !a.driver.layout().has_id("changes.row:staged/a.txt")
    });
}
