//! E2E-04 · Crash, auto-resume, safe mode, Resume all — step 1 (wire level, M1): `kill -9` of the daemon, the
//! stale socket replaced by the next lock holder, the start classified `crash`, the terminal created just before
//! the kill durable and resumed by the next daemon (D41), and the virtual clock continuing across daemons. The
//! resume order, backoff and safe mode (steps 2–5) are INT-10 (`resume_e2e`).
//! Windows ("one crash"): the kill is `TerminateProcess`.
//!
//! `e2e_04_crash_banner` (M2.X4, `AppDriver`) is step 1 seen from the real app: the disconnected banner and title
//! while the test holds `spawn.lock` (so the stale socket stays until the next lock holder), then the app's own
//! reconnect autostarting the replacement, which classifies the start `crash`.

use std::io::ErrorKind;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::clock::VIRTUAL_EPOCH_MS;
use zookeepr_testkit::wire::{connect, socket_kind};
use zookeepr_testkit::{BlockHandle, PATIENCE, TestApp, procs, wait_for, zk_journey};

use super::app_steps::{connected, connection_banners, copy, new_shell_tab, shows, wait_no_connection_banner};

const ONE_SECOND: Duration = Duration::from_secs(1);

zk_journey! {
    id = "E2E-04", milestone = "M1", platforms = "linux,windows", tier = "fast",
    fn e2e_04_crash_restart(j) {
        let inst = j.instance(|b| b.virtual_clock());
        let clock = inst.clock();
        let block = BlockHandle::new(&inst);
        let mut app = TestApp::connect(&inst);
        app.subscribe();
        let mut before = inst.daemon();
        assert_eq!(clock.advance(Duration::from_secs(5)), VIRTUAL_EPOCH_MS + 5_000);

        let terminal = j.step(
            "kill -9 right after terminal.new: the bridge ends, the socket is stale",
            &["AC-PERSIST-14", "AC-PROTO-35"],
            || {
                let id = app.terminal(&[inst.helper("zk-test-block").to_str().unwrap(), &block.arg()], None);
                // The holder too: the terminal is lost, not kept running.
                before.kill9_with_holders();
                // How fast SIGKILL takes effect is the OS's, not under test.
                before.wait_exit(zookeepr_testkit::PATIENCE);
                assert_eq!(app.wait_closed(ONE_SECOND), Some(0), "the bridge exits 0 at the daemon's EOF");
                assert_eq!(socket_kind(inst.socket()), Some(true), "the stale socket remains");
                let refused = connect(inst.socket()).expect_err("nobody listens");
                assert_eq!(refused.kind(), ErrorKind::ConnectionRefused);
                id
            },
        );

        j.step(
            "the next unmanaged call autostarts a replacement classified crash",
            &["AC-CORE-06", "AC-PERSIST-13"],
            || {
                // The project the terminal was made in is durable too.
                let projects = inst.cli().args(["project", "list"]).run().assert_ok().clone();
                assert_eq!(projects.as_array().map(Vec::len), Some(1), "{projects}");
                let after = inst.daemon();
                assert!(!after.same_process(&before), "a new daemon serves");
                assert!(after.is_alive() && !before.is_alive());
                assert_eq!(after.core_status()["start_class"], "crash");
                assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
            },
        );

        j.step("the terminal created before the kill is resumed by the new daemon", &["AC-PERSIST-14"], || {
            let mut app = TestApp::connect(&inst);
            // D41: the lost record turns pending and then runs again; a missing record fails at once.
            wait_for("the terminal to be resumed", PATIENCE, || {
                let list = app.ok("terminal.list", json!({}));
                let record = list
                    .as_array()
                    .expect("terminal list")
                    .iter()
                    .find(|t| t["id"] == terminal.as_str())
                    .unwrap_or_else(|| panic!("{terminal} lost across the crash: {list}"));
                (record["running"] == true).then_some(())
            });
        });

        j.step("virtual time continues across daemons", &[], || {
            assert_eq!(clock.advance(ONE_SECOND), VIRTUAL_EPOCH_MS + 6_000);
            assert_eq!(clock.now_ms(), VIRTUAL_EPOCH_MS + 6_000);
        });
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-04", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_04_crash_banner(j) {
        let inst = j.instance(|b| b.virtual_clock());
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        app.add_folder_project("proj");
        let tab = new_shell_tab(&mut app);
        let mut before = inst.daemon();
        let spawn_lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(inst.layout().spawn_lock())
            .expect("open spawn.lock");

        j.step(
            "kill -9: the app shows the disconnected banner and title; the stale socket waits for the lock holder",
            &["AC-STATE-08", "AC-CORE-06"],
            || {
                spawn_lock.lock().expect("hold spawn.lock");
                before.kill9_with_holders();
                before.wait_exit(PATIENCE);
                let state = app.wait(json!({"path": "$.banners", "contains": "disconnected"}));
                assert_eq!(state["phase"], "disconnected", "{state:#}");
                assert_eq!(state["title"], copy("window_title_reconnecting"), "{state:#}");
                assert!(shows(&state, "term.banner:disconnected"), "{state:#}");
                assert_eq!(state["tabs"][0]["id"], tab.as_str(), "the tab stays, frozen: {state:#}");
                // The app's bridge waits on the lock: nobody replaced the stale socket.
                assert_eq!(socket_kind(inst.socket()), Some(true), "the stale socket remains");
                let refused = connect(inst.socket()).expect_err("nobody listens");
                assert_eq!(refused.kind(), ErrorKind::ConnectionRefused);
                assert!(inst.serve_processes().is_empty(), "no core serve while the lock is held");
            },
        );

        j.step(
            "the lock is free: the app's reconnect autostarts a replacement classified crash; the banner clears",
            &["AC-CORE-06", "AC-PERSIST-13", "AC-PERSIST-14"],
            || {
                spawn_lock.unlock().expect("release spawn.lock");
                let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
                let state = if connection_banners(&state).is_empty() { state } else { wait_no_connection_banner(&mut app) };
                assert_eq!(state["title"], copy("window_title"), "{state:#}");
                let after = inst.daemon();
                assert!(!after.same_process(&before), "a new daemon serves");
                assert_eq!(state["core_pid"], after.pid, "{state:#}");
                assert_eq!(after.core_status()["start_class"], "crash");
                assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
                // The terminal created before the kill is still a record; D41 resumes it.
                let mut wire = TestApp::connect_as(&inst, "cli");
                wait_for("the tab's terminal to be resumed", PATIENCE, || {
                    let list = wire.ok("terminal.list", json!({}));
                    let record = list
                        .as_array()
                        .and_then(|l| l.iter().find(|t| t["id"] == tab.as_str()))
                        .unwrap_or_else(|| panic!("{tab} lost across the crash: {list}"));
                    (record["running"] == true).then_some(())
                });
                app.wait(json!({"path": "$.tabs[0].id", "eq": tab}));
            },
        );
        drop(app);
        inst.assert_sentinels_untouched();
    }
}

/// The Codex session the first `codex` registers through OSC 7577.
const U3: &str = "0b4c5c1e-1111-4222-8333-444455556666";
/// The resume hold point.
const RESUME_SPAWN: &str = "resume.spawn";

/// Codex's recorded registration form (see `codex_session.rs`), its volatile fields as placeholders.
fn codex_fixture() -> String {
    use zookeepr_testkit::script::base64;
    format!(
        "pid={{pid}}:time={{time}}:argv={},{},{{uuid64}}:cwd={}:mac={{mac}}",
        base64(b"/usr/lib/node_modules/@openai/codex/vendor/x86_64-unknown-linux-musl/codex/codex"),
        base64(b"resume"),
        base64(b"/home/user/src/app"),
    )
}

/// `zookeepr <args>` (unmanaged), which must succeed; its `result`.
#[track_caller]
fn cli_ok(inst: &zookeepr_testkit::Instance, args: &[&str]) -> serde_json::Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Terminal `t`'s record in `workspace.json`, once the store wrote it.
fn find_record(inst: &zookeepr_testkit::Instance, t: &str) -> Option<serde_json::Value> {
    inst.workspace_json().and_then(|w| {
        w["terminals"]
            .as_array()
            .and_then(|ts| ts.iter().find(|r| r["id"] == t).cloned())
    })
}

/// Terminal `t`'s record in `workspace.json`.
fn record(inst: &zookeepr_testkit::Instance, t: &str) -> serde_json::Value {
    find_record(inst, t).unwrap_or_else(|| panic!("no record {t}"))
}

/// Terminal `t` as `terminal list` shows it.
fn listed(inst: &zookeepr_testkit::Instance, t: &str) -> serde_json::Value {
    cli_ok(inst, &["terminal", "list"])
        .as_array()
        .and_then(|ts| ts.iter().find(|x| x["id"] == t).cloned())
        .unwrap_or_else(|| panic!("{t} is not listed"))
}

/// The fake's launches of terminal `t`, in order (`--help` probes aside).
fn launches(inst: &zookeepr_testkit::Instance, t: &str) -> Vec<serde_json::Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

/// Waits until every terminal of `shells` and `agents` runs again after a resume, moving the virtual clock on by the
/// 250 ms agent resumes keep between their launches (`resume::sched::SPACING_MS`, User decisions 2026-12-19).
fn all_running(inst: &zookeepr_testkit::Instance, shells: &[&String], agents: &[&String]) {
    for n in 1..agents.len() {
        wait_for(&format!("{n} agents running"), PATIENCE, || {
            (agents.iter().filter(|t| listed(inst, t)["running"] == true).count() >= n).then_some(())
        });
        inst.clock().advance(Duration::from_millis(250));
    }
    for t in shells.iter().chain(agents) {
        wait_for(&format!("{t} running"), PATIENCE, || {
            (listed(inst, t)["running"] == true).then_some(())
        });
    }
}

/// `test.release {point}` on the current daemon; whether the point was held.
fn release(inst: &zookeepr_testkit::Instance, point: &str) -> bool {
    let reply = zookeepr_testkit::wire::RawConn::connect(inst.socket())
        .expect("connect")
        .call("test.release", json!({"point": point}))
        .expect("test.release");
    matches!(&reply, zookeepr_proto::msg::Reply::Ok(v) if v["released"] == true)
}

/// The strip glyph of tab `t` in `state`.
fn strip_status(state: &serde_json::Value, t: &str) -> serde_json::Value {
    state["strip"]
        .as_array()
        .and_then(|s| s.iter().find(|x| x["id"] == t))
        .map_or(serde_json::Value::Null, |x| x["status"].clone())
}

/// `kill -9` of the current daemon and its PTY holder (a loss the terminals do not survive), once gone.
fn kill9(inst: &zookeepr_testkit::Instance) -> zookeepr_testkit::DaemonHandle {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    daemon
}

/// Waits until the app is connected to a daemon other than `old`; returns the new one.
fn reconnected(
    app: &mut AppDriver,
    inst: &zookeepr_testkit::Instance,
    old: &zookeepr_testkit::DaemonHandle,
) -> zookeepr_testkit::DaemonHandle {
    wait_for("a new daemon", PATIENCE, || {
        inst.try_daemon().filter(|d| !d.same_process(old) && d.is_alive())
    });
    let daemon = inst.daemon();
    app.wait(json!({"path": "$.core_pid", "eq": daemon.pid}));
    connected(app);
    daemon
}

/// The command tab's program, run in `<h>/src/app`: a script that appends `run` to `marker`, then blocks. A short
/// command line keeps the resumed note on one line of the grid.
fn command_argv(inst: &zookeepr_testkit::Instance, marker: &std::path::Path, block: &BlockHandle) -> Vec<String> {
    let exe = inst.helper("zk-test-block");
    let (exe, marker) = (exe.to_str().expect("UTF-8"), marker.to_str().expect("UTF-8"));
    #[cfg(windows)]
    {
        use zookeepr_testkit::ps_quote;
        let script = format!(
            "Add-Content -Path {} -Value run\n& {} {}\n",
            ps_quote(marker),
            ps_quote(exe),
            ps_quote(&block.arg())
        );
        std::fs::write(inst.path("src/app/cmd.ps1"), script).expect("write cmd.ps1");
        let pwsh = zookeepr_testkit::instance::pwsh();
        vec![
            pwsh.to_str().expect("UTF-8").to_owned(),
            "-NoProfile".into(),
            "-File".into(),
            "cmd.ps1".into(),
        ]
    }
    #[cfg(not(windows))]
    {
        use zookeepr_testkit::sh_quote;
        let script = format!(
            "echo run >> {}\nexec {} {}\n",
            sh_quote(marker),
            sh_quote(exe),
            sh_quote(&block.arg())
        );
        std::fs::write(inst.path("src/app/cmd.sh"), script).expect("write cmd.sh");
        vec!["sh".into(), "cmd.sh".into()]
    }
}

zk_journey! {
    id = "E2E-04", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_04_resume_order_safe_mode(j) {
        let inst = j.instance(|b| {
            b.virtual_clock().fake_harnesses(&["claude", "pi", "codex"]).bootstrap_env("ZOOKEEPR_TEST_HOLD", RESUME_SPAWN)
        });
        inst.fake().script("7577.fixture", &codex_fixture());
        inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
        inst.fake().script("reg.zkfake", &format!("emit 7577 {U3}\nprint registered\nwait ctl\n"));
        inst.fake().plan(
            "[[launch]]\nharness = \"codex\"\nscript = \"reg.zkfake\"\ntimes = 1\n[default]\nscript = \"hold.zkfake\"\n",
        );
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        // Joined part by part: the core stores the directory it resolved, in the platform's separators.
        let dir = |rel: &str| -> String {
            let mut parts = rel.split('/');
            let first = parts.next().expect("a relative path");
            let p = parts.fold(inst.path(first), |acc, part| acc.join(part));
            std::fs::create_dir_all(&p).expect("create dir");
            p.to_str().expect("UTF-8").to_owned()
        };
        let app_dir = dir("src/app");
        cli_ok(&inst, &["project", "add", &app_dir, "--folder"]);
        // A tab shown first: the app's grid is then the one `display.set` reports, which the terminals the CLI
        // creates start at, so attaching them later resizes nothing.
        let state = app.wait(json!({"path": "$.worktrees", "len": 1}));
        crate::git_steps::select_worktree(&mut app, state["worktrees"][0]["id"].as_str().expect("worktree id"));
        let first = new_shell_tab(&mut app);
        let sub = dir("src/app/sub");
        let shell_a = cli_ok(&inst, &["terminal", "new", "--cwd", &sub])["id"].as_str().expect("id").to_owned();
        let b0 = dir("src/app/b0");
        let b1 = dir("src/app/b1");
        let shell_b = cli_ok(&inst, &["terminal", "new", "--cwd", &b0])["id"].as_str().expect("id").to_owned();
        let marker = inst.path("marker");
        let block = BlockHandle::new(&inst);
        let argv = command_argv(&inst, &marker, &block);
        let mut args: Vec<&str> = vec!["terminal", "new", "--cwd", &app_dir, "--"];
        args.extend(argv.iter().map(String::as_str));
        let command = cli_ok(&inst, &args)["id"].as_str().expect("id").to_owned();
        let marker_lines = || std::fs::read_to_string(&marker).unwrap_or_default().lines().count();
        wait_for("the command ran", PATIENCE, || (marker_lines() == 1).then_some(()));
        let spawn = |harness: &str| -> (String, Option<String>) {
            let r = cli_ok(&inst, &["agent", "spawn", harness, "--cwd", &app_dir]);
            let t = r["terminal"]["id"].as_str().expect("id").to_owned();
            wait_for("the agent's launch", PATIENCE, || launches(&inst, &t).first().cloned());
            (t, r["session_id"].as_str().map(str::to_owned))
        };
        let (claude, u1) = spawn("claude");
        let (pi, u2) = spawn("pi");
        // Codex reports its session (OSC 7577, with the pane's token) from Unix launches only (D40, PLAN §Risks 8):
        // there the first Codex registers and a second one resumes by guess; on Windows the only Codex has no
        // captured id and resumes by guess itself (a second one in the worktree would stop `session_ambiguous`).
        let registers = !cfg!(windows);
        let (codex, _) = spawn("codex");
        if registers {
            wait_for("codex registered", PATIENCE, || find_record(&inst, &codex).filter(|r| r["kind"]["session_id"] == U3));
        }
        let codex2 = registers.then(|| spawn("codex").0);
        let exit_argv: Vec<&str> = if cfg!(windows) { vec!["cmd", "/c", "exit 0"] } else { vec!["sh", "-c", "exit 0"] };
        let mut args = vec!["terminal", "new", "--cwd", &app_dir, "--"];
        args.extend(exit_argv);
        let exited = cli_ok(&inst, &args)["id"].as_str().expect("id").to_owned();
        // `terminal new` wrote the record before it answered. The app closes a tab whose program exited 0
        // (AC-STATE-16), which forgets the record moments after its exit was written: either way nothing resumes it.
        wait_for("the exit", PATIENCE, || {
            let ws = inst.workspace_json()?;
            let rec = ws["terminals"].as_array()?.iter().find(|r| r["id"] == exited.as_str());
            rec.is_none_or(|r| r["state"] == json!({"type":"exited","code":0})).then_some(())
        });
        let (killed, _) = spawn("claude");
        let reply = zookeepr_testkit::wire::RawConn::connect(inst.socket())
            .expect("connect")
            .call("terminal.kill", json!({"id": killed}))
            .expect("terminal.kill");
        assert!(matches!(reply, zookeepr_proto::msg::Reply::Ok(_)), "{reply:?}");
        wait_for("the kill", PATIENCE, || (listed(&inst, &killed)["running"] == false).then_some(()));
        let agents: Vec<&String> = [&claude, &pi, &codex].into_iter().chain(codex2.as_ref()).collect();
        let shells = [&first, &shell_a, &shell_b, &command];

        let spawn_lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(inst.layout().spawn_lock())
            .expect("open spawn.lock");
        let before = j.step("crash: kill -9 with shell b's last cwd gone; the app reconnects to a crash start", &[
            "AC-PERSIST-13",
        ], || {
            spawn_lock.lock().expect("hold spawn.lock");
            let old = kill9(&inst);
            app.wait(json!({"path": "$.banners", "contains": "disconnected"}));
            // The shell's last cwd (reported by OSC 7 in use) is a directory deleted before the next start.
            let mut ws = inst.workspace_json().expect("workspace.json");
            for rec in ws["terminals"].as_array_mut().expect("terminals") {
                if rec["id"] == shell_b.as_str() {
                    rec["last_cwd"] = json!(b1);
                }
            }
            std::fs::write(inst.state().join("workspace.json"), serde_json::to_string(&ws).expect("json")).expect("write");
            std::fs::remove_dir(&b1).expect("remove b1");
            spawn_lock.unlock().expect("release spawn.lock");
            let daemon = reconnected(&mut app, &inst, &old);
            assert_eq!(daemon.core_status()["start_class"], "crash");
            daemon
        });

        j.step("resuming: the tabs show the static resuming glyph while the launches are held", &["AC-STAT-08"], || {
            for t in shells.iter().chain(agents.iter()) {
                assert_ne!(record(&inst, t)["state"]["type"], "running", "{t} waits for the hold");
            }
            let state = wait_for("a resuming tab", PATIENCE, || {
                let state = app.query();
                (strip_status(&state, &shell_a) == "resuming").then_some(state)
            });
            let title = state["strip"].as_array().and_then(|ts| ts.iter().find(|x| x["id"] == shell_a.as_str()));
            assert!(title.is_some_and(|x| x["title"].as_str().is_some_and(|s| s.ends_with(" (resuming)"))), "{state:#}");
        });

        #[cfg(windows)]
        j.step("Windows: no harness of the old tree is alive when the resumes launch", &["AC-RESUME-24"], || {
            for t in &agents {
                let first = &launches(&inst, t)[0];
                let (pid, start) = (first["pid"].as_u64().expect("pid"), first["start_time"].as_u64().expect("start"));
                assert!(!procs::alive(u32::try_from(pid).expect("pid"), start), "{t}'s old harness is gone");
            }
        });
        j.step("resume order and argv: shells first, each harness's resume form, the command as a shell", &[
            "AC-RESUME-11", "AC-RESUME-09", "AC-RESUME-01", "AC-AGENT-23", "AC-AGENT-40", "AC-RESUME-03",
            "AC-RESUME-10", "AC-STATE-21", "AC-RESUME-06", "AC-RESUME-07",
        ], || {
            assert!(release(&inst, RESUME_SPAWN), "the resume launches were held");
            all_running(&inst, &shells, &agents);
            let resumed = |t: &str| -> Vec<String> {
                let l = wait_for(&format!("{t}'s resume launch"), PATIENCE, || launches(&inst, t).get(1).cloned());
                let mut argv = vec![l["name"].as_str().expect("name").to_owned()];
                argv.extend(zookeepr_testkit::fake_harness::launch_argv(&l));
                assert_eq!((&l["prompt"], &l["stdin_bytes_first_50ms"]), (&Value::Null, &json!(0)), "{l}");
                argv
            };
            assert_eq!(resumed(&claude), ["claude", "--resume", u1.as_deref().expect("U1")]);
            assert_eq!(resumed(&pi), ["pi", "--session-id", u2.as_deref().expect("U2")]);
            let c = resumed(&codex);
            let guessed = match &codex2 {
                Some(codex2) => {
                    assert_eq!(&c[c.len() - 2..], ["resume", U3], "{c:?}");
                    codex2
                }
                None => &codex,
            };
            let g = resumed(guessed);
            assert_eq!(&g[g.len() - 2..], ["resume", "--last"], "{g:?}");
            assert_eq!(record(&inst, guessed)["session_ambiguous"], true);
            assert_eq!(listed(&inst, &shell_a)["cwd"], json!(sub), "the last cwd");
            assert_eq!(listed(&inst, &shell_b)["cwd"], json!(b0), "its last cwd is gone: the start cwd");
            #[cfg(target_os = "linux")]
            {
                // Shells start before any agent (clock ticks: a tie is allowed). Programs are the PTY holder's
                // children (PLAN §PTY holder).
                let holders: Vec<u32> = inst.home().holder_processes().iter().map(|p| p.pid).collect();
                let agent_pids: Vec<u64> = agents.iter().map(|t| launches(&inst, t)[1]["pid"].as_u64().expect("pid")).collect();
                let first_agent = agents.iter().map(|t| launches(&inst, t)[1]["start_time"].as_u64().expect("start")).min();
                let shells_started: Vec<u64> = procs::scan(inst.base(), false)
                    .into_iter()
                    .filter(|p| holders.contains(&p.stat.ppid) && !agent_pids.contains(&u64::from(p.pid)))
                    .map(|p| p.stat.start)
                    .collect();
                assert_eq!(shells_started.len(), shells.len(), "the resumed shells");
                assert!(shells_started.iter().all(|s| Some(*s) <= first_agent), "{shells_started:?} vs {first_agent:?}");
            }
            assert_eq!(marker_lines(), 1, "the command is not re-run");
            app.click(&format!("tabs.tab:{command}"));
            let note = copy("resumed_command_note").replace("{command}", &argv.join(" "));
            app.wait(json!({"path": "$.screen", "contains": note}));
            // The app closes a tab whose program exited 0, so its record is gone; either way it never runs again.
            let ws = inst.workspace_json().expect("workspace.json");
            let kept = ws["terminals"].as_array().and_then(|ts| ts.iter().find(|r| r["id"] == exited.as_str()).cloned());
            assert!(kept.is_none_or(|r| r["state"] == json!({"type":"exited","code":0})), "the exited terminal");
            assert_eq!(record(&inst, &killed)["state"], json!({"type":"stopped","reason":"user"}));
            assert_eq!(listed(&inst, &killed)["running"], false);
            assert_eq!(launches(&inst, &killed).len(), 1, "the killed agent is not resumed");
        });

        j.step("the banner clears and the shown tab resyncs", &["AC-STATE-10"], || {
            let state = wait_no_connection_banner(&mut app);
            assert_eq!(strip_status(&state, &shell_a), Value::Null, "running: no resuming glyph");
            let read = cli_ok(&inst, &["terminal", "read", &command]);
            let last = read["text"].as_str().expect("text").lines().rfind(|l| !l.trim().is_empty()).expect("a line").to_owned();
            app.wait(json!({"path": "$.screen", "contains": last.trim_end()}));
        });

        let mut current = before;
        j.step("crash loop: three kill -9s right after the starts; the third start is in safe mode", &[
            "AC-RESUME-20", "AC-STATE-14",
        ], || {
            // A fresh crash window: the first crash is older than 5 minutes now.
            inst.clock().advance(Duration::from_secs(301));
            for n in 1..=3 {
                let old = kill9(&inst);
                current = reconnected(&mut app, &inst, &old);
                assert_eq!(current.core_status()["safe_mode"], n == 3, "start {n}");
            }
            let status = cli_ok(&inst, &["status"]);
            assert_eq!(status["core"]["safe_mode"], true, "{status}");
            for t in shells.iter().chain(agents.iter()) {
                assert_eq!(record(&inst, t)["state"], json!({"type":"stopped","reason":"safe_mode"}), "{t}");
            }
            let state = app.wait(json!({"path": "$.banners", "contains": "safe_mode"}));
            assert!(shows(&state, "term.banner:safe_mode"), "{state:#}");
        });

        j.step("no core: reconnect-failed copy past the fallback", &["AC-STATE-09"], || {
            spawn_lock.lock().expect("hold spawn.lock");
            let old = kill9(&inst);
            app.wait(json!({"path": "$.banners", "contains": "disconnected"}));
            app.advance(Duration::from_secs(31));
            let state = app.wait(json!({"path": "$.banners", "contains": "reconnect_failed"}));
            assert!(shows(&state, "term.banner:reconnect_failed"), "{state:#}");
            spawn_lock.unlock().expect("release spawn.lock");
            app.click(&format!("term.banner.action:{}", "Restart core"));
            // The retry runs on the app's virtual clock.
            wait_for("the restart", PATIENCE, || {
                app.advance(Duration::from_secs(1));
                inst.try_daemon().filter(|d| !d.same_process(&old) && d.is_alive())
            });
            current = reconnected(&mut app, &inst, &old);
            assert_eq!(current.core_status()["safe_mode"], true, "still within the crash window");
        });

        j.step("Resume all: safe mode ends and every lost terminal resumes; agent resume brings back one", &[
            "AC-RESUME-22", "AC-RESUME-23",
        ], || {
            app.wait(json!({"path": "$.banners", "contains": "safe_mode"}));
            app.click(&format!("term.banner.action:{}", "Resume all"));
            wait_for("safe mode over", PATIENCE, || (cli_ok(&inst, &["status"])["core"]["safe_mode"] == false).then_some(()));
            assert!(release(&inst, RESUME_SPAWN), "the resumes wait at the hold");
            all_running(&inst, &shells, &agents);
            wait_no_connection_banner(&mut app);
            let n = launches(&inst, &killed).len();
            let resumed = cli_ok(&inst, &["agent", "resume", &killed]);
            assert_eq!(resumed["running"], true, "{resumed}");
            let launch = wait_for("the single resume", PATIENCE, || launches(&inst, &killed).get(n).cloned());
            assert_eq!(zookeepr_testkit::fake_harness::launch_argv(&launch)[0], "--resume", "{launch}");
        });
        drop(block);
    }
}

zk_journey! {
    id = "E2E-04", milestone = "M3", platforms = "linux,windows", tier = "full",
    fn e2e_04_failing_resume_backoff_full(j) {
        let inst = j.instance(|b| b.virtual_clock().fake_harnesses(&["pi"]));
        inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
        inst.fake().script("fail.zkfake", "exit 1\n");
        // The first launch holds; every resume (`pi --session-id U`, a second launch with the same id) fails.
        inst.fake().plan(
            "[[launch]]\nharness = \"pi\"\nscript = \"hold.zkfake\"\ntimes = 1\n[default]\nscript = \"fail.zkfake\"\n",
        );
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let dir = inst.path("src/w");
        std::fs::create_dir_all(&dir).expect("dir");
        let r = cli_ok(&inst, &["agent", "spawn", "pi", "--cwd", dir.to_str().expect("UTF-8")]);
        let t = r["terminal"]["id"].as_str().expect("id").to_owned();
        wait_for("the launch", PATIENCE, || launches(&inst, &t).first().cloned());
        let failures = || find_record(&inst, &t).and_then(|r| r["retry"]["failures"].as_u64());

        j.step("an early failed resume backs off on the virtual clock: 1.5 s, then 3 s", &[
            "AC-RESUME-15", "AC-RESUME-16",
        ], || {
            let old = kill9(&inst);
            reconnected(&mut app, &inst, &old);
            wait_for("the first failure", PATIENCE, || (failures() == Some(1)).then_some(()));
            assert_eq!(record(&inst, &t)["state"], json!({"type":"backoff"}));
            inst.clock().advance(Duration::from_millis(1_400));
            assert_eq!(launches(&inst, &t).len(), 2, "not before 1.5 s");
            inst.clock().advance(Duration::from_millis(100));
            wait_for("the second failure", PATIENCE, || (failures() == Some(2)).then_some(()));
        });

        j.step("a crash mid-backoff keeps the failure count", &["AC-RESUME-19"], || {
            let old = kill9(&inst);
            assert_eq!(failures(), Some(2));
            reconnected(&mut app, &inst, &old);
            assert_eq!(failures(), Some(2));
        });

        j.step("after 5 failures the tab shows resume_failed", &["AC-STATE-15", "AC-RESUME-15"], || {
            for (n, delay) in [(3, 3_000), (4, 6_000), (5, 12_000)] {
                inst.clock().advance(Duration::from_millis(delay));
                wait_for(&format!("failure {n}"), PATIENCE, || (failures() >= Some(n)).then_some(()));
            }
            wait_for("stopped", PATIENCE, || {
                find_record(&inst, &t).filter(|r| r["state"] == json!({"type":"stopped","reason":"resume_failed"}))
            });
            app.click(&format!("tabs.tab:{t}"));
            let state = app.wait(json!({"path": "$.active_tab", "eq": t}));
            let state = if shows(&state, "term.banner:resume_failed") {
                state
            } else {
                wait_for("the resume_failed banner", PATIENCE, || {
                    let s = app.query();
                    shows(&s, "term.banner:resume_failed").then_some(s)
                })
            };
            for label in ["Start fresh", "Close tab"] {
                assert!(shows(&state, &format!("term.banner.action:{label}")), "{label}: {state:#}");
            }
        });
    }
}
