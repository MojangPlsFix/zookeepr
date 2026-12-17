//! INT-04 · Concurrent CLI clients (testing/E2E.md §4.1), M2 scope: 16 CLI processes mixing reads (`status`,
//! `project list`, `worktree list`) with mutations (worktree creates, some of them racing for the same branch,
//! aliases, groups) on two projects, against one daemon whose `git` is `git-shim`. Creates on one project
//! serialize, every git call stays within the runner's limit of two (AC-WTREE-14, AC-GIT-04); every reply is a
//! well-formed envelope, `workspace.json` holds each worktree once, and a subscribed observer sees `seq` strictly
//! increase. Then a create held open (`ZOOKEEPR_TEST_HOLD=worktree.create`) outlives its CLI's deadline and its
//! client, keeps `restart_if_idle` busy (D11), and its result is fetched by op id (AC-CLI-07, AC-PROTO-15,
//! AC-WTREE-15). Spawns (AC-AGENT-33) and `agent wait` (AC-CORE-50) join with their milestones; spawns racing
//! `restart_if_idle` (AC-UPG-09) are `tests/upgrade.rs`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::repo::ran;
use zookeepr_testkit::{CliOutput, GitFixture, Instance, PATIENCE, Repo, TestApp, wait_for};

/// The CLI processes running at once.
const CLIENTS: usize = 16;
/// The runner's limit on concurrent git processes (AC-GIT-04).
const GIT_LIMIT: usize = 2;

fn s(path: &Path) -> &str {
    path.to_str().expect("UTF-8 path")
}

/// A started daemon (direct, so no autostart has to break away from a Windows runner's job) over `builder`.
fn serve(builder: zookeepr_testkit::InstanceBuilder) -> Instance {
    let inst = builder.build();
    inst.start_daemon_direct();
    inst
}

/// A one-commit repository `name` cloned to `<h>/src/<name>`, added as a project.
fn project(inst: &Instance, name: &str) -> Repo {
    let repo = Repo::builder(inst)
        .origin(name, |o| o.commits("main", 1))
        .clone(name)
        .build();
    inst.cli().args(["project", "add", s(&repo.root)]).run().assert_ok();
    repo
}

/// What client `n` runs: the first eight work on project `a`, the rest on `b`; a read on odd clients, a mutation on
/// even ones (two of each project's three creates race for the same branch).
fn work(n: usize) -> Vec<String> {
    let p = ["a", "b"][n / 8];
    let args: Vec<String> = match n % 8 {
        0 | 4 => vec![
            "worktree".into(),
            "create".into(),
            format!("feat/{p}-same"),
            "--project".into(),
            p.into(),
        ],
        2 => vec![
            "worktree".into(),
            "create".into(),
            format!("feat/{p}{n}"),
            "--project".into(),
            p.into(),
        ],
        6 => vec!["project".into(), "rename".into(), p.into(), format!("Project {p}")],
        1 => vec!["status".into()],
        3 => vec!["project".into(), "list".into()],
        _ => vec!["worktree".into(), "list".into(), "--project".into(), p.into()],
    };
    args
}

/// `[start, end]` of a shim line in ns.
fn span(line: &Value) -> (u128, u128) {
    let ns = |k: &str| line[k].as_str().and_then(|v| v.parse().ok()).expect(k);
    (ns("start_ns"), ns("end_ns"))
}

/// Whether a shim line ran in `root`: its `-C` argument, else its working directory.
fn in_repo(line: &Value, root: &Path) -> bool {
    let argv: Vec<&str> = line["argv"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let at = argv
        .windows(2)
        .find(|w| w[0] == "-C")
        .map_or_else(|| line["cwd"].as_str().unwrap_or_default(), |w| w[1]);
    Path::new(at) == root
}

/// The most git processes running at one time.
fn max_overlap(spans: &[(u128, u128)]) -> usize {
    let mut edges: Vec<(u128, i32)> = spans.iter().flat_map(|&(a, b)| [(a, 1), (b, -1)]).collect();
    // An end before a start at the same instant: touching spans do not overlap.
    edges.sort_by_key(|&(t, d)| (t, d));
    let (mut now, mut most) = (0i32, 0i32);
    for (_, d) in edges {
        now += d;
        most = most.max(now);
    }
    usize::try_from(most).unwrap_or(0)
}

#[test]
fn sixteen_clients_mix_reads_and_mutations() {
    let inst = serve(Instance::builder().git_fixture());
    let a = project(&inst, "a");
    let b = project(&inst, "b");
    let mut observer = TestApp::connect_as(&inst, "app");
    let snapshot = observer.subscribe();
    let from = snapshot["seq"].as_u64().unwrap_or(0);
    inst.cli()
        .args(["group", "create", "G", "--project", "a"])
        .run()
        .assert_ok();

    let outs: Vec<(Vec<String>, CliOutput)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..CLIENTS)
            .map(|n| {
                let inst = &inst;
                s.spawn(move || {
                    let args = work(n);
                    let out = inst.cli().args(args.iter().cloned()).run();
                    (args, out)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("client thread")).collect()
    });
    let mut wanted = BTreeSet::new();
    for (args, out) in &outs {
        let envelope = out
            .envelope
            .as_ref()
            .unwrap_or_else(|| panic!("{args:?}: no envelope: {out:?}"));
        assert_eq!(envelope["ok"], true, "{args:?}: {envelope}");
        if args.starts_with(&["worktree".to_owned(), "create".to_owned()]) {
            wanted.insert(args[2].clone());
        }
    }

    // Each branch has exactly one worktree, in git and in workspace.json.
    for repo in [&a, &b] {
        let listed = repo.git(&repo.root, &["worktree", "list", "--porcelain"]);
        for branch in wanted.iter().filter(|w| repo.root.ends_with(&w[5..6])) {
            let n = listed
                .lines()
                .filter(|l| *l == format!("branch refs/heads/{branch}"))
                .count();
            assert_eq!(n, 1, "{branch} in {}: {listed}", repo.root.display());
        }
    }
    let paths: Vec<String> = inst.workspace_json().expect("workspace.json")["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .flat_map(|p| p["worktrees"].as_array().cloned().unwrap_or_default())
        .filter_map(|w| w["path"].as_str().map(str::to_owned))
        .collect();
    let unique: BTreeSet<&String> = paths.iter().collect();
    assert_eq!(unique.len(), paths.len(), "no duplicated record: {paths:?}");
    assert_eq!(
        paths.len(),
        2 + wanted.len(),
        "every main checkout and created worktree once: {paths:?}"
    );
    let names: Vec<String> = inst
        .cli()
        .args(["project", "list"])
        .run()
        .assert_ok()
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|p| p["alias"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(names, ["Project a", "Project b"]);

    // Git: at most two processes at once; one project's `worktree add`s never overlap (AC-GIT-04, AC-WTREE-14).
    let log = inst.git_shim_log();
    assert!(
        max_overlap(&log.iter().map(span).collect::<Vec<_>>()) <= GIT_LIMIT,
        "more than {GIT_LIMIT} gits at once"
    );
    for repo in [&a, &b] {
        let mut adds: Vec<(u128, u128)> = log
            .iter()
            .filter(|l| ran(l, &["worktree", "add"]) && in_repo(l, &repo.root))
            .map(span)
            .collect();
        adds.sort_unstable();
        assert!(
            adds.windows(2).all(|w| w[0].1 <= w[1].0),
            "creates on one project serialize: {adds:?}"
        );
    }

    // The observer's events: strictly increasing `seq` above the snapshot's.
    observer.until("the creates' events", |o| o.events.len() >= wanted.len());
    let seqs: Vec<u64> = observer.events.iter().map(|e| e.seq).collect();
    assert!(seqs.first().is_some_and(|f| *f > from), "{from} then {seqs:?}");
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "seq strictly increases: {seqs:?}");
}

#[test]
fn held_create_outlives_its_client_and_is_fetched_by_op_id() {
    let inst = serve(
        Instance::builder()
            .git_fixture()
            .bootstrap_env("ZOOKEEPR_TEST_HOLD", "worktree.create"),
    );
    let repo = project(&inst, "app");
    let out = inst
        .cli()
        .env("ZOOKEEPR_TEST_CLI_DEADLINE_MS", "300")
        .args(["worktree", "create", "feat/slow", "--project", "app"])
        .run();
    let hint = out.assert_err("timeout")["hint"].as_str().expect("hint").to_owned();
    let at = hint.find("op_").expect("an op id in the hint");
    let op: String = hint[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    assert!(!repo.has_ref("refs/heads/feat/slow"), "held before git");

    let mut app = TestApp::connect(&inst);
    let pending = app.ok("op.result", json!({"op": op}));
    assert_eq!(pending["state"], "pending", "{pending}");
    // D11: the create is pending work from its admission until it ends, so `restart_if_idle` is `busy`.
    match app.call("core.restart", json!({"if_idle": true})) {
        Reply::Err(err) => {
            assert_eq!(err.code, ErrorCode::Busy, "{err:?}");
            let busy = err.busy.expect("the busy counts");
            assert_eq!((busy.live_terminals, busy.pending), (0, 1));
        }
        other => panic!("restart accepted during a worktree create: {other:?}"),
    }
    assert_eq!(
        app.ok("test.release", json!({"point": "worktree.create"}))["released"],
        true
    );
    let done = wait_for(&format!("{op} done"), PATIENCE, || {
        match app.call("op.result", json!({"op": op})) {
            Reply::Ok(v) if v["state"] == "done" => Some(v),
            Reply::Ok(_) => None,
            other => panic!("op.result: {other:?}"),
        }
    });
    assert_eq!(done["result"]["ok"]["created"], true, "{done}");
    assert!(repo.has_ref("refs/heads/feat/slow"));
    assert_eq!(
        app.ok("test.release", json!({"point": "worktree.create"}))["released"],
        false,
        "released once"
    );
}
