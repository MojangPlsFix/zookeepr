//! AC-WT-08 against a real core: a branch checked out in a worktree that zookeepr has not listed (made with plain
//! `git worktree add` after the project was added) is offered as `Open worktree`; Enter adds that worktree to the
//! project and makes it current, and creates nothing.

use super::{add_project, git, listed, palette_of};
use crate::conn::{App, Home};

#[test]
fn ac_wt_08_an_unknown_checkout_is_added_and_opened() {
    let mut home = Home::new();
    let fake = home.root.join("fakehome");
    let repo = fake.join("app");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&repo, &["branch", "feat/login"]);
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &repo);
    // Added while the core's first status refresh may still be listing: a listing that catches git's `initializing`
    // lock is re-read by the core, so the row and the opened worktree carry the branch either way.
    let checkout = fake.join("app-login");
    git(
        &repo,
        &["worktree", "add", "-q", &checkout.to_string_lossy(), "feat/login"],
    );
    let worktrees = |a: &mut App| {
        a.read(|r, cx| {
            r.projects()
                .read(cx)
                .tree()
                .worktrees()
                .iter()
                .map(|w| w.branch.clone().unwrap_or_default())
                .collect::<Vec<_>>()
        })
    };
    assert!(!worktrees(&mut app).iter().any(|b| b == "feat/login"), "not listed yet");

    app.driver.keys("ctrl-shift-n");
    app.driver.type_text("feat/login");
    app.wait("the checked-out branch", |a| {
        palette_of(a).is_some_and(|p| {
            p.selected().is_some_and(|i| {
                i.id == "branch:feat/login" && i.end.as_deref() == Some(zookeepr_app::vm::new_worktree::OPEN_WORKTREE)
            })
        })
    });
    let rows = listed(&mut app);
    assert!(
        !rows.iter().any(|r| r.starts_with("create")),
        "no Create rows: {rows:?}"
    );
    app.driver.keys("enter");
    assert!(palette_of(&mut app).is_none());
    app.wait("the worktree added", |a| worktrees(a).iter().any(|b| b == "feat/login"));
    app.wait("the worktree current", |a| {
        a.read(|r, cx| {
            r.projects()
                .read(cx)
                .tree()
                .selected()
                .is_some_and(|w| w.branch.as_deref() == Some("feat/login"))
        })
    });
    // Nothing was created: git still has the main checkout and the one added by hand.
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .expect("git worktree list");
    let listed = String::from_utf8_lossy(&out.stdout).matches("worktree ").count();
    assert_eq!(listed, 2, "{}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(worktrees(&mut app).len(), 2);
}
