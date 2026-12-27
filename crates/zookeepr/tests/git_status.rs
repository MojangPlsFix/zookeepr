//! Real git in temp repos through the daemon (M2.G6; AC-GIT-10): `worktree list --refresh` reports upstream-only
//! ahead/behind and the dirty counts, a worktree without an upstream and a detached HEAD, and never runs
//! `rev-list --left-right` or `config`; worktrees added, removed, locked, made prunable or dirtied with plain git
//! are listed as git lists them, the main checkout first and new ones appended.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;

use git_fixture::{Repo, git, s, subcommand};
use serde_json::{Value, json};
use zookeepr_testkit::{Instance, TestApp};

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn refresh(inst: &Instance) -> Vec<Value> {
    ok(inst, &["worktree", "list", "--refresh", "--project", "app"])
        .as_array()
        .unwrap()
        .clone()
}

fn find<'a>(list: &'a [Value], path: &std::path::Path) -> &'a Value {
    list.iter()
        .find(|w| w["path"] == s(path))
        .unwrap_or_else(|| panic!("{} not listed: {list:?}", path.display()))
}

#[test]
fn status_ahead_behind_dirty_upstream_only() {
    // AC-GIT-10.
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let wts = repo.root.parent().unwrap().join("app.worktrees");
    let x = wts.join("x");
    repo.git(
        &repo.root,
        &["worktree", "add", "-q", "-b", "feat/x", &s(&x), "origin/main"],
    );
    repo.git(&x, &["push", "-q", "-u", "origin", "feat/x"]);
    // Another clone adds 1 commit to origin/feat/x and 3 to origin/main.
    let other = repo.base.join("other");
    git(&repo.base, &repo.base, &["clone", "-q", "origin.git", &s(&other)]);
    repo.git(&other, &["checkout", "-q", "feat/x"]);
    repo.commit(&other, "up.txt");
    repo.git(&other, &["push", "-q", "origin", "feat/x"]);
    repo.git(&other, &["checkout", "-q", "main"]);
    for n in 0..3 {
        repo.commit(&other, &format!("m{n}.txt"));
    }
    repo.git(&other, &["push", "-q", "origin", "main"]);
    repo.git(&x, &["fetch", "-q", "origin"]);
    repo.commit(&x, "l1.txt");
    repo.commit(&x, "l2.txt");
    fs::write(x.join("f.txt"), "unstaged\n").unwrap();
    fs::write(x.join("staged.txt"), "staged\n").unwrap();
    repo.git(&x, &["add", "staged.txt"]);
    fs::write(x.join("loose.txt"), "untracked\n").unwrap();
    let lone = wts.join("lone");
    repo.linked(&lone, "lone");
    let det = wts.join("det");
    repo.git(&repo.root, &["worktree", "add", "-q", "--detach", &s(&det)]);
    let sha = repo.git(&det, &["rev-parse", "HEAD"]).trim().to_owned();
    let config = repo.root.join(".git").join("config");
    let config_before = fs::read(&config).unwrap();

    ok(&inst, &["project", "add", &s(&repo.root)]);
    let list = refresh(&inst);
    let wt = find(&list, &x);
    let status = &wt["status"];
    assert_eq!(
        (
            &status["upstream"],
            &status["ahead"],
            &status["behind"],
            &status["staged"],
            &status["unstaged"],
            &status["untracked"],
            &status["conflicted"]
        ),
        (
            &json!("origin/feat/x"),
            &json!(2),
            &json!(1),
            &json!(1),
            &json!(1),
            &json!(1),
            &json!(0)
        ),
        "{wt}"
    );
    assert!(status["age_ms"].as_u64().unwrap() < 1000, "{status}");
    for key in ["base", "base_ahead", "base_behind"] {
        assert!(wt.get(key).is_none() && status.get(key).is_none(), "{key} in {wt}");
    }
    let lone = &find(&list, &lone)["status"];
    assert_eq!(
        (&lone["upstream"], &lone["ahead"], &lone["behind"]),
        (&json!(null), &json!(0), &json!(0))
    );
    let det = find(&list, &det);
    assert_eq!((&det["branch"], &det["detached"]), (&json!(null), &json!(sha)));
    for line in inst.git_shim_log() {
        let argv = line["argv"].to_string();
        assert!(
            subcommand(&line) != "config" && !argv.contains("--left-right"),
            "{line}"
        );
    }
    assert_eq!(
        fs::read(&config).unwrap(),
        config_before,
        ".git/config is byte-identical"
    );
}

#[test]
fn worktree_list_follows_plain_git() {
    // M2.G6: add, list and remove worktrees; dirty, locked and detached HEAD; prunable.
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let wts = repo.root.parent().unwrap().join("app.worktrees");
    let (a, b, c, d) = (wts.join("a"), wts.join("b"), wts.join("c"), wts.join("d"));
    ok(&inst, &["project", "add", &s(&repo.root)]);
    let paths =
        |list: &[Value]| -> Vec<String> { list.iter().map(|w| w["path"].as_str().unwrap().to_owned()).collect() };
    let main = refresh(&inst);
    assert_eq!(paths(&main), [s(&repo.root)]);
    assert_eq!((&main[0]["main"], &main[0]["branch"]), (&json!(true), &json!("main")));

    repo.linked(&a, "feat/a");
    repo.git(&repo.root, &["worktree", "add", "-q", "--detach", &s(&b)]);
    repo.linked(&c, "feat/c");
    repo.git(&repo.root, &["worktree", "lock", "--reason", "on usb", &s(&c)]);
    fs::write(a.join("f.txt"), "dirty\n").unwrap();
    fs::write(a.join("new.txt"), "loose\n").unwrap();
    let list = refresh(&inst);
    assert_eq!(paths(&list), [s(&repo.root), s(&a), s(&b), s(&c)]);
    assert!(list[1..].iter().all(|w| w["main"] == false));
    let wa = find(&list, &a);
    assert_eq!(wa["branch"], "feat/a");
    assert_eq!(
        (
            &wa["status"]["unstaged"],
            &wa["status"]["untracked"],
            &wa["status"]["staged"]
        ),
        (&json!(1), &json!(1), &json!(0))
    );
    let wb = find(&list, &b);
    assert_eq!(wb["branch"], json!(null));
    assert_eq!(wb["detached"].as_str().unwrap().len(), 40);
    assert_eq!(find(&list, &c)["locked"], "on usb");
    assert!(find(&list, &a).get("locked").is_none());

    // Removed with plain git: dropped. A deleted directory: listed as prunable, without a status.
    repo.git(&repo.root, &["worktree", "remove", "--force", &s(&a)]);
    repo.git(&repo.root, &["worktree", "unlock", &s(&c)]);
    fs::remove_dir_all(&c).unwrap();
    repo.linked(&d, "feat/d");
    let list = refresh(&inst);
    assert_eq!(
        paths(&list),
        [s(&repo.root), s(&b), s(&c), s(&d)],
        "a new one is appended"
    );
    let wc = find(&list, &c);
    assert!(wc["prunable"].is_string(), "{wc}");
    assert_eq!(wc["status"], json!(null));
    assert!(find(&list, &d)["status"].is_object());
}

/// A program a repository's configuration names does not run by itself: the status refresh asks git to leave it be.
#[cfg(unix)]
#[test]
fn a_refresh_runs_no_program_of_the_repositorys() {
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let ran = repo.base.join("ran");
    let hook = repo.base.join("monitor.sh");
    fs::write(&hook, format!("#!/bin/sh\n: > '{}'\n", ran.display())).unwrap();
    fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    repo.git(&repo.root, &["config", "core.fsmonitor", &s(&hook)]);
    ok(&inst, &["project", "add", &s(&repo.root)]);
    fs::write(repo.root.join("new.txt"), "x").unwrap();
    refresh(&inst);
    assert!(!ran.exists(), "the repository's fsmonitor program ran");
}

#[test]
fn a_cut_off_listing_changes_nothing() {
    // AC-GIT-07: git's listing passes the output cap inside its second record.
    let inst = git_fixture::serve(Instance::builder().git_shim().bootstrap_env("SHIM_BLOAT", "bloat"));
    let repo = Repo::new(&inst.path("t"));
    let linked = repo.root.parent().unwrap().join("app.worktrees").join("a");
    repo.linked(&linked, "feat/a");
    ok(&inst, &["project", "add", &s(&repo.root)]);
    let before = refresh(&inst);
    assert_eq!(before.len(), 2);
    let mut app = TestApp::connect(&inst);
    let term = app.terminal(&[&s(&inst.helper("zk-test-block"))], Some(&linked));

    fs::write(inst.path("bloat"), "list\n").unwrap();
    let during = refresh(&inst);
    assert_eq!(during.len(), 2, "no worktree appears or goes: {during:?}");
    assert_eq!(find(&during, &linked)["id"], find(&before, &linked)["id"]);
    let terminals = app.ok("terminal.list", json!({})).to_string();
    assert!(terminals.contains(&term), "its terminal stays: {terminals}");
    assert!(
        inst.core_log().contains("git worktree list failed"),
        "{}",
        inst.core_log()
    );

    fs::remove_file(inst.path("bloat")).unwrap();
    repo.git(&repo.root, &["worktree", "lock", "--reason", "back", &s(&linked)]);
    assert_eq!(
        find(&refresh(&inst), &linked)["locked"],
        "back",
        "whole listings apply again"
    );
}
