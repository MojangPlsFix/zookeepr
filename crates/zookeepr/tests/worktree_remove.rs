//! `worktree remove` against real git and a real daemon (M2.P6; D35): the guards without side effects
//! (AC-WTREE-19), `--force` and ignored files (20), terminals closed before git removes (21), the kept branch and
//! its unpushed warning (22), the safe `--delete-branch` (23), a leftover directory reported once (24) and no
//! automatic cleanup (25). The daemon's `git` is the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::{Path, PathBuf};

use git_fixture::{Repo, git_command, output, s, subcommand, tree_digest};
use serde_json::{Value, json};
use zookeepr_testkit::procs;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

/// The fixture added as project `app`, with a worktree on a new branch `feat/x` created by zookeepr.
fn setup(inst: &Instance, branch: &str) -> (Repo, PathBuf, String) {
    let repo = Repo::new(&inst.path("t"));
    ok(inst, &["project", "add", &s(&repo.root)]);
    let made = ok(inst, &["worktree", "create", branch, "--project", "app"]);
    let path = PathBuf::from(made["worktree"]["path"].as_str().unwrap());
    (repo, path, made["worktree"]["id"].as_str().unwrap().to_owned())
}

/// The `zk-test-block` processes of this instance.
fn blockers(inst: &Instance) -> usize {
    procs::scan(inst.base(), false)
        .iter()
        .filter(|p| p.cmdline.contains("zk-test-block") && procs::alive(p.pid, p.stat.start))
        .count()
}

fn has_run(line: &Value, words: &[&str]) -> bool {
    let argv: Vec<&str> = line["argv"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    argv.windows(words.len()).any(|w| w == words)
}

fn calls(inst: &Instance, sub: &str) -> Vec<Value> {
    inst.git_shim_log()
        .into_iter()
        .filter(|l| subcommand(l) == sub)
        .collect()
}

/// What a refusal must leave as it was.
fn snapshot(repo: &Repo, path: &Path, id: &str) -> impl PartialEq + std::fmt::Debug {
    let admin = repo.root.join(".git").join("worktrees").join(id);
    (
        tree_digest(path),
        repo.git(&repo.root, &["branch", "--list", "-v"]),
        tree_digest(&admin),
    )
}

/// The `.git/worktrees/<id>` name of the worktree at `path`.
fn admin_id(path: &Path) -> String {
    let link = fs::read_to_string(path.join(".git")).unwrap();
    Path::new(link.trim().trim_start_matches("gitdir: "))
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Runs `zookeepr <args>` with `cwd` as its working directory and no terminal id.
fn run_in(inst: &Instance, cwd: &Path, args: &[&str]) -> Value {
    let mut cmd = inst.command(inst.zookeepr());
    let out = output(cmd.current_dir(cwd).env_remove("ZOOKEEPR_TERMINAL_ID").args(args));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

#[test]
fn guards_refuse_without_side_effects() {
    // AC-WTREE-19.
    let inst = instance();
    let (repo, path, id) = setup(&inst, "feat/x");
    let block = s(&inst.helper("zk-test-block"));
    let mut app = TestApp::connect(&inst);
    let term = app.terminal(&[&block], Some(&path));
    wait_for("the running program", PATIENCE, || (blockers(&inst) == 1).then_some(()));
    let admin = admin_id(&path);
    let before = snapshot(&repo, &path, &admin);
    let main_id = ok(&inst, &["worktree", "list", "--project", "app"])[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    err(&inst, &["worktree", "remove", &main_id, "--force"], "is_main_worktree");
    assert_eq!(snapshot(&repo, &path, &admin), before);

    repo.git(&repo.root, &["worktree", "lock", "--reason", "usb", &s(&path)]);
    let locked_before = snapshot(&repo, &path, &admin);
    for force in [false, true] {
        let mut args = vec!["worktree", "remove", &id];
        if force {
            args.push("--force");
        }
        err(&inst, &args, "locked_worktree");
    }
    assert_eq!(snapshot(&repo, &path, &admin), locked_before);
    repo.git(&repo.root, &["worktree", "unlock", &s(&path)]);

    for force in [false, true] {
        let mut cli = inst
            .cli()
            .env("ZOOKEEPR_TERMINAL_ID", term.as_str())
            .args(["worktree", "remove", &id]);
        if force {
            cli = cli.arg("--force");
        }
        cli.run().assert_err("caller_inside");
        let by_cwd = run_in(&inst, &path, &["worktree", "remove", &id, "--force"]);
        assert_eq!(by_cwd["error"]["code"], "caller_inside", "{by_cwd}");
    }

    // Dirty: 1 staged, 1 unstaged, 1 untracked, 1 conflicted.
    repo.git(&path, &["checkout", "-q", "-b", "side", "HEAD"]);
    fs::write(path.join("c.txt"), "side\n").unwrap();
    repo.git(&path, &["add", "c.txt"]);
    repo.git(&path, &["commit", "-q", "-m", "side"]);
    repo.git(&path, &["checkout", "-q", "feat/x"]);
    fs::write(path.join("c.txt"), "mine\n").unwrap();
    repo.git(&path, &["add", "c.txt"]);
    repo.git(&path, &["commit", "-q", "-m", "mine"]);
    let merge = output(&mut git_command(&repo.base, &path, &["merge", "-q", "side"]));
    assert!(!merge.status.success(), "the merge conflicts");
    fs::write(path.join("staged.txt"), "s").unwrap();
    repo.git(&path, &["add", "staged.txt"]);
    fs::write(path.join("f.txt"), "changed\n").unwrap();
    fs::write(path.join("new.txt"), "n").unwrap();
    let dirty_before = snapshot(&repo, &path, &admin);
    let e = err(&inst, &["worktree", "remove", &id], "dirty_worktree");
    let message = e["message"].as_str().unwrap();
    for part in ["1 staged", "1 unstaged", "1 untracked", "1 conflicted"] {
        assert!(message.contains(part), "{message}");
    }
    assert_eq!(snapshot(&repo, &path, &admin), dirty_before);
    assert_eq!(blockers(&inst), 1, "terminals close only after the guards pass");
    let list = app.ok("terminal.list", json!({}));
    assert!(list.to_string().contains(&term));
    assert!(
        calls(&inst, "worktree")
            .iter()
            .all(|l| !has_run(l, &["worktree", "remove"]))
    );
}

#[test]
fn force_and_ignored_only() {
    // AC-WTREE-20.
    let inst = instance();
    let (repo, path, id) = setup(&inst, "feat/x");
    fs::write(path.join("f.txt"), "changed\n").unwrap();
    let removed = ok(&inst, &["worktree", "remove", &id, "--force"]);
    assert_eq!(removed["removed"], true);
    assert!(!path.exists());

    let made = ok(&inst, &["worktree", "create", "feat/i", "--project", "app"]);
    let ignored = PathBuf::from(made["worktree"]["path"].as_str().unwrap());
    fs::write(ignored.join(".gitignore"), "node_modules/\n").unwrap();
    repo.git(&ignored, &["add", ".gitignore"]);
    repo.git(&ignored, &["commit", "-q", "-m", "ignore"]);
    fs::create_dir_all(ignored.join("node_modules").join("x")).unwrap();
    fs::write(ignored.join("node_modules").join("x").join("i.js"), "1").unwrap();
    let id = made["worktree"]["id"].as_str().unwrap();
    let removed = ok(&inst, &["worktree", "remove", id]);
    assert_eq!(removed["removed"], true);
    assert!(!ignored.exists());
    // G14 gets git's spelling of the path (`C:/…` on Windows), so the calls are told apart by order.
    let g14: Vec<Value> = calls(&inst, "worktree")
        .into_iter()
        .filter(|l| has_run(l, &["worktree", "remove"]))
        .collect();
    assert_eq!(g14.len(), 2);
    assert!(has_run(&g14[0], &["worktree", "remove", "--force"]));
    assert!(!has_run(&g14[1], &["--force"]));
}

#[test]
fn closes_terminals_before_remove() {
    // AC-WTREE-21.
    let inst = instance();
    let (repo, path, id) = setup(&inst, "feat/x");
    let block = s(&inst.helper("zk-test-block"));
    let mut app = TestApp::connect(&inst);
    let a = app.terminal(&[&block], Some(&path));
    let b = app.terminal(&[&block, "--ignore-hup"], Some(&path));
    let other = app.terminal(&[&block], Some(&repo.root));
    wait_for("3 running programs", PATIENCE, || (blockers(&inst) == 3).then_some(()));
    let removed = ok(&inst, &["worktree", "remove", &id]);
    let mut closed: Vec<&str> = removed["terminals_closed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    closed.sort_unstable();
    let mut want = [a.as_str(), b.as_str()];
    want.sort_unstable();
    assert_eq!(closed, want);
    assert_eq!(blockers(&inst), 1, "both programs exited; the other worktree's runs on");
    let list = app.ok("terminal.list", json!({})).to_string();
    assert!(!list.contains(&a) && !list.contains(&b) && list.contains(&other));
}

#[test]
fn branch_kept_and_unpushed_warning() {
    // AC-WTREE-22.
    let inst = instance();
    let (repo, path, id) = setup(&inst, "feat/x");
    repo.commit(&path, "one.txt");
    repo.commit(&path, "two.txt");
    let tip = repo.git(&repo.root, &["rev-parse", "feat/x"]);
    let removed = ok(&inst, &["worktree", "remove", &id]);
    assert_eq!(
        (&removed["removed"], &removed["branch"], &removed["branch_deleted"]),
        (&json!(true), &json!("feat/x"), &json!(false))
    );
    let warnings = removed["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    let w = warnings[0].as_str().unwrap();
    assert!(w.contains('2') && w.contains("feat/x"), "{w}");
    assert_eq!(repo.git(&repo.root, &["rev-parse", "feat/x"]), tip);
    assert!(calls(&inst, "branch").is_empty());
}

#[test]
fn delete_branch_safe_d_only() {
    // AC-WTREE-23.
    let inst = instance();
    let (repo, _, id) = setup(&inst, "feat/m");
    let removed = ok(&inst, &["worktree", "remove", &id, "--delete-branch"]);
    assert_eq!(removed["branch_deleted"], true);
    assert!(
        calls(&inst, "branch")
            .iter()
            .any(|l| has_run(l, &["branch", "-d", "feat/m"]))
    );
    assert!(calls(&inst, "branch").iter().all(|l| !has_run(l, &["-D"])));

    let made = ok(&inst, &["worktree", "create", "feat/n", "--project", "app"]);
    let n = PathBuf::from(made["worktree"]["path"].as_str().unwrap());
    repo.commit(&n, "n.txt");
    let tip = repo.git(&repo.root, &["rev-parse", "feat/n"]);
    let removed = ok(
        &inst,
        &[
            "worktree",
            "remove",
            made["worktree"]["id"].as_str().unwrap(),
            "--delete-branch",
        ],
    );
    assert_eq!(
        (
            &removed["removed"],
            &removed["branch_deleted"],
            &removed["branch_kept_reason"]
        ),
        (&json!(true), &json!(false), &json!("not_merged"))
    );
    assert_eq!(repo.git(&repo.root, &["rev-parse", "feat/n"]), tip);

    // A linked worktree on the default branch: kept, git not asked (R11).
    repo.git(&repo.root, &["checkout", "-q", "--detach"]);
    let made = ok(
        &inst,
        &["worktree", "create", "d", "--project", "app", "--existing", "main"],
    );
    let branch_calls = calls(&inst, "branch").len();
    let removed = ok(
        &inst,
        &[
            "worktree",
            "remove",
            made["worktree"]["id"].as_str().unwrap(),
            "--delete-branch",
        ],
    );
    assert_eq!(
        (&removed["branch_deleted"], &removed["branch_kept_reason"]),
        (&json!(false), &json!("default_branch"))
    );
    assert_eq!(calls(&inst, "branch").len(), branch_calls);

    // Detached: no branch, nothing deleted.
    let made = ok(&inst, &["worktree", "create", "det", "--project", "app"]);
    let det = PathBuf::from(made["worktree"]["path"].as_str().unwrap());
    repo.git(&det, &["checkout", "-q", "--detach"]);
    ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    let removed = ok(
        &inst,
        &[
            "worktree",
            "remove",
            made["worktree"]["id"].as_str().unwrap(),
            "--delete-branch",
        ],
    );
    assert_eq!(
        (&removed["branch"], &removed["branch_deleted"]),
        (&json!(null), &json!(false))
    );
    assert_eq!(calls(&inst, "branch").len(), branch_calls);
}

/// Keeps git from deleting `dir` (an ignored directory inside a worktree) until dropped: on Linux a 0555 mode;
/// `None` as root, who may delete anything.
#[cfg(unix)]
fn hold(dir: &Path) -> Option<impl Drop> {
    use std::os::unix::fs::PermissionsExt;
    struct ReadOnly(PathBuf);
    impl Drop for ReadOnly {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let uid = status.lines().find_map(|l| l.strip_prefix("Uid:")).unwrap();
    if uid.split_whitespace().nth(1) == Some("0") {
        return None;
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
    Some(ReadOnly(dir.to_owned()))
}

/// On Windows: this process holds an unshared handle on a file inside `dir`.
#[cfg(windows)]
fn hold(dir: &Path) -> Option<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    Some(
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join("kept.txt"))
            .unwrap(),
    )
}

#[test]
fn leftover_path_reported_once() {
    // AC-WTREE-24.
    let inst = git_fixture::serve(Instance::builder().git_shim().virtual_clock());
    let (repo, path, id) = setup(&inst, "feat/x");
    let held = path.join("held");
    fs::create_dir_all(&held).unwrap();
    fs::write(held.join("kept.txt"), "k").unwrap();
    fs::write(path.join(".gitignore"), "held/\n").unwrap();
    repo.git(&path, &["add", ".gitignore"]);
    repo.git(&path, &["commit", "-q", "-m", "ignore"]);
    let Some(_hold) = hold(&held) else {
        return zookeepr_testkit::skip_without("unprivileged", "root deletes a file in a 0555 dir");
    };
    let removed = ok(&inst, &["worktree", "remove", &id]);
    assert_eq!(
        (&removed["removed"], &removed["leftover_path"]),
        (&json!(true), &json!(s(&path)))
    );
    let g14 = calls(&inst, "worktree")
        .into_iter()
        .filter(|l| has_run(l, &["worktree", "remove"]))
        .count();
    assert_eq!(g14, 1);
    let listed = repo.git(&repo.root, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("feat/x"), "git still lists it: {listed}");
    let list = ok(&inst, &["worktree", "list", "--project", "app"]);
    assert!(list.as_array().unwrap().iter().all(|w| w["path"] != s(&path)));
    inst.clock().advance(std::time::Duration::from_secs(60));
    assert!(path.exists(), "zookeepr never deletes it");
    assert!(held.join("kept.txt").exists());
}

#[test]
fn no_automatic_cleanup_ever() {
    // AC-WTREE-25: 10 virtual minutes of focused refreshes, a core restart, project remove and add.
    let inst = git_fixture::serve(Instance::builder().git_shim().virtual_clock());
    let repo = Repo::new(&inst.path("t"));
    let p = ok(&inst, &["project", "add", &s(&repo.root)]);
    let mut paths = Vec::new();
    for name in ["a", "b", "c"] {
        let made = ok(&inst, &["worktree", "create", name, "--project", "app"]);
        paths.push(PathBuf::from(made["worktree"]["path"].as_str().unwrap()));
    }
    let admin = admin_id(&paths[0]);
    fs::remove_dir_all(&paths[0]).unwrap();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_project": p["id"]}),
    );
    // Every refresh lists the worktrees (G3): each focused minute's fallback is awaited before the next, so
    // single-flight never merges them.
    let listings = |inst: &Instance| {
        calls(inst, "worktree")
            .iter()
            .filter(|l| has_run(l, &["worktree", "list"]))
            .count()
    };
    let clock = inst.clock();
    let mut seen = listings(&inst);
    for minute in 1..=10 {
        clock.advance(std::time::Duration::from_secs(60));
        wait_for(&format!("the fallback at {minute} min"), PATIENCE, || {
            (listings(&inst) > seen).then_some(())
        });
        seen = listings(&inst);
    }
    app.ok("core.restart", json!({"if_idle": false}));
    drop(app);
    wait_for("the old core to exit", PATIENCE, || {
        (!inst.daemon_lock_held()).then_some(())
    });
    inst.start_daemon_direct();
    ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    ok(&inst, &["project", "remove", "app"]);
    ok(&inst, &["project", "add", &s(&repo.root)]);
    let list = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    let gone = list
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["path"] == s(&paths[0]))
        .expect("the prunable worktree is still listed");
    assert!(gone["prunable"].is_string(), "{gone}");
    assert!(repo.root.join(".git").join("worktrees").join(admin).exists());
    for line in inst.git_shim_log() {
        for words in [
            &["worktree", "prune"][..],
            &["worktree", "remove"],
            &["branch", "-d"],
            &["branch", "-D"],
            &["gc"],
        ] {
            assert!(!has_run(&line, words), "{words:?}: {line}");
        }
    }
    let branches = repo.git(&repo.root, &["branch", "--list"]);
    for b in ["a", "b", "c"] {
        assert!(
            branches.lines().any(|l| l.trim_start_matches(['*', '+', ' ']) == b),
            "{branches}"
        );
    }
}
