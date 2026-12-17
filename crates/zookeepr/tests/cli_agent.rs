//! The agent CLI against a real daemon with real git repos and the fake harnesses: `worktree create --agent
//! --prompt` on a new worktree and on a branch already checked out elsewhere (AC-AGENT-45, M3.A12; D34, D44). The
//! daemon's `git` is the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use git_fixture::{Repo, s};
use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The fake's launch of terminal `t`: its full argv (personality first) and cwd.
fn launch_of(inst: &Instance, t: &str) -> (Vec<String>, String) {
    let launch = wait_for(&format!("the fake launch of {t}"), PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
    });
    let mut argv = vec![launch["name"].as_str().unwrap().to_owned()];
    argv.extend(serde_json::from_value::<Vec<String>>(launch["argv"].clone()).unwrap());
    (argv, launch["cwd"].as_str().unwrap().to_owned())
}

/// The session id of terminal `t`'s record.
fn session(inst: &Instance, t: &str) -> String {
    let ws = inst.workspace_json().unwrap();
    let rec = ws["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == t)
        .unwrap()
        .clone();
    rec["kind"]["session_id"].as_str().unwrap().to_owned()
}

#[test]
fn worktree_create_with_agent_new_and_reused() {
    let inst = git_fixture::serve(Instance::builder().git_shim().fake_harnesses(&["claude"]));
    let repo = Repo::new(&inst.path("t"));
    ok(&inst, &["project", "add", &s(&repo.root)]);

    let new = ok(
        &inst,
        &[
            "worktree",
            "create",
            "login-fix",
            "--project",
            "app",
            "--agent",
            "claude",
            "--prompt",
            "do P",
        ],
    );
    assert_eq!(new["created"], true, "{new}");
    let t = new["agent_terminal"].as_str().unwrap().to_owned();
    assert!(t.starts_with("t_"), "{new}");
    let path = new["worktree"]["path"].as_str().unwrap().to_owned();
    let id = session(&inst, &t);
    assert_eq!(
        launch_of(&inst, &t),
        (
            vec!["claude".into(), "--session-id".into(), id, "--".into(), "do P".into()],
            path.clone()
        )
    );

    // `--existing login-fix` names the branch checked out in that worktree: it is reused, with a new agent tab.
    let reused = ok(
        &inst,
        &[
            "worktree",
            "create",
            "other",
            "--project",
            "app",
            "--existing",
            "login-fix",
            "--agent",
            "claude",
            "--prompt",
            "do P2",
        ],
    );
    assert_eq!(reused["created"], false, "{reused}");
    assert_eq!(reused["worktree"]["path"], path.as_str());
    let second = reused["agent_terminal"].as_str().unwrap().to_owned();
    assert_ne!(second, t);
    let id = session(&inst, &second);
    assert_eq!(
        launch_of(&inst, &second),
        (
            vec!["claude".into(), "--session-id".into(), id, "--".into(), "do P2".into()],
            path
        )
    );
}

#[test]
fn spawn_result_shape() {
    // AC-CLI-26.
    let inst = Instance::builder().fake_harnesses(&["claude", "codex"]).build();
    let dir = inst.path("src/w");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = s(&dir);
    for (harness, session) in [("claude", true), ("codex", false)] {
        let r = ok(&inst, &["agent", "spawn", harness, "--cwd", &dir]);
        let mut keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut want = vec!["focused", "harness", "persistence", "prompt", "terminal"];
        if session {
            want.push("session_id");
        }
        want.sort_unstable();
        assert_eq!(keys, want, "{r}");
        assert_eq!(
            (
                &r["harness"],
                &r["terminal"]["harness"],
                &r["terminal"]["running"],
                &r["prompt"]
            ),
            (
                &Value::from(harness),
                &Value::from(harness),
                &Value::Bool(true),
                &Value::from("none")
            ),
            "{r}"
        );
        assert!(r["persistence"].is_string(), "{r}");
    }
}
