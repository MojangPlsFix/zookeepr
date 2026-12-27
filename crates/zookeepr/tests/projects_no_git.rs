//! Git is no prerequisite (user, 2026-12-27; AC-PROJ-36, AC-GIT-05): a machine without git, one whose git is too old or was
//! removed, and folders that become git projects by themselves, against a real daemon.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::Path;

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The refusal `code`, which says what to do in words and nothing the system said.
#[track_caller]
fn refused(inst: &Instance, args: &[&str], code: &str) {
    let err = inst.cli().args(args.iter().copied()).run().assert_err(code).clone();
    let text = err.to_string();
    assert!(!text.contains("os error") && !text.contains("cannot start"), "{text}");
    assert!(err["hint"].as_str().is_some_and(|hint| hint.contains("git")), "{text}");
}

#[track_caller]
fn add(inst: &Instance, dir: &Path) -> Value {
    ok(inst, &["project", "add", &s(dir)])
}

fn project(inst: &Instance, name: &str) -> Value {
    let list = ok(inst, &["project", "list"]);
    let found = list.as_array().expect("a list").iter().find(|p| p["name"] == name);
    found.unwrap_or_else(|| panic!("{name} in {list}")).clone()
}

#[test]
fn a_folder_is_added_without_git_as_easily_as_any_project() {
    let inst = git_fixture::serve(Instance::builder().without_git());
    let home = inst.path("home");
    let p = add(&inst, &home);
    assert_eq!(
        (&p["kind"], &p["root"], &p["waits_for"], &p["name"]),
        (&json!("folder"), &json!(s(&home)), &json!("repository"), &json!("home"))
    );
    assert_eq!(add(&inst, &home)["id"], p["id"], "the same project again");
    let made = ok(&inst, &["terminal", "new", "--cwd", &s(&home)]);
    assert!(made["id"].is_string(), "{made}");
    refused(&inst, &["worktree", "create", "x", "--project", "home"], "not_a_repo");
}

#[test]
fn a_repository_without_git_is_a_folder_until_git_is_installed() {
    let inst = git_fixture::serve(Instance::builder().without_git());
    let repo = Repo::new(&inst.path("t"));
    let linked = inst.path("t").join("linked");
    repo.linked(&linked, "feat");
    let other = Repo::at(&inst.path("t2"), "kept");
    // The Windows git a distro finds on its PATH is not used there.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = inst.path("gitbin/git.exe");
        fs::write(&exe, "#!/bin/sh\n: > \"$ZOOKEEPR_HOME/ran-git-exe\"\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let p = add(&inst, &repo.root);
    assert_eq!((&p["kind"], &p["waits_for"]), (&json!("folder"), &json!("git")));
    let sub = repo.root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    for inside in [&sub, &linked] {
        assert_eq!(add(&inst, inside)["id"], p["id"], "{}", inside.display());
    }
    refused(&inst, &["worktree", "create", "x", "--project", "app"], "git_missing");
    let tab = ok(&inst, &["terminal", "new", "--cwd", &s(&repo.root)]);
    let kept = ok(&inst, &["project", "add", "--folder", &s(&other.root)]);
    assert_eq!(kept.get("waits_for"), None, "a folder because the user said so");
    assert!(!inst.path("ran-git-exe").exists());

    inst.install_git();
    let made = ok(&inst, &["worktree", "create", "x", "--project", "app"]);
    assert_eq!(made["created"], true);
    let now = project(&inst, "app");
    assert_eq!(
        (&now["id"], &now["kind"], &now["default_branch"], now.get("waits_for")),
        (&p["id"], &json!("git"), &json!("main"), None)
    );
    let terminals = ok(&inst, &["terminal", "list", "--project", "app"]).to_string();
    assert!(terminals.contains(tab["id"].as_str().unwrap()), "{terminals}");
    ok(&inst, &["worktree", "list", "--refresh"]);
    assert_eq!(project(&inst, "kept")["kind"], "folder");
}

#[test]
fn a_folder_becomes_a_git_project_after_git_init_in_its_terminal() {
    let inst = git_fixture::serve(Instance::builder().git_shim());
    let base = inst.path("t");
    let notes = base.join("notes");
    fs::create_dir_all(&notes).unwrap();
    ok(&inst, &["project", "add", "--folder", &s(&notes)]);
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok("app.view", json!({"visible": true, "focused": true}));
    git_fixture::git(&base, &notes, &["init", "-q"]);
    assert_eq!(project(&inst, "notes")["kind"], "folder", "nobody told the core");
    let emit = s(&inst.helper("zk-emit"));
    app.terminal(&[&emit, "--text", "\\e]133;D;0\\x07"], Some(&notes));
    app.until("the project is one of git's", |app| {
        app.events.iter().any(|e| {
            let e = serde_json::to_value(e).unwrap();
            e["ev"] == "upsert" && e["value"]["name"] == "notes" && e["value"]["kind"] == "git"
        })
    });
}

#[test]
fn a_git_project_stays_when_git_is_removed() {
    let inst = git_fixture::serve(Instance::builder().without_git());
    inst.install_git();
    let repo = Repo::new(&inst.path("t"));
    repo.linked(&inst.path("t").join("linked"), "feat");
    assert_eq!(add(&inst, &repo.root)["kind"], "git");
    let git = inst.path("gitbin").join(format!("git{}", std::env::consts::EXE_SUFFIX));
    // Windows deletes no program that runs, and the refresh after the add runs git.
    wait_for("git's end", PATIENCE, || fs::remove_file(&git).ok());
    refused(&inst, &["worktree", "create", "x", "--project", "app"], "git_missing");
    let linked = s(&inst.path("t").join("linked"));
    refused(&inst, &["worktree", "remove", &linked], "git_missing");
    let list = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
}

/// What git 2.25 answers: it prints the option it does not know.
#[cfg(unix)]
#[test]
fn with_an_old_git_a_repository_is_a_folder() {
    use std::os::unix::fs::PermissionsExt;
    let inst = git_fixture::serve(Instance::builder().without_git());
    let repo = Repo::new(&inst.path("t"));
    let git = inst.path("gitbin/git");
    let answer = format!("--path-format=absolute\n{}\n.git\nfalse", repo.root.display());
    fs::write(&git, format!("#!/bin/sh\necho '{answer}'\n")).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let p = add(&inst, &repo.root);
    assert_eq!((&p["kind"], &p["waits_for"]), (&json!("folder"), &json!("newer_git")));
    refused(&inst, &["worktree", "create", "x", "--project", "app"], "git_too_old");
    inst.install_git();
    let mut app = TestApp::connect(&inst);
    app.ok("app.view", json!({"visible": true, "focused": true}));
    wait_for("the git project", PATIENCE, || {
        (project(&inst, "app")["kind"] == "git").then_some(())
    });
}

/// Settings kept in a repository of the home folder make no git project of all of home when a folder in it is added.
#[test]
fn a_folder_in_a_home_that_is_a_repository_is_itself() {
    for builder in [Instance::builder().git_shim(), Instance::builder().without_git()] {
        let inst = git_fixture::serve(builder);
        let (home, notes) = (inst.path("home"), inst.path("home").join("notes"));
        fs::create_dir_all(&notes).unwrap();
        git_fixture::git(&home, &home, &["init", "-q"]);
        let git = inst
            .path("gitbin")
            .join(format!("git{}", std::env::consts::EXE_SUFFIX))
            .exists();
        if git {
            inst.cli()
                .args(["project", "add", &s(&notes)])
                .run()
                .assert_err("not_a_repo");
        } else {
            assert_eq!(add(&inst, &notes)["root"], json!(s(&notes)));
        }
        assert_eq!(add(&inst, &home)["root"], json!(s(&home)));
    }
}
