//! No filesystem watchers (AC-GIT-17, M2.G5; D36): after adding 3 projects and listing 2 more worktrees the
//! daemon holds no inotify or fanotify descriptor, and 100 edited files in a worktree while the app is unfocused
//! produce no worktree `upsert` over 60 virtual seconds. The dependency ban is `deny.toml`'s.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

mod git_fixture;

use std::time::Duration;

use git_fixture::{Repo, s};
use serde_json::json;
use zookeepr_testkit::{Instance, TestApp};

#[test]
fn daemon_holds_no_inotify_fds() {
    let inst = git_fixture::serve(Instance::builder().git_shim().virtual_clock());
    let app_repo = Repo::new(&inst.path("t"));
    let lib = Repo::at(&inst.path("u"), "lib");
    let notes = inst.path("t/notes");
    std::fs::create_dir_all(&notes).unwrap();
    let wts = app_repo.root.parent().unwrap().join("app.worktrees");
    let (a, b) = (wts.join("a"), wts.join("b"));
    app_repo.linked(&a, "a");
    app_repo.linked(&b, "b");
    let cli = |args: &[&str]| inst.cli().args(args.iter().copied()).run().assert_ok().clone();
    let project = cli(&["project", "add", &s(&app_repo.root)]);
    cli(&["project", "add", &s(&lib.root)]);
    cli(&["project", "add", "--folder", &s(&notes)]);
    assert_eq!(cli(&["worktree", "list", "--refresh"]).as_array().unwrap().len(), 5);

    let pid = inst.daemon().pid;
    let mut seen_fds = 0;
    for fd in std::fs::read_dir(format!("/proc/{pid}/fd")).unwrap().flatten() {
        // An fd the daemon closed meanwhile has no link any more.
        let Ok(target) = std::fs::read_link(fd.path()) else {
            continue;
        };
        let target = s(&target);
        seen_fds += 1;
        assert!(
            !target.contains("inotify") && !target.contains("fanotify"),
            "fd {} → {target}",
            fd.file_name().to_string_lossy()
        );
    }
    // Its stdio, its lock and its socket at least.
    assert!(seen_fds >= 4, "only {seen_fds} fds of the daemon could be read");

    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok(
        "app.view",
        json!({"visible": true, "focused": false, "selected_project": project["id"]}),
    );
    let seen = app.events.len();
    for n in 0..100 {
        std::fs::write(a.join(format!("edit-{n}.txt")), "x\n").unwrap();
    }
    let clock = inst.clock();
    for _ in 0..6 {
        clock.advance(Duration::from_secs(10));
    }
    app.drain_for(Duration::from_millis(100));
    let upserts: Vec<_> = app.events[seen..]
        .iter()
        .map(|e| serde_json::to_value(e).unwrap())
        .filter(|e| e["ev"] == "upsert" && e["kind"] == "worktree")
        .collect();
    assert!(upserts.is_empty(), "{upserts:?}");
}
