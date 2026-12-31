//! AC-STATE-29 against a real core on a machine without git: `Add project…` adds the home folder and a repository with one
//! Enter each, nothing offers a worktree there, and nothing shows what the system said.

use super::{add_project, git, listed, palette_of, with_root};
use crate::conn::{App, Home};

fn notice(app: &mut App) -> Option<String> {
    app.read(|r, _| r.notice().map(|n| n.text.clone()))
}

/// The actions of the current project's `⋯`.
fn row_menu(app: &mut App) -> Vec<String> {
    let id = app.read(|r, cx| {
        let tree = r.projects().read(cx).tree();
        tree.selected().expect("a worktree").project.as_str().to_owned()
    });
    let row = format!("panel.tree.row:{id}");
    app.driver.right_click(&row);
    let actions = listed(app);
    app.driver.keys("escape").hover(&row);
    let shot = app.driver.capture();
    assert!(shot.has_id(&format!("panel.tree.row.actions.more:{id}")));
    shot.assert_absent(&format!("panel.tree.row.actions.add:{id}"));
    actions
}

#[test]
fn ac_state_29_a_machine_without_git_takes_every_folder() {
    let mut home = Home::new();
    let fake = home.root.join("fakehome");
    let repo = fake.join("app");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    // Not from the app: a core started on Linux gets no `PATH` of its.
    let path = if cfg!(windows) {
        r"C:\Windows\System32"
    } else {
        "/nowhere"
    };
    let bootstrap = zookeepr_testkit::instance::render_bootstrap(&[("PATH".to_owned(), path.to_owned())]);
    std::fs::create_dir_all(home.root.join("test")).expect("test dir");
    std::fs::write(home.root.join("test").join("bootstrap.toml"), bootstrap).expect("bootstrap.toml");
    // Nor from the login shell, whose own begins with the system's.
    std::fs::write(fake.join(".profile"), format!("PATH={path}\n")).expect(".profile");
    let mut app = App::open(&home);
    app.connected(&mut home);

    add_project(&mut app, std::path::Path::new("~"));
    assert!(palette_of(&mut app).is_none(), "one Enter");
    assert_eq!(notice(&mut app), None, "a folder is a project like any other");
    app.new_tab_and_run("echo ready", "ready");
    assert!(!row_menu(&mut app).iter().any(|id| id == "worktree.create"));
    app.driver.keys("ctrl-shift-n");
    assert!(palette_of(&mut app).is_none());
    let why = notice(&mut app).expect("why there is no worktree");
    assert!(why.contains("without a git repository"), "{why}");

    add_project(&mut app, &repo);
    let calm = "app was added as a folder: git is not installed there. Worktrees need it.";
    app.wait("the notice", |a| notice(a).as_deref() == Some(calm));
    with_root(&mut app, |r, w, cx| r.hand(cx).run_action("worktree.create", w, cx));
    let why = notice(&mut app).expect("why there is no worktree");
    assert_eq!(why, "No worktrees in app yet: git is not installed there.");
}
