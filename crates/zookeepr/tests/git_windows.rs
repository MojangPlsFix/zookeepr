//! Native Windows git rules (M2.P7, M2.G2; D32, D53): a native daemon refuses WSL UNC paths without running git
//! (AC-GIT-20, R6), dedupes `project add` ignoring case and separators (AC-PROJ-06), and runs `git.exe` without a
//! console window and with `core.longpaths`, also for files past 260 characters (AC-GIT-19, add and
//! refresh; create and remove arrive with M2.P1 and M2.P6).
#![cfg(all(feature = "test-hooks", windows))]

mod git_fixture;

use std::fs;

use git_fixture::{Repo, s};
use serde_json::Value;
use zookeepr_testkit::Instance;

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[test]
fn native_refuses_wsl_unc_paths() {
    let inst = instance();
    let notes = inst.path("t\\notes");
    fs::create_dir_all(&notes).unwrap();
    ok(&inst, &["project", "add", "--folder", &s(&notes)]);
    let file = inst.state().join("workspace.json");
    let before = fs::read(&file).unwrap();
    for path in [r"\\wsl.localhost\Ubuntu\home\u\app", r"\\wsl$\Ubuntu\home\u\app"] {
        for folder in [false, true] {
            let mut args = vec!["project", "add", path];
            if folder {
                args.push("--folder");
            }
            let out = inst.cli().args(args).run();
            let e = out.assert_err("bad_request");
            assert!(e["hint"].as_str().unwrap().contains("wsl:Ubuntu"), "{e}");
        }
    }
    assert!(inst.git_shim_log().is_empty(), "{:?}", inst.git_shim_log());
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn project_add_case_insensitive_dedupe() {
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let first = ok(&inst, &["project", "add", &s(&repo.root)]);
    assert_eq!(first["root"], s(&repo.root));
    let spelled = format!("{}\\", s(&repo.root).to_lowercase().replace('\\', "/"));
    let again = ok(&inst, &["project", "add", &spelled]);
    assert_eq!((&again["id"], &again["root"]), (&first["id"], &first["root"]));
    assert!(!first["root"].as_str().unwrap().ends_with('\\'));
    assert_eq!(ok(&inst, &["project", "list"]).as_array().unwrap().len(), 1);
}

#[test]
fn no_console_window_and_longpaths() {
    let inst = instance();
    // Files past 260 characters inside the repository (Windows git itself cannot run in a deeper working
    // directory), one of them modified.
    let repo = Repo::new(&inst.path("t"));
    let dir = (0..6).fold(repo.root.clone(), |p, n| p.join(format!("{n}-{}", "d".repeat(40))));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("long.txt");
    assert!(s(&file).len() > 260, "{}", file.display());
    fs::write(&file, "one\n").unwrap();
    repo.git(&repo.root, &["add", "."]);
    repo.git(&repo.root, &["commit", "-q", "-m", "long"]);
    fs::write(&file, "two\n").unwrap();
    ok(&inst, &["project", "add", &s(&repo.root)]);
    let list = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    assert_eq!(list[0]["path"], s(&repo.root));
    assert_eq!(list[0]["status"]["unstaged"], 1, "{list}");
    let log = inst.git_shim_log();
    assert!(!log.is_empty());
    for line in log {
        assert_eq!(line["console_window_null"], true, "{line}");
        let argv: Vec<&str> = line["argv"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(argv.windows(2).any(|w| w == ["-c", "core.longpaths=true"]), "{argv:?}");
    }
}
