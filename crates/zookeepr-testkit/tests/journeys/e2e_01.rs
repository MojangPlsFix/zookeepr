//! E2E-01 · First run to a seen agent, M2 slice (steps 1–4): first run, add project, and the three worktree
//! sources through the real app (`AppDriver`): a new branch from `origin/main` (with the `from…` ref step), an
//! existing local branch and a remote-only branch checked out as its tracking branch. Steps 5–9 (agents,
//! notifications) join with M3.

use std::path::MAIN_SEPARATOR;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::repo::{ran, shim_args};
use zookeepr_testkit::{GitFixture, Must, PATIENCE, Repo, eventually, procs, zk_journey};

use crate::app_steps::{connected, copy, shows};
use crate::git_steps::{err, ok, results, s, select_row, select_worktree, shim_runs, tree_row, until};

/// The state files AC-PERSIST-01 names.
const STATE_FILES: [&str; 7] = [
    "workspace.json",
    "core.json",
    "core.log",
    "core.lock",
    "spawn.lock",
    "ui.json",
    "app.lock",
];

/// Opens the New worktree palette on the current project and types `query`.
fn new_worktree(app: &mut AppDriver, query: &str) {
    app.keys_for("worktree.create");
    app.wait(json!({"path": "$.palette.path", "eq": copy("palette_new_worktree_path")}));
    app.type_text(query);
    app.wait(json!({"path": "$.palette.query", "eq": query}));
}

/// Types the rest of a path into the open Add project step and submits it; waits for `projects` projects.
fn submit_path(app: &mut AppDriver, rest: &str, projects: usize) {
    app.type_text(rest);
    app.keys("enter");
    app.wait(json!({"path": "$.projects", "len": projects}));
    app.wait(json!({"path": "$.palette", "exists": false}));
}

zk_journey! {
    id = "E2E-01", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_01_first_run_to_worktrees(j) {
        let inst = j.instance(|b| b.git_fixture());
        let repo = Repo::builder(&inst)
            .origin("app", |o| o.commits("main", 2).branch("hotfix/login-fix", 1))
            .clone("app")
            .clone("b/app")
            .local_branch("feat/local", "main", 1)
            .build();
        let src = inst.path("src");
        let worktrees = src.join("app.worktrees");
        // A directory inside the main checkout (empty, so not dirt).
        std::fs::create_dir_all(repo.root.join("sub").join("dir")).must("create sub/dir");

        let mut app = AppDriver::launch(&inst);
        j.step("first run: environment buttons and the empty panel", &["AC-STATE-01"], || {
            let state = connected(&mut app);
            let rail = state["rail"].as_array().must("rail");
            assert_eq!(rail.len(), 1, "the native environment only: {state:#}");
            assert_eq!(rail[0]["id"], "native");
            assert_eq!(state["projects"], json!([]));
            assert_eq!(state["tabs"], json!([]));
            let state = until(&mut app, "the empty panel's action", |state| {
                shows(state, "panel.tree.add_project").then(|| state.clone())
            });
            for absent in ["panel.filter", "panel.tree.header.count"] {
                assert!(!shows(&state, absent), "no {absent} on first run");
            }
        });
        j.step("first run: the state files, versioned; the app's only path is a core connect", &[
            "AC-PERSIST-01", "AC-PERSIST-24", "AC-CORE-09", "AC-PROTO-41",
        ], || {
            let dir = inst.state();
            // The app's cosmetic writes are debounced on its virtual clock.
            app.advance(Duration::from_millis(600));
            let missing = || -> Vec<&str> { STATE_FILES.iter().copied().filter(|f| !dir.join(f).exists()).collect() };
            let deadline = std::time::Instant::now() + PATIENCE;
            while !missing().is_empty() {
                assert!(std::time::Instant::now() < deadline, "missing state files: {:?}", missing());
                std::thread::sleep(zookeepr_testkit::POLL);
            }
            // `workspace.json` is at schema 2 since M2.D1 (git projects; version 1 documents are migrated).
            for (name, version) in [("workspace.json", 2), ("core.json", 1), ("ui.json", 1)] {
                let text = std::fs::read_to_string(dir.join(name)).must(name);
                let doc: Value = serde_json::from_str(&text).must(name);
                assert_eq!(doc["version"], version, "{name}: {doc}");
            }
            assert_eq!(inst.workspace_json().must("workspace.json")["env"], "native");
            let native = dir.join("envs").join("native.json");
            let text = std::fs::read_to_string(&native).must("envs/native.json after one app start");
            let doc: Value = serde_json::from_str(&text).must("envs/native.json");
            assert_eq!((&doc["version"], &doc["env"]), (&json!(1), &json!("native")), "{doc}");
            let bridges = app.bridges();
            let [(env, pid)] = bridges.as_slice() else { panic!("one bridge: {bridges:?}") };
            assert_eq!((env.as_str(), *pid != app.pid()), ("native", true));
            let bridge = procs::scan(inst.base(), false).into_iter().find(|p| p.pid == *pid).must("the bridge");
            assert!(bridge.cmdline.contains("core") && bridge.cmdline.contains("connect"), "{}", bridge.cmdline);
            assert_eq!(inst.daemon().core_status()["app_attached"], true);
            eventually("core.json holds the pushed settings and display", PATIENCE, || {
                inst.core_json().is_some_and(|c| c.get("settings").is_some() && c.get("display").is_some())
            });
        });

        j.step("add project: the empty panel's action opens the path step, completed through fs.complete", &[
            "AC-STATE-02", "AC-STATE-24",
        ], || {
            let state = app.query();
            assert!(shows(&state, "panel.tree.add_project"), "{state:#}");
            app.click("panel.tree.add_project");
            app.wait(json!({"path": "$.prompt_open", "eq": true}));
            app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
            app.type_text(&format!("{}{MAIN_SEPARATOR}", s(&src)));
            let want = [src.join("app"), src.join("b"), src.join("origin")];
            until(&mut app, "the completions of <h>/src/", |state| {
                let rows = results(state);
                want.iter().all(|p| rows.contains(&format!("path:{}", s(p)))).then_some(())
            });
        });
        j.step("add project: a path inside the checkout resolves to the main checkout", &["AC-PROJ-05"], || {
            submit_path(&mut app, &format!("app{MAIN_SEPARATOR}sub{MAIN_SEPARATOR}dir"), 1);
            let listed = ok(&inst, &["project", "list"]);
            let [project] = listed.as_array().must("projects").as_slice() else { panic!("one project: {listed}") };
            assert_eq!(
                (&project["kind"], &project["name"], &project["default_branch"]),
                (&json!("git"), &json!("app"), &json!("main"))
            );
            assert_eq!(std::path::Path::new(project["root"].as_str().must("root")), repo.root);
        });
        j.step("add project: a second clone with the same name gets a suffix", &["AC-PROJ-07"], || {
            app.action("project.add");
            app.wait(json!({"path": "$.prompt_open", "eq": true}));
            submit_path(&mut app, s(&repo.clones[1]), 2);
            let listed = ok(&inst, &["project", "list"]);
            let names: Vec<&str> = listed.as_array().must("projects").iter().filter_map(|p| p["name"].as_str()).collect();
            assert_eq!(names, ["app", "app-2"]);
        });

        let main = ok(&inst, &["worktree", "list", "--project", "app"])[0].clone();
        assert_eq!(main["main"], true);
        select_worktree(&mut app, main["id"].as_str().must("main id"));
        let fresh = repo.push_upstream_commit("main");
        let login = j.step("new worktree: Create rows, then from… origin/main", &[
            "AC-WT-01", "AC-WT-02", "AC-WT-07",
        ], || {
            new_worktree(&mut app, "login-fix");
            until(&mut app, "the Create rows, then the branches", |state| {
                let rows = results(state);
                (rows.first().map(String::as_str) == Some("create:login-fix")
                    && rows.get(1).map(String::as_str) == Some("create_from:login-fix")
                    && state["palette"]["selected"] == "create:login-fix"
                    && rows.iter().any(|k| k == "branch:origin/hotfix/login-fix"))
                .then_some(())
            });
            select_row(&mut app, "create_from:login-fix");
            app.keys("enter");
            app.wait(json!({"path": "$.palette.path", "eq": "New worktree › login-fix › from ›"}));
            until(&mut app, "the ref rows, the base first", |state| {
                (results(state).first().map(String::as_str) == Some("ref:origin/main")
                    && state["palette"]["selected"] == "ref:origin/main")
                    .then_some(())
            });
            app.keys("enter");
            tree_row(&mut app, "login-fix")
        });
        j.step("new worktree: one create from a fetched origin/main at the sibling path, a focused shell", &[
            "AC-WT-05", "AC-WT-06", "AC-WTREE-01", "AC-WTREE-08",
        ], || {
            let id = login["id"].as_str().must("id");
            let path = worktrees.join("login-fix");
            assert_eq!(std::path::Path::new(login["path"].as_str().must("path")), path);
            app.wait(json!({"path": "$.selected_worktree", "eq": id}));
            let state = app.wait(json!({"path": "$.tabs", "len": 1}));
            assert_eq!(state["tabs"][0]["active"], true, "{state:#}");
            assert_eq!(state["palette"], Value::Null, "no program or prompt step: {state:#}");
            let adds = shim_runs(&inst, &["worktree", "add"]);
            assert_eq!(adds.len(), 1, "exactly one create: {adds:?}");
            assert!(ran(&adds[0], &["--no-track", "-b", "login-fix"]), "{}", adds[0]);
            let fetches = shim_runs(&inst, &["fetch", "--quiet", "--no-tags", "origin", "main"]);
            assert_eq!(fetches.len(), 1, "one bounded fetch: {fetches:?}");
            let start = |l: &Value| l["start_ns"].as_str().and_then(|n| n.parse::<u128>().ok()).must("start_ns");
            assert!(start(&fetches[0]) < start(&adds[0]), "the fetch runs before worktree add");
            assert_eq!(repo.rev(&path, "HEAD"), fresh, "based on the fetched origin/main");
            let upstream = repo.try_git(&path, &["rev-parse", "--verify", "--quiet", "login-fix@{u}"]);
            assert!(!upstream.status.success(), "the new branch has no upstream");
        });
        j.step("new worktree: the row's git status comes from git", &["AC-GIT-10"], || {
            let path = worktrees.join("login-fix");
            let tracked = path.join("main-1.txt");
            let text = std::fs::read_to_string(&tracked).must("read main-1.txt");
            std::fs::write(&tracked, format!("{text}wip\n")).must("change main-1.txt");
            let listed = ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
            let row = listed.as_array().must("worktrees").iter().find(|w| w["branch"] == "login-fix").must("login-fix").clone();
            let status = &row["status"];
            assert_eq!(
                (&status["upstream"], &status["ahead"], &status["behind"], &status["unstaged"], &status["staged"]),
                (&Value::Null, &json!(0), &json!(0), &json!(1), &json!(0)),
                "{row}"
            );
            assert!(row.get("base").is_none() && status.get("base_ahead").is_none(), "{row}");
            std::fs::write(&tracked, text).must("restore main-1.txt");
        });

        j.step("existing local branch: listed alone, checked out as is, no fetch", &["AC-WTREE-10"], || {
            let fetches = shim_runs(&inst, &["fetch"]).len();
            new_worktree(&mut app, "feat/local");
            until(&mut app, "the local branch row first, no Create rows", |state| {
                let rows = results(state);
                (rows.first().map(String::as_str) == Some("branch:feat/local")
                    && !rows.iter().any(|k| k.starts_with("create")))
                .then_some(())
            });
            app.keys("enter");
            let row = tree_row(&mut app, "feat/local");
            let path = worktrees.join("feat-local");
            assert_eq!(std::path::Path::new(row["path"].as_str().must("path")), path);
            assert_eq!(repo.rev(&path, "HEAD"), repo.rev(&repo.root, "feat/local"));
            let add = shim_runs(&inst, &["worktree", "add"]).pop().must("the add");
            let args = shim_args(&add);
            assert!(args.last().is_some_and(|b| b == "feat/local") && !ran(&add, &["-b"]), "{add}");
            assert_eq!(shim_runs(&inst, &["fetch"]).len(), fetches, "no fetch");
            assert!(shim_runs(&inst, &["config"]).is_empty(), "no git config written");
        });
        j.step("remote branch: checked out as its tracking branch", &["AC-WTREE-11", "AC-WT-09"], || {
            new_worktree(&mut app, "hotfix/login-fix");
            select_row(&mut app, "branch:origin/hotfix/login-fix");
            app.keys("enter");
            let row = tree_row(&mut app, "hotfix/login-fix");
            let path = std::path::PathBuf::from(row["path"].as_str().must("path"));
            assert_eq!(path.parent(), Some(worktrees.as_path()), "a sibling worktree: {}", path.display());
            let upstream = repo.git(&repo.root, &["rev-parse", "--abbrev-ref", "hotfix/login-fix@{u}"]);
            assert_eq!(upstream.trim(), "origin/hotfix/login-fix");
            let add = shim_runs(&inst, &["worktree", "add"]).pop().must("the add");
            assert!(ran(&add, &["--track", "-b", "hotfix/login-fix"]), "{add}");
            err(&inst, &["worktree", "create", "nope", "--existing", "origin/nope", "--project", "app"], "invalid_branch");
        });
        assert!(inst.git_shim_log().iter().all(|l| l["env"]["SHIM_GIT_CONFIG"] == "gitconfig"));
    }
}
