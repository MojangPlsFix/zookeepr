//! E2E-02 · An agent drives zookeepr while the window is closed, through the real app (`AppDriver`) and a fake
//! `claude` whose `cli` commands run inside its PTY (`fake/<pid>.cli.jsonl`): tray-only `status`, `worktree
//! current`, a worktree created with a `codex` agent, `agent wait` and `agent output` on it, `notify`, then the
//! window reopened on the same bridge, and the same commands with the app quit.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::{GitFixture, Instance, Must, PATIENCE, Repo, TestApp, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::git_steps::{ok, s, select_worktree, tree_row};

/// Codex: working until `next`, then done.
const CODEX_TURN: &str = "print codex-ready\nemit 7501 state=working app=codex\nwait ctl\n\
emit 7501 state=done app=codex\nprint tests-added\nwait ctl\n";
/// The driving `claude`: it only runs what the test sends it.
const DRIVER: &str = "print driver-ready\nwait ctl\nwait ctl\n";

/// The fake `claude` in terminal `t`: its pid and control channel.
struct Agent<'a> {
    inst: &'a Instance,
    pid: u64,
    ctl: Ctl,
}

impl Agent<'_> {
    /// Runs `zookeepr <args>` inside the agent's PTY; returns the logged record (`argv, exit, stdout, stderr`).
    fn cli(&self, args: &str) -> Value {
        let before = self.inst.fake().cli_calls(self.pid).len();
        self.ctl.send(&format!("cli {args}"));
        wait_for(&format!("the agent's `zookeepr {args}`"), PATIENCE, || {
            self.inst.fake().cli_calls(self.pid).get(before).cloned()
        })
    }

    /// `cli <args>`, which must succeed; its `result`.
    #[track_caller]
    fn ok(&self, args: &str) -> Value {
        let record = self.cli(args);
        let envelope: Value = serde_json::from_str(record["stdout"].as_str().must("stdout")).must("an envelope");
        assert!(
            record["exit"] == 0 && envelope["ok"] == true,
            "`zookeepr {args}` in the agent: {record}"
        );
        envelope["result"].clone()
    }
}

/// The fake launch of terminal `t`.
fn launch_of(inst: &Instance, t: &str) -> Value {
    wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t)
    })
}

/// The first `PATH` entry holding `zookeepr`.
fn which_zookeepr(path: &str) -> Option<PathBuf> {
    let exe = format!("zookeepr{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(path).map(|d| d.join(&exe)).find(|p| p.is_file())
}

/// The toasts recorded for terminal `t` of `kind`.
fn toasts(state: &Value, t: &str, kind: &str) -> usize {
    state["toasts"].as_array().map_or(0, |all| {
        all.iter().filter(|x| x["terminal"] == t && x["kind"] == kind).count()
    })
}

zk_journey! {
    id = "E2E-02", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_02_agent_drives_window_closed(j) {
        let inst = j.instance(|b| {
            b.git_fixture().fake_harnesses(&["claude", "codex"]).bootstrap_env("ZOOKEEPR_TEST_HOLD", "agent.wait")
        });
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").build();
        inst.fake().plan(
            "[[launch]]\nharness = \"codex\"\nargv = [\"**\"]\nscript = \"codex-turn.zkfake\"\n\
             [codex]\nhelp_lists_no_daemon = true\n[default]\nscript = \"driver.zkfake\"\n",
        );
        inst.fake().script("codex-turn.zkfake", CODEX_TURN);
        inst.fake().script("driver.zkfake", DRIVER);
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        ok(&inst, &["project", "add", s(&repo.root)]);
        let created = ok(&inst, &["worktree", "create", "login-fix", "--project", "app", "--agent", "claude"]);
        let t = created["agent_terminal"].as_str().must("agent_terminal").to_owned();
        let wt = created["worktree"]["id"].as_str().must("worktree id").to_owned();
        let launch = launch_of(&inst, &t);
        let agent = Agent { inst: &inst, pid: launch["pid"].as_u64().must("pid"), ctl: inst.fake().ctl(launch["pid"].as_u64().must("pid")) };
        select_worktree(&mut app, &wt);
        app.click(&format!("tabs.tab:{t}"));
        app.wait(json!({"path": "$.active_tab", "eq": t}));
        let bridges = app.bridges();

        j.step("close the window: tray-only, and `status` from the agent shows the unfocused app", &[
            "AC-TRAY-01", "AC-CORE-41", "AC-CORE-51",
        ], || {
            app.window_close();
            let state = app.wait(json!({"path": "$.window_open", "eq": false}));
            assert_eq!((&state["window"], &state["ids"]), (&Value::Null, &json!([])), "{state:#}");
            assert!(app.wait_exit(Duration::ZERO).is_none(), "the app keeps running");
            // The app tells its cores in a message of its own, after its state shows the closed window.
            wait_for("the core to hear of it", PATIENCE, || {
                (ok(&inst, &["status"])["app"]["focused"] == false).then_some(())
            });
            let status = agent.ok("status");
            assert_eq!(status["core"]["app_attached"], true, "{status}");
            assert_eq!(status["app"]["focused"], false, "{status}");
            assert!(status["app"].get("visible_terminal").is_none_or(Value::is_null), "{status}");
            assert_eq!(inst.daemon().core_status()["app_attached"], true);
        });

        j.step("the agent inspects: its worktree, its caller context, the daemon's build of zookeepr", &[
            "AC-WTREE-29", "AC-CLI-40", "AC-CLI-09", "AC-UPG-05", "AC-PKG-25", "AC-SHELL-20",
        ], || {
            let current = agent.ok("worktree current");
            assert_eq!((&current["id"], &current["branch"]), (&json!(wt), &json!("login-fix")), "{current}");
            let status = agent.ok("status");
            let caller = &status["caller"];
            assert_eq!((&caller["terminal"], &caller["worktree"]), (&json!(t), &json!(wt)), "{status}");
            assert!(caller["project"].is_string(), "{status}");
            let env = &launch["env"];
            let bin_dir = PathBuf::from(env["ZOOKEEPR_BIN_DIR"].as_str().must("ZOOKEEPR_BIN_DIR"));
            let found = which_zookeepr(env["PATH"].as_str().must("PATH")).must("zookeepr on the agent's PATH");
            assert_eq!(found.parent(), Some(bin_dir.as_path()), "command -v zookeepr is the bin dir's");
            assert_eq!(bin_dir, inst.layout().state.join("terminal-bin"), "the bin dir of whichever core serves");
            let core = agent.ok("core status");
            let version = inst.command(&found).arg("--version").output().must("zookeepr --version");
            let version = String::from_utf8_lossy(&version.stdout).into_owned();
            let build = core["build"].as_str().must("build");
            assert!(version.contains(build), "core build {build} vs --version {version}");
        });

        let mut viewer = TestApp::connect_as(&inst, "cli");
        viewer.subscribe();
        let activations = app.query()["activations"].clone();
        let (t2, api_path) = j.step("the agent creates a worktree with codex: at once, headless, no focus", &[
            "AC-AGENT-45", "AC-AGENT-24", "AC-AGENT-34", "AC-AGENT-35", "AC-CLI-26", "AC-PROTO-08", "AC-PROTO-43",
            "AC-CLI-14",
        ], || {
            let made = agent.ok("worktree create api-fix --agent codex --prompt \"add tests\"");
            let t2 = made["agent_terminal"].as_str().must("agent_terminal").to_owned();
            assert_eq!(made["focused"], false, "{made}");
            let api_path = made["worktree"]["path"].as_str().must("path").to_owned();
            let codex = launch_of(&inst, &t2);
            assert_eq!(codex["argv"], json!(["--no-daemon", "--", "add tests"]), "{codex}");
            assert_eq!(Path::new(codex["cwd"].as_str().must("cwd")), Path::new(&api_path));
            let status = agent.ok("status");
            assert_eq!(made["persistence"], status["core"]["persistence"], "{made} vs {status}");
            let grid = inst.core_json().must("core.json")["display"]["grid"].clone();
            let read = agent.ok(&format!("terminal read {t2}"));
            assert_eq!(json!([read["cols"], read["rows"]]), grid, "the last display.set grid: {read}");
            viewer.until("the codex upsert", |v| {
                v.events.iter().any(|e| serde_json::to_value(e).is_ok_and(|e| e["ev"] == "upsert" && e.to_string().contains(&t2)))
            });
            viewer.drain_for(Duration::from_millis(100));
            let focus = viewer.events.iter().filter_map(|e| serde_json::to_value(e).ok()).filter(|e| e["ev"] == "focus_requested").count();
            assert_eq!(focus, 0, "no focus_requested");
            assert_eq!(app.query()["activations"], activations, "the app was not asked to focus");
            (t2, api_path)
        });

        let codex_ctl = inst.fake().ctl(launch_of(&inst, &t2)["pid"].as_u64().must("pid"));
        j.step("the agent waits for codex's turn and reads its screen without resizing it", &["AC-CLI-28", "AC-CLI-24"], || {
            let before = inst.fake().cli_calls(agent.pid).len();
            agent.ctl.send(&format!("cli agent wait {t2} --until turn-end"));
            wait_for("the wait at its hold", PATIENCE, || {
                inst.core_log().contains("test hold: agent.wait waits for its release").then_some(())
            });
            codex_ctl.next();
            let released = zookeepr_testkit::wire::RawConn::connect(inst.socket())
                .must("connect")
                .call("test.release", json!({"point": "agent.wait"}))
                .must("test.release");
            assert!(matches!(&released, zookeepr_proto::msg::Reply::Ok(v) if v["released"] == true), "{released:?}");
            let record = wait_for("the wait's result", PATIENCE, || inst.fake().cli_calls(agent.pid).get(before).cloned());
            let envelope: Value = serde_json::from_str(record["stdout"].as_str().must("stdout")).must("envelope");
            assert_eq!(envelope["result"]["reason"], "done", "{record}");
            let size = agent.ok(&format!("terminal read {t2}"));
            let output = agent.ok(&format!("agent output {t2}"));
            assert!(output["text"].as_str().must("text").contains("tests-added"), "{output}");
            let after = agent.ok(&format!("terminal read {t2}"));
            assert_eq!((&size["cols"], &size["rows"]), (&after["cols"], &after["rows"]), "the PTY was not resized");
        });

        j.step("notify while tray-only: shown, a toast tagged with the caller, and codex's completion toast", &[
            "AC-CLI-32", "AC-NOTIF-08", "AC-TRAY-15",
        ], || {
            let shown = agent.ok("notify \"tests added\"");
            assert_eq!(shown["shown"], true, "{shown}");
            let state = wait_for("the toasts", PATIENCE, || {
                // The end of the turn is told once it stood for a second (AC-NOTIF-26).
                app.advance(Duration::from_secs(1));
                let state = app.query();
                (toasts(&state, &t, "notify") == 1 && toasts(&state, &t2, "done") == 1).then_some(state)
            });
            assert_eq!(state["window_open"], false, "tray-only: {state:#}");
        });

        j.step("reopen: api-fix and its codex tab, the same bridge, a mirror equal to the daemon", &[
            "AC-CORE-41", "AC-PROTO-17",
        ], || {
            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
            let row = tree_row(&mut app, "api-fix");
            assert_eq!(Path::new(row["path"].as_str().must("path")), Path::new(&api_path));
            select_worktree(&mut app, row["id"].as_str().must("id"));
            app.click(&format!("tabs.tab:{t2}"));
            app.wait(json!({"path": "$.screen", "contains": "tests-added"}));
            assert_eq!(app.bridges(), bridges, "the same bridge, no reconnect");
            let stream = viewer.attach(&t2, 80, 24, false);
            viewer.until_painted(stream);
            let read = viewer.read(&t2, 24);
            viewer.mirror(stream).assert_matches(&read);
        });

        j.step("no app: the agent's commands still work; focus is not shown and never replayed", &[
            "AC-CLI-11", "AC-CLI-14",
        ], || {
            app.leave();
            let status = agent.ok("status");
            assert_eq!(status["core"]["app_attached"], false, "{status}");
            assert!(agent.ok("agent list").as_array().is_some_and(|a| a.len() == 2));
            let shell = agent.ok(&format!("terminal new --cwd {} --focus", s(Path::new(&api_path))));
            assert_eq!(shell["focused"], false, "{shell}");
            let shown = agent.ok("notify late");
            assert_eq!(shown["shown"], false, "{shown}");
            app.relaunch();
            let state = connected(&mut app);
            assert_eq!(state["activations"], 0, "no replayed focus: {state:#}");
            assert_ne!(state["active_tab"], shell["id"], "{state:#}");
        });
    }
}
