//! E2E-08 · Reuse an existing worktree, M2 slice: a branch checked out outside `<repo>.worktrees/` by plain git is
//! opened from the New worktree palette and returned by the CLI, a zookeepr worktree's branch is returned as is, a
//! taken new-branch name is refused with the `--existing` hint, and a remote branch with a local twin uses the
//! local branch, and (M3) `--agent` starts an agent with its prompt in the reused worktree. The palette step is the
//! f3-reuse scene (rows, selection, end texts); its pixels are the UI suite's golden (AC-WT-13).

use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Must, Repo, zk_journey};

use crate::app_steps::{connected, copy};
use crate::git_steps::{err, id_of, listed, ok, results, s, select_worktree, shim_runs, until};

/// The git calls that would create something: a fetch or a `worktree add`.
fn creating(inst: &zookeepr_testkit::Instance) -> usize {
    shim_runs(inst, &["fetch"]).len() + shim_runs(inst, &["worktree", "add"]).len()
}

zk_journey! {
    id = "E2E-08", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_08_reuse_an_existing_worktree(j) {
        let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
        inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
        inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
        let repo = Repo::builder(&inst)
            .origin("app", |o| o.commits("main", 2).branch("feat/q", 1))
            .clone("app")
            .local_branch("feat/y", "main", 1)
            .local_branch("feat/z", "main", 1)
            .local_branch("feat/y2", "main", 1)
            .local_branch("feat/q", "main", 2)
            .linked_elsewhere("feat/y", "elsewhere/y")
            .build();
        let elsewhere = inst.path("elsewhere").join("y");
        let siblings = inst.path("src").join("app.worktrees");
        ok(&inst, &["project", "add", s(&repo.root)]);
        let z = ok(&inst, &["worktree", "create", "z", "--existing", "feat/z", "--project", "app"]);
        assert_eq!(z["created"], true, "{z}");

        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        select_worktree(&mut app, &id_of(&listed(&inst, "app", "main")));
        j.step("palette: a branch checked out outside zookeepr is offered as that worktree, opened without a create", &[
            "AC-WT-08", "AC-WTREE-13", "AC-WT-04", "AC-WT-13",
        ], || {
            let before = creating(&inst);
            app.keys_for("worktree.create");
            app.type_text("feat/y");
            app.wait(json!({"path": "$.palette.query", "eq": "feat/y"}));
            // The rows are complete once the core's branch list is in (`feat/y2` matches the query too).
            let state = until(&mut app, "every branch row", |state| {
                results(state).iter().any(|k| k == "branch:feat/y2").then(|| state.clone())
            });
            let rows = results(&state);
            assert_eq!(rows.first().map(String::as_str), Some("branch:feat/y"), "the checked-out branch first: {rows:?}");
            assert_eq!(state["palette"]["selected"], "branch:feat/y", "and selected");
            assert!(!rows.iter().any(|k| k.starts_with("create")), "no Create rows: {rows:?}");
            let end = |key: &str| -> Value {
                let at = rows.iter().position(|k| k == key).unwrap_or_else(|| panic!("no row {key}: {rows:?}"));
                state["palette"]["ends"][at].clone()
            };
            let open = json!(copy("open_worktree_end"));
            assert_eq!(end("branch:feat/y"), open, "a branch checked out outside zookeepr: {state:#}");
            let age = end("branch:feat/y2");
            let age = age.as_str().must("an age end text");
            assert!(age != open && (age == "now" || age.trim_end_matches(char::is_alphabetic).ends_with(|c: char| c.is_ascii_digit())), "{age}");
            app.keys("enter");
            let y = listed(&inst, "app", "feat/y");
            assert_eq!(Path::new(y["path"].as_str().must("path")), elsewhere);
            let state = app.wait(json!({"path": "$.selected_worktree", "eq": id_of(&y)}));
            assert_eq!(state["palette"], Value::Null, "{state:#}");
            assert_eq!(creating(&inst), before, "no fetch, no worktree add");
        });
        j.step("CLI: the same branch returns that worktree; nothing is created under app.worktrees", &["AC-WTREE-13"], || {
            let before = creating(&inst);
            let y = ok(&inst, &["worktree", "create", "y", "--existing", "feat/y", "--project", "app"]);
            assert_eq!((&y["created"], &y["branch_created"]), (&json!(false), &json!(false)), "{y}");
            assert_eq!(Path::new(y["worktree"]["path"].as_str().must("path")), elsewhere);
            assert!(!siblings.join("y").exists(), "nothing under app.worktrees/");
            let again = ok(&inst, &["worktree", "create", "z", "--existing", "feat/z", "--project", "app"]);
            assert_eq!((&again["created"], &again["worktree"]["id"]), (&json!(false), &z["worktree"]["id"]), "{again}");
            assert_eq!(creating(&inst), before, "no fetch, no worktree add");
        });
        j.step("CLI with --agent: the reused worktree, an agent started there with the prompt", &["AC-AGENT-45"], || {
            let made = ok(&inst, &[
                "worktree", "create", "z", "--existing", "feat/z", "--project", "app", "--agent", "claude", "--prompt",
                "fix it",
            ]);
            assert_eq!((&made["created"], &made["worktree"]["id"]), (&json!(false), &z["worktree"]["id"]), "{made}");
            let t = made["agent_terminal"].as_str().must("agent_terminal").to_owned();
            // The harness runs when the CLI returns (`terminal list`); its own record follows its start.
            let listed = ok(&inst, &["terminal", "list"]);
            let row = listed.as_array().must("terminals").iter().find(|x| x["id"] == t.as_str()).must("listed").clone();
            assert_eq!(row["running"], true, "{row}");
            let launch = zookeepr_testkit::wait_for("the agent's launch", zookeepr_testkit::PATIENCE, || {
                inst.fake().launches().into_iter().find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
            });
            let args = zookeepr_testkit::fake_harness::launch_argv(&launch);
            assert_eq!((args[0].as_str(), args[2].as_str(), args[3].as_str()), ("--session-id", "--", "fix it"), "{launch}");
            assert_eq!(Path::new(launch["cwd"].as_str().must("cwd")), Path::new(z["worktree"]["path"].as_str().must("path")));
        });
        j.step("a new branch whose name is taken is refused with the --existing hint", &["AC-WTREE-12"], || {
            let tip = repo.rev(&repo.root, "feat/y2");
            let e = err(&inst, &["worktree", "create", "y2", "--branch", "feat/y2", "--project", "app"], "invalid_branch");
            let hint = e["hint"].as_str().must("hint");
            assert!(hint.contains("--existing feat/y2"), "{hint}");
            assert!(!siblings.join("y2").exists(), "no directory");
            assert_eq!(repo.rev(&repo.root, "feat/y2"), tip);
        });
        j.step("a remote branch with a local twin uses the local branch, its upstream unchanged", &["AC-WTREE-11"], || {
            let tip = repo.rev(&repo.root, "feat/q");
            let q = ok(&inst, &["worktree", "create", "q", "--existing", "origin/feat/q", "--project", "app"]);
            assert_eq!((&q["created"], &q["branch_created"]), (&json!(true), &json!(false)), "{q}");
            assert_eq!(q["worktree"]["branch"], "feat/q");
            let path = q["worktree"]["path"].as_str().must("path");
            assert_eq!(repo.rev(Path::new(path), "HEAD"), tip, "the local branch, not origin's");
            let upstream = repo.try_git(&repo.root, &["rev-parse", "--verify", "--quiet", "feat/q@{u}"]);
            assert!(!upstream.status.success(), "no upstream was set");
        });
    }
}
