//! The Windows and WSL worktree matrix (M5.X3; AC-WTREE-30, AC-GIT-19, AC-GIT-21, AC-PROJ-08): create, 20
//! refreshes and remove with a busy dev server (`zk-test-serve`, which holds its working directory in the worktree
//! as `npx http-server` does) for a repo at the default location (`C:` for the Windows runs), at a path with spaces
//! and `Ä 東京`, and, on a WSL host, on ext4 (the default location there) and on `/mnt/c` (drvfs). The removal
//! closes the dev server's terminal and ends with `removed:true` or `leftover_path`, never a hang. The daemon's git
//! is the shim: on Windows no git runs with a console window and every one has `core.longpaths`.
//!
//! The `/mnt/c` row needs a WSL host: `ZOOKEEPR_TEST_MATRIX_DRVFS` names the directory it creates its fixture in
//! (default `/mnt/c/Users/Public`); the row is skipped, with a message, where that is not drvfs.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use git_fixture::{Repo, s, subcommand};
use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, Scale, TestApp, scale, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// What a `GET /` to the dev server on `port` answers, or `None` when nothing listens there.
fn get(port: u16) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(100)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    Some(answer)
}

/// One matrix row: the fixture's clone at `<base>/<rel>`, the dev server's port file in `<ports>`.
struct Row<'a> {
    base: &'a Path,
    /// The clone's path under `base`, one component per element (the platform's separators join them).
    rel: &'a [&'a str],
    ports: &'a Path,
    /// Refreshes between create and remove at `pr` scale (`nightly`: five times as many; AC-GIT-19's manual step
    /// runs 20), fewer on a filesystem where each is slow.
    refreshes: u32,
}

fn run(inst: &Instance, row: &Row) {
    let repo = Repo::at(
        row.base,
        &row.rel.iter().collect::<std::path::PathBuf>().to_string_lossy(),
    );
    let root = s(&repo.root);
    let added = ok(inst, &["project", "add", &root]);
    assert_eq!(added["root"], root, "the project root is the path as typed");

    // Create: the worktree sits beside the repo, at its own spelling of the path.
    let made = ok(inst, &["worktree", "create", "feat/dev", "--project", "app"]);
    let wt = repo.root.parent().unwrap().join("app.worktrees").join("feat-dev");
    assert_eq!(made["worktree"]["path"], s(&wt));
    let id = made["worktree"]["id"].as_str().unwrap().to_owned();
    assert!(wt.join("f.txt").is_file(), "the checkout is populated");

    // The busy dev server: its terminal runs in the worktree, and it answers.
    fs::create_dir_all(row.ports).unwrap();
    let port_file = row.ports.join("dev server.port");
    let serve = s(&inst.helper("zk-test-serve"));
    let mut app = TestApp::connect(inst);
    let term = app.terminal(&[&serve, &s(&port_file)], Some(&wt));
    let port: u16 = wait_for("the dev server's port", PATIENCE, || {
        fs::read_to_string(&port_file).ok()?.trim().parse().ok()
    });
    assert!(
        get(port).is_some_and(|a| a.contains("200 OK")),
        "the dev server answers"
    );

    // Refresh: the listing keeps both worktrees and sees the worktree's own change. The change is staged: a repo
    // whose status is slow (drvfs) drops untracked files from it (AC-GIT-12), staged ones always count.
    fs::write(wt.join("scratch.txt"), "x").unwrap();
    repo.git(&wt, &["add", "scratch.txt"]);
    let refreshes = if scale() == Scale::Nightly {
        row.refreshes * 5
    } else {
        row.refreshes
    };
    for _ in 0..refreshes {
        let list = ok(inst, &["worktree", "list", "--refresh", "--project", "app"]);
        let list = list.as_array().unwrap();
        assert_eq!(list.len(), 2, "{list:?}");
        let row = list
            .iter()
            .find(|w| w["path"] == s(&wt))
            .expect("the worktree is listed");
        assert_eq!(row["status"]["staged"], 1, "{row}");
    }
    repo.git(&wt, &["reset", "-q"]);
    fs::remove_file(wt.join("scratch.txt")).unwrap();
    let list = ok(inst, &["worktree", "list", "--refresh", "--project", "app"]);
    assert!(list.as_array().unwrap().iter().all(|w| w["status"]["staged"] == 0));

    // Remove with the server running: its terminal closes, the server is gone and git forgets the worktree.
    let removed = ok(inst, &["worktree", "remove", &id]);
    assert_eq!(removed["terminals_closed"], json!([term]), "{removed}");
    wait_for("the dev server to stop", PATIENCE, || get(port).is_none().then_some(()));
    // `removed:true` either way: a path in `leftover_path` is a directory git could not delete.
    assert_eq!(removed["removed"], true, "{removed}");
    let leftover = removed["leftover_path"].as_str();
    assert!(leftover.is_none_or(|p| p == s(&wt)), "{removed}");
    assert_eq!(wt.exists(), leftover.is_some(), "{removed}");
    let listed = repo.git(&repo.root, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains("feat-dev"), "git still lists it: {listed}");
    let list = ok(inst, &["worktree", "list", "--project", "app"]);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(app.ok("terminal.list", json!({})).as_array().unwrap().is_empty());

    // Every git the daemon ran: only the repo's own, never with a console window, always with long paths.
    let log = inst.git_shim_log();
    assert!(log.iter().any(|l| subcommand(l) == "worktree"), "git ran");
    #[cfg(windows)]
    for line in &log {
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

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

#[test]
fn repo_at_the_default_location() {
    // AC-WTREE-30 (the `C:` row on Windows, ext4 or the runner's disk elsewhere), AC-GIT-19.
    let inst = instance();
    let base = inst.path("t");
    run(
        &inst,
        &Row {
            base: &base,
            rel: &["src", "app"],
            ports: &inst.path("ports"),
            refreshes: 10,
        },
    );
}

#[test]
fn repo_in_a_path_with_spaces_and_unicode() {
    // AC-WTREE-30, AC-PROJ-08: the dev server's port file lies in such a directory too, so its argv carries one.
    let inst = instance();
    let base = inst.path("t");
    let ports = base.join("Ports Ä 東京");
    run(
        &inst,
        &Row {
            base: &base,
            rel: &["src", "Zoo Ä 東京", "app"],
            ports: &ports,
            refreshes: 10,
        },
    );
}

/// Removes its directory when the row ends, also when it failed.
#[cfg(target_os = "linux")]
struct Scratch(std::path::PathBuf);

#[cfg(target_os = "linux")]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[cfg(target_os = "linux")]
fn repo_on_wsl_drvfs() {
    // AC-WTREE-30, AC-GIT-21: a repo under `/mnt/c` works with the distro's own git, in a path with spaces too.
    use zookeepr_proto::layout::Facts;
    let parent = std::path::PathBuf::from(
        std::env::var("ZOOKEEPR_TEST_MATRIX_DRVFS").unwrap_or_else(|_| "/mnt/c/Users/Public".to_owned()),
    );
    if !zookeepr::layout::RealFacts::new().on_drvfs(&s(&parent.join("zk-missing/x"))) || !parent.is_dir() {
        return zookeepr_testkit::skip_without("drvfs", &format!("{} is not on drvfs", parent.display()));
    }
    let inst = instance();
    let scratch = Scratch(parent.join(format!("zk-matrix {}", std::process::id())));
    let ports = inst.path("ports");
    run(
        &inst,
        &Row {
            base: &scratch.0,
            rel: &["src", "Zoo Ä 東京", "app"],
            ports: &ports,
            refreshes: 5,
        },
    );
}
