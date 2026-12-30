//! E2E-01 · First run to a seen agent through the real app (`AppDriver`). `e2e_01_first_run_to_worktrees` (M2,
//! steps 1–4): first run, add project, and the three worktree sources: a new branch from `origin/main` (with the
//! `from…` ref step), an existing local branch and a remote-only branch checked out as its tracking branch.
//! `e2e_01_agent_blocked_to_seen` (M3, steps 5–9): an agent with a prompt, blocked while unfocused, the toast
//! focusing its tab, done while watched (seen) and done while not watched. The prompt comes from the CLI form
//! (`worktree create --agent --prompt`): the app has no prompt step (DECISIONS, user 2026-12-14).

use std::path::MAIN_SEPARATOR;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::repo::{ran, shim_args};
use zookeepr_testkit::{GitFixture, Must, PATIENCE, Repo, eventually, procs, zk_journey};

use crate::app_steps::{connected, copy, shows};
use crate::git_steps::{err, ok, results, s, select_row, select_worktree, shim_runs, tree_row, tree_worktree, until};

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
            // `workspace.json` is at schema 3 and `ui.json` at 10 (older documents are migrated).
            for (name, version) in [("workspace.json", 3), ("core.json", 1), ("ui.json", 11)] {
                let text = std::fs::read_to_string(dir.join(name)).must(name);
                let doc: Value = serde_json::from_str(&text).must(name);
                assert_eq!(doc["version"], version, "{name}: {doc}");
            }
            assert_eq!(inst.workspace_json().must("workspace.json")["env"], "native");
            let native = dir.join("envs").join("native.json");
            let text = std::fs::read_to_string(&native).must("envs/native.json after one app start");
            let doc: Value = serde_json::from_str(&text).must("envs/native.json");
            assert_eq!((&doc["version"], &doc["env"]), (&json!(2), &json!("native")), "{doc}");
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

/// The `claude-turn.zkfake` of the journey: working, blocked on "Allow edit?" until `y` is typed, then done.
const CLAUDE_TURN: &str = "emit 7501 state=working app=claude\nwait ctl\n\
emit 7501 state=blocked app=claude kind=permission msg=\"Allow edit?\"\nwait input y\n\
emit 7501 state=working app=claude\nemit 7501 state=done app=claude\nwait ctl\n";
/// A second agent's turn: working then done on `next`.
const SECOND_TURN: &str = "wait ctl\nemit 7501 state=working app=claude\nemit 7501 state=done app=claude\nwait ctl\n";

/// The fake launch of terminal `t` and its control channel.
fn launch_of(inst: &zookeepr_testkit::Instance, t: &str) -> (Value, zookeepr_testkit::fake::Ctl) {
    let launch = zookeepr_testkit::wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t)
    });
    let ctl = inst.fake().ctl(launch["pid"].as_u64().must("pid"));
    (launch, ctl)
}

/// The row of terminal `t` in the query list `list` (`attention`, `agents`, `strip`).
fn row<'a>(state: &'a Value, list: &str, key: &str, t: &str) -> Option<&'a Value> {
    state[list].as_array()?.iter().find(|r| r[key] == t)
}

/// The toasts recorded for terminal `t`.
fn toasts_for(state: &Value, t: &str) -> Vec<Value> {
    state["toasts"]
        .as_array()
        .map(|all| all.iter().filter(|x| x["terminal"] == t).cloned().collect())
        .unwrap_or_default()
}

/// Every surface shows terminal `t` in `status` (AC-STAT-14): the tab glyph, the tree glyph of its worktree, the
/// Agents row, and, for blocked, the Attention row, the rail badge and the title count.
fn surfaces_agree(state: &Value, t: &str, worktree: &str, status: &str) -> bool {
    let tab = row(state, "strip", "id", t).is_some_and(|r| r["status"] == status);
    let agent = row(state, "agents", "tab", t).is_some_and(|r| r["status"] == status);
    let tree = state["worktrees"]
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["id"] == worktree))
        .is_some_and(|w| w["status"] == status);
    let attention = row(state, "attention", "tab", t);
    let blocked = status == "blocked";
    let attention_ok = if blocked || status == "done" {
        attention.is_some_and(|r| r["status"] == status)
    } else {
        attention.is_none()
    };
    let badge = if blocked { json!("1") } else { Value::Null };
    let title = if blocked { "(1) zookeepr" } else { "zookeepr" };
    tab && agent && tree && attention_ok && state["rail"][0]["badge"] == badge && state["title"] == title
}

/// `agent list` row of `t`.
fn agent_listed(inst: &zookeepr_testkit::Instance, t: &str) -> Value {
    ok(inst, &["agent", "list"])
        .as_array()
        .and_then(|a| a.iter().find(|r| r["terminal"] == t).cloned())
        .unwrap_or_else(|| panic!("agent list has no {t}"))
}

zk_journey! {
    id = "E2E-01", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_01_agent_blocked_to_seen(j) {
        let inst = j.instance(|b| {
            b.git_fixture().fake_harnesses(&["claude"]).virtual_clock().bootstrap_env("ZOOKEEPR_TEST_HOLD", "agent.wait")
        });
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").build();
        inst.fake().plan(
            "[[launch]]\nharness = \"claude\"\nargv = [\"**\"]\nscript = \"claude-turn.zkfake\"\ntimes = 1\n\
             [default]\nscript = \"second.zkfake\"\n",
        );
        inst.fake().script("claude-turn.zkfake", CLAUDE_TURN);
        inst.fake().script("second.zkfake", SECOND_TURN);
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        ok(&inst, &["project", "add", s(&repo.root)]);

        let (t, wt) = j.step("agent with a prompt: created with the worktree, the prompt one argv element", &[
            "AC-WTREE-16", "AC-AGENT-22", "AC-AGENT-26",
        ], || {
            let created = ok(&inst, &[
                "worktree", "create", "login-fix", "--project", "app", "--agent", "claude", "--prompt", "fix the login bug",
            ]);
            let t = created["agent_terminal"].as_str().must("agent_terminal").to_owned();
            assert_eq!(created["focused"], false, "{created}");
            let wt = created["worktree"]["id"].as_str().or_else(|| created["id"].as_str()).must("worktree id").to_owned();
            let (launch, _) = launch_of(&inst, &t);
            let u = agent_listed(&inst, &t)["session_id"].as_str().must("session_id").to_owned();
            assert_eq!(zookeepr_testkit::fake_harness::launch_argv(&launch), ["--session-id", u.as_str(), "--", "fix the login bug"], "{launch}");
            assert_eq!(launch["stdin_bytes_first_50ms"], 0, "nothing typed into the PTY: {launch}");
            let listed = ok(&inst, &["terminal", "list"]);
            let term = listed.as_array().must("terminals").iter().find(|x| x["id"] == t.as_str()).must("listed").clone();
            assert_eq!(term["running"], true, "{term}");
            (t, wt)
        });
        let (_, ctl) = launch_of(&inst, &t);
        select_worktree(&mut app, &wt);
        app.click(&format!("tabs.tab:{t}"));
        app.wait(json!({"path": "$.active_tab", "eq": t}));

        j.step("the working report reaches the app", &["AC-AGENT-19"], || {
            until(&mut app, "working on every surface", |state| surfaces_agree(state, &t, &wt, "working").then_some(()));
            assert_eq!(agent_listed(&inst, &t)["state"], "working");
        });

        let shim_status = || shim_runs(&inst, &["status"]).len();
        let quiet = j.step("blocked while unfocused: one toast, the title count, every surface agrees, no git", &[
            "AC-NOTIF-01", "AC-TRAY-13", "AC-NOTIF-10", "AC-TRAY-23", "AC-STAT-14", "AC-GIT-14",
        ], || {
            app.window_focus(false);
            app.wait(json!({"path": "$.focus", "eq": false}));
            inst.clock().advance(Duration::from_secs(5));
            // A barrier: the worktree create's refresh may still run (its status scans after its listing, slow on
            // a loaded machine), and the advance may have fired a trigger queued while focused. An explicit
            // refresh returns only once those and its own are applied, so no git runs from here on.
            ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
            let before = shim_status();
            ctl.send("emit 133 D;0");
            ctl.next();
            until(&mut app, "blocked on every surface", |state| surfaces_agree(state, &t, &wt, "blocked").then_some(()));
            // It is told of once it stood for a second (AC-NOTIF-26).
            app.advance(Duration::from_secs(1));
            let toasts = toasts_for(&app.query(), &t);
            assert_eq!(toasts.len(), 1, "exactly one toast: {toasts:?}");
            assert_eq!(toasts[0]["kind"], "blocked", "{toasts:?}");
            assert_eq!(agent_listed(&inst, &t)["state"], "blocked");
            // Past the 300 ms debounce of the 133 D and the agent's state change: no git while unfocused.
            inst.clock().advance(Duration::from_secs(2));
            ok(&inst, &["agent", "list"]);
            let runs = shim_runs(&inst, &["status"]);
            assert_eq!(runs.len(), before, "no git while unfocused: {:#?}", runs.get(before..));
            before
        });

        j.step("the toast focuses the exact tab; a focus request from a CLI connection moves focus", &[
            "AC-NOTIF-09", "AC-TRAY-18", "AC-PROTO-40",
        ], || {
            let toast = toasts_for(&app.query(), &t)[0]["id"].as_str().must("toast id").to_owned();
            app.toast_activate(&toast).must("activate the toast");
            let state = app.wait(json!({"path": "$.active_tab", "eq": t}));
            assert_eq!(state["selected_worktree"], wt.as_str(), "{state:#}");
            assert_eq!(state["rail"][0]["selected"], true);
            app.wait(json!({"path": "$.window_open", "eq": true}));
            let mut conn = zookeepr_testkit::wire::RawConn::connect_as(inst.socket(), "cli").must("cli connection");
            let wt_path = tree_worktree(&state, "login-fix").must("login-fix")["path"].as_str().must("path").to_owned();
            let reply = conn.call("terminal.new", json!({"cwd": wt_path, "focus": true})).must("terminal.new");
            let zookeepr_proto::msg::Reply::Ok(made) = reply else { panic!("terminal.new: {reply:?}") };
            assert_eq!(made["focused"], true, "{made}");
            let shell = made["id"].as_str().must("id").to_owned();
            app.wait(json!({"path": "$.active_tab", "eq": shell}));
            app.click(&format!("tabs.tab:{t}"));
            app.wait(json!({"path": "$.active_tab", "eq": t}));
            app.window_focus(true);
            app.wait(json!({"path": "$.focus", "eq": true}));
            // The worktree marked stale while unfocused is refreshed on focus.
            eventually("the stale worktree refreshed on focus", PATIENCE, || shim_status() > quiet);
        });

        j.step("done while watched: no toast, seen in the daemon, the wait returns done", &[
            "AC-NOTIF-04", "AC-AGENT-10", "AC-STAT-10", "AC-CLI-27", "AC-CLI-28",
        ], || {
            let toasts = toasts_for(&app.query(), &t).len();
            let waiter = {
                let cli = inst.cli().args(["agent", "wait", t.as_str(), "--until", "turn-end"]);
                std::thread::spawn(move || cli.run())
            };
            zookeepr_testkit::wait_for("the wait at its hold", PATIENCE, || {
                inst.core_log().contains("test hold: agent.wait waits for its release").then_some(())
            });
            app.type_text("y");
            let released = zookeepr_testkit::wire::RawConn::connect(inst.socket())
                .must("connect")
                .call("test.release", json!({"point": "agent.wait"}))
                .must("test.release");
            assert!(matches!(&released, zookeepr_proto::msg::Reply::Ok(v) if v["released"] == true), "{released:?}");
            let out = waiter.join().must("the waiter");
            let result = out.assert_ok();
            assert_eq!((&result["reason"], &result["timed_out"]), (&json!("done"), &json!(false)), "{result}");
            until(&mut app, "idle on every surface", |state| surfaces_agree(state, &t, &wt, "idle").then_some(()));
            let listed = agent_listed(&inst, &t);
            assert_eq!((&listed["state"], &listed["seen"]), (&json!("idle"), &json!(true)), "{listed}");
            for key in ["terminal", "harness", "state", "since_ms", "seen", "project", "worktree"] {
                assert!(listed.get(key).is_some(), "agent list lacks {key}: {listed}");
            }
            app.advance(Duration::from_secs(1));
            assert_eq!(toasts_for(&app.query(), &t).len(), toasts, "no toast for a watched terminal");
        });

        j.step("done while not watched: one completion toast; focusing the tab marks it seen", &["AC-NOTIF-03"], || {
            let spawned = ok(&inst, &["agent", "spawn", "claude", "--worktree", &wt]);
            let t2 = spawned["terminal"]["id"].as_str().or_else(|| spawned["id"].as_str()).must("id").to_owned();
            let (_, ctl2) = launch_of(&inst, &t2);
            until(&mut app, "the second agent's tab", |state| row(state, "strip", "id", &t2).map(|_| ()));
            assert_eq!(app.query()["active_tab"], t.as_str(), "the first agent stays shown");
            ctl2.next();
            until(&mut app, "done on the second agent", |state| surfaces_agree(state, &t2, &wt, "done").then_some(()));
            app.advance(Duration::from_secs(1));
            let toasts = toasts_for(&app.query(), &t2);
            assert_eq!(toasts.len(), 1, "one completion toast: {toasts:?}");
            assert_eq!(toasts[0]["kind"], "done");
            app.click(&format!("tabs.tab:{t2}"));
            until(&mut app, "the second agent seen", |state| surfaces_agree(state, &t2, &wt, "idle").then_some(()));
            assert_eq!(agent_listed(&inst, &t2)["seen"], true);
        });
    }
}
