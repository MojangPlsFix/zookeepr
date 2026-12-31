//! E2E-07 · Worktree removal refusals and timeout, M2 slice: the refusals for the main checkout, a locked and a
//! dirty worktree (CLI and the app's remove dialog), the bounded exit wait held open by
//! `ZOOKEEPR_TEST_HOLD=worktree.remove.wait_exit` until the virtual clock passes it, the successful forced removal
//! after the release, branch handling and no automatic cleanup. `e2e_07_caller_inside_and_missing_on_resume` (M3)
//! adds the caller-inside case through a fake agent (step 2) and the missing worktree on resume (step 7).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::repo::ran;
use zookeepr_testkit::{
    Dirty, GitFixture, Must, PATIENCE, Repo, TestApp, TreeDigest, procs, tree_digest, wait_for, zk_journey,
};

use crate::app_steps::connected;
use crate::git_steps::{err, id_of, listed, ok, path_of, s, select_worktree, shim_runs};

/// The hold point this journey arms.
const WAIT_EXIT: &str = "worktree.remove.wait_exit";

/// What a refused or timed-out removal must leave as it was: the worktree's tree, every branch tip and the
/// worktree's `.git/worktrees/<id>`.
type Snapshot = (TreeDigest, BTreeMap<String, String>, TreeDigest);

fn snapshot(repo: &Repo, wt: &Path) -> Snapshot {
    (tree_digest(wt), repo.branches(), tree_digest(&repo.admin_dir(wt)))
}

#[track_caller]
fn assert_unchanged(before: &Snapshot, repo: &Repo, wt: &Path, what: &str) {
    let after = snapshot(repo, wt);
    before.0.assert_same(&after.0, &format!("{what}: the worktree"));
    assert_eq!(before.1, after.1, "{what}: the branches");
    before.2.assert_same(&after.2, &format!("{what}: .git/worktrees/<id>"));
}

/// The live `zk-test-block` processes of the instance.
fn blockers(inst: &zookeepr_testkit::Instance) -> usize {
    procs::scan(inst.base(), false)
        .iter()
        .filter(|p| p.cmdline.contains("zk-test-block") && procs::alive(p.pid, p.stat.start))
        .count()
}

/// The terminals `terminal.list` reports as running.
fn running(wire: &mut TestApp) -> Vec<String> {
    wire.ok("terminal.list", json!({}))
        .as_array()
        .must("terminal.list")
        .iter()
        .filter(|t| t["running"] == true)
        .map(id_of)
        .collect()
}

/// The `op_…` id in a `timeout` hint.
fn op_in(error: &Value) -> String {
    let hint = error["hint"].as_str().must("a timeout hint");
    let at = hint.find("op_").must(format!("an op id in {hint:?}"));
    hint[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// The app's remove dialog on worktree `id`, confirmed.
fn remove_in_app(app: &mut AppDriver, id: &str) {
    select_worktree(app, id);
    app.action("worktree.remove");
    app.wait(json!({"path": "$.dialog.title", "eq": "Remove a worktree?"}));
    app.click("dialog.btn:action");
}

/// Says yes to the question about the program that runs there.
fn end_program(app: &mut AppDriver) {
    app.wait(json!({"path": "$.dialog.title", "eq": "Close a running program?"}));
    app.click("dialog.btn:action");
}

zk_journey! {
    id = "E2E-07", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_07_worktree_removal_refusals_and_timeout(j) {
        let inst = j.instance(|b| b.git_fixture().virtual_clock().bootstrap_env("ZOOKEEPR_TEST_HOLD", WAIT_EXIT));
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").build();
        ok(&inst, &["project", "add", s(&repo.root)]);
        let mut made = BTreeMap::new();
        for name in ["wt-clean", "wt-dirty", "wt-locked", "wt-busy", "wt-merged", "wt-gone"] {
            let w = ok(&inst, &["worktree", "create", name, "--project", "app"])["worktree"].clone();
            made.insert(name, (id_of(&w), path_of(&w)));
        }
        let wt = |name: &str| -> (String, PathBuf) { made[name].clone() };
        let main = listed(&inst, "app", "main");
        repo.commit(&wt("wt-clean").1, "unpushed.txt");
        repo.make_dirty(&wt("wt-dirty").1, Dirty { staged: 1, unstaged: 1, untracked: 1, conflicted: 1 });
        repo.lock(&wt("wt-locked").1, "usb");

        let block = inst.helper("zk-test-block");
        let block = s(&block);
        let mut wire = TestApp::connect(&inst);
        let control = wire.terminal(&[block], Some(&repo.root));
        let dirty_term = wire.terminal(&[block], Some(&wt("wt-dirty").1));
        let busy = [
            wire.terminal(&[block], Some(&wt("wt-busy").1)),
            wire.terminal(&[block, "--ignore-hup"], Some(&wt("wt-busy").1)),
        ];
        wait_for("4 running programs", PATIENCE, || (blockers(&inst) == 4).then_some(()));

        j.step("refusals: main, locked (even forced), dirty with its counts; nothing changes", &["AC-WTREE-19"], || {
            let main_before = tree_digest(&repo.root);
            err(&inst, &["worktree", "remove", &id_of(&main), "--force"], "is_main_worktree");
            main_before.assert_same(&tree_digest(&repo.root), "the main checkout");

            let (locked, locked_path) = wt("wt-locked");
            let before = snapshot(&repo, &locked_path);
            for force in [false, true] {
                let mut args = vec!["worktree", "remove", locked.as_str()];
                args.extend(force.then_some("--force"));
                err(&inst, &args, "locked_worktree");
            }
            assert_unchanged(&before, &repo, &locked_path, "locked");

            let (dirty, dirty_path) = wt("wt-dirty");
            let before = snapshot(&repo, &dirty_path);
            let e = err(&inst, &["worktree", "remove", &dirty], "dirty_worktree");
            let message = e["message"].as_str().must("message");
            for part in ["1 staged", "1 unstaged", "1 untracked", "1 conflicted"] {
                assert!(message.contains(part), "{message}");
            }
            assert_unchanged(&before, &repo, &dirty_path, "dirty");
            assert_eq!(blockers(&inst), 4, "terminals close only after the guards pass");
            let live = running(&mut wire);
            assert!(live.contains(&dirty_term) && live.contains(&control), "{live:?}");
        });
        j.step("refusals: the same in the app's remove dialog", &["AC-WTREE-19"], || {
            let mut app = AppDriver::launch(&inst);
            connected(&mut app);
            remove_in_app(&mut app, &id_of(&main));
            end_program(&mut app);
            app.wait(json!({"path": "$.notice.text", "contains": "is the main checkout and stays"}));
            let (locked, locked_path) = wt("wt-locked");
            let before = snapshot(&repo, &locked_path);
            remove_in_app(&mut app, &locked);
            app.wait(json!({"path": "$.notice.text", "contains": "is locked and stays"}));
            assert_unchanged(&before, &repo, &locked_path, "locked, from the app");
            let (dirty, dirty_path) = wt("wt-dirty");
            let before = snapshot(&repo, &dirty_path);
            remove_in_app(&mut app, &dirty);
            end_program(&mut app);
            app.wait(json!({"path": "$.dialog.title", "eq": "Discard uncommitted changes?"}));
            app.click("dialog.btn:cancel");
            app.wait(json!({"path": "$.dialog", "exists": false}));
            assert_unchanged(&before, &repo, &dirty_path, "dirty, from the app");
            assert_eq!(blockers(&inst), 4, "every terminal keeps running");
            app.kill();
        });

        let (busy_id, busy_path) = wt("wt-busy");
        let busy_before = snapshot(&repo, &busy_path);
        let op = j.step("timeout: the CLI deadline passes first and names the operation", &["AC-WTREE-27"], || {
            let out = inst
                .cli()
                .env("ZOOKEEPR_TEST_CLI_DEADLINE_MS", "500")
                .args(["worktree", "remove", busy_id.as_str(), "--force"])
                .run();
            op_in(out.assert_err("timeout"))
        });
        j.step("timeout: a held exit wait ends in timeout on the virtual clock; nothing is removed", &[
            "AC-WTREE-21", "AC-WTREE-27",
        ], || {
            wait_for("the busy terminals closed", PATIENCE, || (blockers(&inst) == 2).then_some(()));
            let pending = wire.ok("op.result", json!({"op": op}));
            assert_eq!(pending["state"], "pending", "held until the clock passes 10 s: {pending}");
            inst.clock().advance(Duration::from_secs(10));
            let done = wait_for(&format!("{op} done"), PATIENCE, || {
                let v = wire.ok("op.result", json!({"op": op}));
                (v["state"] == "done").then_some(v)
            });
            assert_eq!(done["result"]["err"]["code"], "timeout", "{done}");
            assert!(shim_runs(&inst, &["worktree", "remove"]).is_empty(), "git never removed it");
            assert!(busy_path.is_dir());
            assert_unchanged(&busy_before, &repo, &busy_path, "after the timeout");
            let live = running(&mut wire);
            assert!(live.contains(&control), "the control terminal keeps running: {live:?}");
            assert!(busy.iter().all(|t| !live.contains(t)), "{live:?}");
        });
        j.step("release: a forced removal closes the terminals first and drops untracked and ignored files", &[
            "AC-WTREE-21", "AC-WTREE-20",
        ], || {
            assert_eq!(wire.ok("test.release", json!({"point": WAIT_EXIT}))["released"], true);
            let again = [
                wire.terminal(&[block], Some(&busy_path)),
                wire.terminal(&[block, "--ignore-hup"], Some(&busy_path)),
            ];
            wait_for("2 new programs", PATIENCE, || (blockers(&inst) == 4).then_some(()));
            std::fs::write(busy_path.join("notes.txt"), "untracked\n").must("write notes.txt");
            let modules = busy_path.join("node_modules").join("x");
            std::fs::create_dir_all(&modules).must("create node_modules");
            std::fs::write(modules.join("i.js"), "1\n").must("write i.js");
            let removed = ok(&inst, &["worktree", "remove", &busy_id, "--force"]);
            assert_eq!(removed["removed"], true, "{removed}");
            let mut closed: Vec<&str> =
                removed["terminals_closed"].as_array().must("terminals_closed").iter().filter_map(Value::as_str).collect();
            closed.sort_unstable();
            let mut want = [again[0].as_str(), again[1].as_str()];
            want.sort_unstable();
            assert_eq!(closed, want);
            assert_eq!(blockers(&inst), 2, "both programs exited; the others run on");
            assert!(!busy_path.exists());
            let g14 = shim_runs(&inst, &["worktree", "remove"]);
            assert_eq!(g14.len(), 1, "{g14:?}");
            assert!(ran(&g14[0], &["worktree", "remove", "--force"]), "{}", g14[0]);
            let live = running(&mut wire);
            assert!(live.contains(&control) && live.contains(&dirty_term), "{live:?}");
        });

        j.step("branches: kept with an unpushed warning; --delete-branch is a safe -d", &[
            "AC-WTREE-22", "AC-WTREE-23",
        ], || {
            let (clean, _) = wt("wt-clean");
            let tip = repo.rev(&repo.root, "wt-clean");
            let removed = ok(&inst, &["worktree", "remove", &clean]);
            assert_eq!(
                (&removed["removed"], &removed["branch"], &removed["branch_deleted"]),
                (&json!(true), &json!("wt-clean"), &json!(false)),
                "{removed}"
            );
            let warnings = removed["warnings"].as_array().must("warnings");
            assert!(
                matches!(warnings.as_slice(), [w] if w.as_str().is_some_and(|w| w.contains('1') && w.contains("wt-clean"))),
                "{warnings:?}"
            );
            assert_eq!(repo.rev(&repo.root, "wt-clean"), tip);
            assert!(shim_runs(&inst, &["branch"]).is_empty(), "no branch call without --delete-branch");

            let (merged, _) = wt("wt-merged");
            let removed = ok(&inst, &["worktree", "remove", &merged, "--delete-branch"]);
            assert_eq!(removed["branch_deleted"], true, "{removed}");
            assert_eq!(shim_runs(&inst, &["branch", "-d", "wt-merged"]).len(), 1);
            assert!(shim_runs(&inst, &["-D"]).is_empty());
            assert!(!repo.has_ref("refs/heads/wt-merged"));
        });
        j.step("no automatic cleanup: the prunable worktree and the kept branches stay", &["AC-WTREE-25"], || {
            let (_, gone) = wt("wt-gone");
            let admin = repo.admin_dir(&gone);
            // Windows: now and then an antivirus scan holds the emptied directory for a few ms, right after a
            // background status refresh read it, and the delete fails with a sharing violation meanwhile. No process
            // holds it then (`sys_windows::pids_using` lists none: a filesystem filter's open), so this retries.
            wait_for("wt-gone deleted outside zookeepr", PATIENCE, || std::fs::remove_dir_all(&gone).ok());
            let listed = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
            let row = listed.as_array().must("worktrees").iter().find(|w| w["branch"] == "wt-gone").must("wt-gone").clone();
            assert!(row["prunable"].as_str().is_some_and(|why| !why.is_empty()), "listed as prunable: {row}");
            inst.clock().advance(Duration::from_secs(600));
            ok(&inst, &["core", "restart"]);
            ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
            assert!(admin.is_dir(), ".git/worktrees/<id> is still there");
            for branch in ["wt-clean", "wt-dirty", "wt-locked", "wt-busy", "wt-gone"] {
                assert!(repo.has_ref(&format!("refs/heads/{branch}")), "{branch} is kept");
            }
            for words in [&["worktree", "prune"][..], &["gc"], &["-D"]] {
                assert!(shim_runs(&inst, words).is_empty(), "{words:?} never runs");
            }
            assert_eq!(shim_runs(&inst, &["worktree", "remove"]).len(), 3, "only the three removals asked for");
        });
    }
}

/// The record state of terminal `t` in `workspace.json`.
fn record_state(inst: &zookeepr_testkit::Instance, t: &str) -> Value {
    inst.workspace_json()
        .and_then(|w| {
            w["terminals"]
                .as_array()
                .and_then(|ts| ts.iter().find(|r| r["id"] == t).cloned())
        })
        .map_or(Value::Null, |r| r["state"].clone())
}

zk_journey! {
    id = "E2E-07", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_07_caller_inside_and_missing_on_resume(j) {
        let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").build();
        inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
        inst.fake().script("hold.zkfake", "print ready\nwait ctl\nwait ctl\n");
        ok(&inst, &["project", "add", s(&repo.root)]);
        let busy = ok(&inst, &["worktree", "create", "wt-busy", "--project", "app", "--agent", "claude"]);
        let (busy_id, busy_path) = (id_of(&busy["worktree"]), path_of(&busy["worktree"]));
        let agent = busy["agent_terminal"].as_str().must("agent_terminal").to_owned();
        let pid_of = |t: &str| -> u64 {
            wait_for("the fake launch", PATIENCE, || {
                inst.fake().launches().into_iter().find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t)
            })["pid"]
                .as_u64()
                .must("pid")
        };
        let pid = pid_of(&agent);

        j.step("caller inside: the agent's own `worktree remove current --force` is refused", &["AC-CLI-43"], || {
            let before = snapshot(&repo, &busy_path);
            inst.fake().ctl(pid).send("cli worktree remove current --force");
            let call = wait_for("the agent's remove", PATIENCE, || inst.fake().cli_calls(pid).first().cloned());
            let envelope: Value = serde_json::from_str(call["stdout"].as_str().must("stdout")).must("envelope");
            assert_eq!((&call["exit"], &envelope["error"]["code"]), (&json!(1), &json!("caller_inside")), "{call}");
            assert_unchanged(&before, &repo, &busy_path, "caller inside");
            assert!(shim_runs(&inst, &["worktree", "remove"]).is_empty());
            let listed = ok(&inst, &["terminal", "list"]);
            let row = listed.as_array().must("terminals").iter().find(|t| t["id"] == agent.as_str()).must("agent").clone();
            assert_eq!(row["running"], true, "the caller keeps running: {row}");
            assert!(ok(&inst, &["worktree", "list", "--project", "app"]).to_string().contains(&busy_id));
        });

        j.step("missing worktree on resume: its terminals stop, nothing spawns", &["AC-RESUME-12"], || {
            let shell = ok(&inst, &["terminal", "new", "--cwd", s(&busy_path)])["id"].as_str().must("id").to_owned();
            let launches = inst.fake().launches().len();
            let mut daemon = inst.daemon();
            // The holder too: the terminals are lost and come back through resume.
            daemon.kill9_with_holders();
            daemon.wait_exit(PATIENCE);
            wait_for("wt-busy deleted outside zookeepr", PATIENCE, || std::fs::remove_dir_all(&busy_path).ok());
            inst.start_daemon_direct();
            for t in [&agent, &shell] {
                wait_for(&format!("{t} stopped"), PATIENCE, || {
                    (record_state(&inst, t) == json!({"type": "stopped", "reason": "worktree_missing"})).then_some(())
                });
            }
            assert_eq!(inst.fake().launches().len(), launches, "nothing spawns");
            let listed = ok(&inst, &["terminal", "list"]);
            assert!(listed.as_array().must("terminals").iter().all(|t| t["running"] == false), "{listed}");
        });
    }
}
