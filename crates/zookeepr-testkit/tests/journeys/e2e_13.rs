//! E2E-13 · Windows: ConPTY, job objects, breakaway — the PR steps (a, c, e; M2.X4). The inbox-ConPTY, app-kill
//! pipe and launcher-job steps (b, d, f) need `ZOOKEEPR_TEST_CONPTY` / `ZOOKEEPR_TEST_JOB` and run nightly; the
//! harness-resolution step (g, M3) runs nightly too: through the app, a real `.exe` before an npm shim, an npm shim
//! resolved to its node entry, a long prompt, and an opaque shim's prompt limits failing closed.
//!
//! Terminals are driven over the wire (`TestApp`) with PowerShell 7 and `cmd.exe` programs; the app (`AppDriver`)
//! supplies the real topology: its bridge job, and the daemon its bridge autostarted with breakaway.

use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::instance::pwsh;
use zookeepr_testkit::probe::{DA1_REPLY, field, hex};
use zookeepr_testkit::sys_windows::{command_line, image_path, modules, processes};
use zookeepr_testkit::{BlockHandle, Hold, PATIENCE, TestApp, eventually, procs, ps_quote, wait_for, zk_journey};

const TWO_SECONDS: Duration = Duration::from_secs(2);

/// `zk-probe`, built with this test target.
const PROBE: &str = env!("CARGO_BIN_EXE_zk-probe");

/// Every process below `root` (children, grandchildren, …), by parent pid.
fn descendants(root: u32) -> Vec<u32> {
    let table = processes();
    let mut out = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in &table {
            if ppid == parent && pid != parent && !out.contains(&pid) {
                out.push(pid);
                frontier.push(pid);
            }
        }
    }
    out
}

/// The direct children of `parent` whose image file name is `name` (lower case).
fn children_named(parent: u32, name: &str) -> Vec<u32> {
    processes()
        .into_iter()
        .filter(|&(pid, ppid)| {
            ppid == parent
                && image_path(pid)
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
                    .is_some_and(|n| n == name)
        })
        .map(|(pid, _)| pid)
        .collect()
}

/// `pwsh -NoLogo -NoProfile -Command <script>` as an argv.
fn pwsh_argv(script: &str) -> Vec<String> {
    let exe = pwsh().to_str().expect("UTF-8").to_owned();
    vec![
        exe,
        "-NoLogo".into(),
        "-NoProfile".into(),
        "-Command".into(),
        script.to_owned(),
    ]
}

fn strs(argv: &[String]) -> Vec<&str> {
    argv.iter().map(String::as_str).collect()
}

/// Waits until `terminal.read` of `id` shows a line equal to `line`.
fn wait_line(app: &mut TestApp, id: &str, line: &str) {
    wait_for(&format!("{line:?} in {id}"), PATIENCE, || {
        let read = app.read(id, 50);
        read["text"]
            .as_str()
            .is_some_and(|t| t.lines().any(|l| l.trim_end() == line))
            .then_some(())
    });
}

/// Whether `id` is still a running terminal.
fn running(app: &mut TestApp, id: &str) -> bool {
    app.ok("terminal.list", json!({}))
        .as_array()
        .is_some_and(|l| l.iter().any(|t| t["id"] == id && t["running"] == true))
}

zk_journey! {
    id = "E2E-13", milestone = "M2", platforms = "windows", tier = "fast",
    fn e2e_13_conpty_jobs(j) {
        let inst = j.instance(|b| b);
        let mut app = AppDriver::launch(&inst);
        app.wait(json!({"path": "$.phase", "eq": "connected"}));
        let core = inst.daemon();
        let mut wire = TestApp::connect_as(&inst, "cli");

        j.step(
            "topology: the daemon runs from its versioned copy with the bundled ConPTY and the VT DLL",
            &["AC-UPG-01", "AC-PTY-22", "AC-PTY-20"],
            || {
                let exe = core.exe().expect("the daemon's image");
                let dir = exe.parent().expect("the versioned dir").to_path_buf();
                assert!(dir.starts_with(&inst.layout().core), "{}", exe.display());
                let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                assert!(name.starts_with(&core.build) && name.len() == core.build.len() + 9, "versioned dir {name}");
                for file in [r"conpty\conpty.dll", r"conpty\x64\OpenConsole.exe"] {
                    assert!(dir.join(file).is_file(), "{} lacks {file}", dir.display());
                }
                if inst.path("install").join("ghostty-vt.dll").is_file() {
                    assert!(dir.join("ghostty-vt.dll").is_file(), "the VT DLL beside the versioned copy");
                }
                // A terminal makes the daemon load the bundled ConPTY, whose console host is the bundled one.
                let id = wire.terminal(&strs(&pwsh_argv("'zk-topology'; Read-Host")), None);
                wait_line(&mut wire, &id, "zk-topology");
                assert!(modules(core.pid).iter().any(|m| m == "conpty.dll"), "conpty.dll is not loaded");
                let hosts = children_named(core.pid, "openconsole.exe");
                assert!(!hosts.is_empty(), "no bundled console host runs");
                for host in hosts {
                    let image = image_path(host).expect("the console host's image");
                    assert!(image.starts_with(dir.join("conpty")), "{}", image.display());
                }
                wire.ok("terminal.close", json!({"id": id, "force": true}));
            },
        );

        j.step(
            "zk-probe through the bundled ConPTY: DA1, DSR and the 7501 probe each get exactly one reply",
            &["AC-PTY-02"],
            || {
                let out = inst.path(&format!("test/probe-{}.txt", inst.next_id()));
                std::fs::create_dir_all(out.parent().expect("a parent")).expect("create the report dir");
                let out_arg = out.to_str().expect("UTF-8");
                let argv = [PROBE, "--out", out_arg, "--queries", "da1,dsr,osc7501", "--print", "\\e[2J\\e[Habc"];
                let id = wire.terminal(&argv, None);
                // The probe writes its report whole (through a rename) and exits 0 exactly when every query passed.
                let text = wait_for("the probe's report", PATIENCE, || std::fs::read_to_string(&out).ok());
                eventually("the probe's terminal ends", PATIENCE, || !running(&mut wire, &id));
                let lines: Vec<&str> = text.lines().collect();
                assert_eq!(lines.last(), Some(&"result=PASS"), "{text}");
                for name in ["da1", "dsr", "osc7501"] {
                    let l = lines
                        .iter()
                        .find(|l| field(l, "query") == Some(name))
                        .unwrap_or_else(|| panic!("no {name} line in {text}"));
                    assert_eq!((field(l, "replies"), field(l, "ok")), (Some("1"), Some("1")), "{l}");
                }
                let da1 = lines.iter().find(|l| field(l, "query") == Some("da1")).expect("da1 line");
                assert_eq!(field(da1, "reply"), Some(hex(DA1_REPLY).as_str()), "{da1}");
            },
        );

        j.step(
            "a pwsh tab passes OSC 2 titles; cmd /c echo arrives promptly and its close does not deadlock",
            &["AC-PTY-01", "AC-PTY-29"],
            || {
                let id = wire.terminal(&strs(&pwsh_argv("Write-Host -NoNewline \"`e]2;zk-osc-title`a\"; 'zk-osc'; Read-Host")), None);
                wait_line(&mut wire, &id, "zk-osc");
                eventually("the OSC 2 title", PATIENCE, || {
                    wire.ok("terminal.list", json!({})).to_string().contains("zk-osc-title")
                });
                wire.ok("terminal.close", json!({"id": id, "force": true}));

                let cmd = std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
                let start = Instant::now();
                let id = wire.terminal(&[cmd.as_str(), "/d", "/c", "echo zk-cmd-echo"], None);
                wait_line(&mut wire, &id, "zk-cmd-echo");
                eventually("cmd exits and its terminal ends", PATIENCE, || !running(&mut wire, &id));
                assert!(start.elapsed() < Duration::from_secs(5), "cmd /c echo took {:?}", start.elapsed());
            },
        );

        j.step(
            "app killed: its job ends the bridges, the daemon and its terminals live (the daemon is outside it)",
            &["AC-CORE-30", "AC-CORE-34", "AC-PROTO-35", "AC-WSL-10"],
            || {
                let id = wire.terminal(&strs(&pwsh_argv("'zk-survivor'; Read-Host")), None);
                wait_line(&mut wire, &id, "zk-survivor");
                let bridges: Vec<(u32, u64)> = app
                    .bridges()
                    .into_iter()
                    .map(|(_, pid)| (pid, procs::start_time(pid).expect("a live bridge")))
                    .collect();
                assert!(!bridges.is_empty());
                app.kill();
                for (pid, start) in bridges {
                    eventually("the bridge ends with the app's job", TWO_SECONDS, || !procs::alive(pid, start));
                }
                assert!(core.is_alive(), "the daemon left the app's job");
                assert!(running(&mut wire, &id), "the terminal lives");
                wire.ok("terminal.close", json!({"id": id, "force": true}));
            },
        );

        j.step("a resize reaches the pseudoconsole", &["AC-PTY-30"], || {
            // The size owner is an `app` connection (as the app's own attach is).
            let mut owner = TestApp::connect(&inst);
            let script = "'zk-ready'; $null = Read-Host; 'w=' + $Host.UI.RawUI.WindowSize.Width; Read-Host";
            let id = owner.terminal(&strs(&pwsh_argv(script)), None);
            let s = owner.attach(&id, 80, 24, true);
            owner.until_painted(s);
            wait_line(&mut owner, &id, "zk-ready");
            owner.resize(s, 1, 117, 31);
            owner.until("SIZE_APPLIED", |a| !a.mirror(s).sizes.is_empty());
            owner.input(s, b"\r");
            wait_line(&mut owner, &id, "w=117");
            owner.ok("terminal.close", json!({"id": id, "force": true}));
        });

        j.step(
            "a default pwsh tab starts with the shell integration and its cwd event follows Set-Location",
            &["AC-SHELL-04"],
            || {
                let mut owner = TestApp::connect(&inst);
                let made = owner.ok("terminal.new", json!({"cwd": inst.project()}));
                let id = made["id"].as_str().expect("terminal id").to_owned();
                let s = owner.attach(&id, 100, 30, true);
                owner.until_painted(s);
                let shell = wait_for("the integrated pwsh", PATIENCE, || {
                    children_named(core.pid, "pwsh.exe").into_iter().find(|&p| {
                        command_line(p).is_some_and(|c| c.contains("-NoExit") && c.contains("-EncodedCommand"))
                    })
                });
                let line = command_line(shell).expect("the shell's command line");
                assert!(line.contains("-NoLogo"), "{line}");
                let dir = inst.path("src/zk-cwd");
                std::fs::create_dir_all(&dir).expect("create the cwd");
                let want = |p: &str| p.trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase();
                let target = want(dir.to_str().expect("UTF-8"));
                wait_for("the first prompt", PATIENCE, || {
                    owner.read(&id, 50)["text"].as_str().is_some_and(|t| t.contains("PS ")).then_some(())
                });
                owner.input(s, format!("Set-Location '{}'\r", dir.display()).as_bytes());
                wait_for("the cwd event", PATIENCE, || {
                    let list = owner.ok("terminal.list", json!({}));
                    let rec = list.as_array()?.iter().find(|t| t["id"] == id.as_str())?.clone();
                    (rec["cwd"].as_str().map(want) == Some(target.clone())).then_some(())
                });
                owner.ok("terminal.close", json!({"id": id, "force": true}));
            },
        );

        let block = BlockHandle::new(&inst);
        let block_exe = ps_quote(inst.helper("zk-test-block").to_str().expect("UTF-8"));
        j.step(
            "close a tab: its job tree goes (the zk-test-block grandchild too), the other tab lives",
            &["AC-PTY-23"],
            || {
                let script = format!("'zk-closing'; & {block_exe} {}", ps_quote(&block.arg()));
                let closing = wire.terminal(&strs(&pwsh_argv(&script)), None);
                let other = wire.terminal(&strs(&pwsh_argv("'zk-other'; Read-Host")), None);
                wait_line(&mut wire, &closing, "zk-closing");
                wait_line(&mut wire, &other, "zk-other");
                let grandchild = wait_for("the zk-test-block grandchild", PATIENCE, || {
                    children_named(core.pid, "pwsh.exe")
                        .into_iter()
                        .flat_map(|p| children_named(p, "zk-test-block.exe"))
                        .next()
                });
                let start = procs::start_time(grandchild).expect("the grandchild runs");
                wire.ok("terminal.close", json!({"id": closing, "force": true}));
                eventually("the grandchild dies with its tab", PATIENCE, || !procs::alive(grandchild, start));
                assert!(running(&mut wire, &other), "the other tab lives");
                wire.ok("terminal.close", json!({"id": other, "force": true}));
            },
        );

        j.step("Ctrl+C reaches the foreground program only", &["AC-PTY-25"], || {
            // An interactive pwsh (`-NoExit`) runs, from a typed command line, `zk-emit` that prints and then holds
            // (its hold point is how the test knows it is the foreground program); Ctrl+C ends that program, and
            // the shell returns to its prompt.
            let mut owner = TestApp::connect(&inst);
            let mut argv = pwsh_argv("'zk-fg'");
            argv.insert(1, "-NoExit".into());
            let id = owner.terminal(&strs(&argv), None);
            let s = owner.attach(&id, 80, 24, true);
            owner.until_painted(s);
            wait_line(&mut owner, &id, "zk-fg");
            let mut hold = Hold::new(&inst);
            let emit = ps_quote(inst.helper("zk-emit").to_str().expect("UTF-8"));
            let line = format!("& {emit} --text 'zk-fg-run\\n' --hold-at 10 --release {}\r", ps_quote(&hold.arg()));
            owner.input(s, line.as_bytes());
            hold.wait_reached();
            let (shell, fg) = wait_for("zk-emit in the foreground", PATIENCE, || {
                children_named(core.pid, "pwsh.exe")
                    .into_iter()
                    .find_map(|p| children_named(p, "zk-emit.exe").first().map(|&c| (p, c)))
            });
            let (shell_start, fg_start) = (
                procs::start_time(shell).expect("pwsh runs"),
                procs::start_time(fg).expect("zk-emit runs"),
            );
            owner.input(s, b"\x03");
            eventually("Ctrl+C ends the foreground program", PATIENCE, || !procs::alive(fg, fg_start));
            assert!(procs::alive(shell, shell_start), "the shell survived the Ctrl+C");
            assert!(running(&mut owner, &id), "the terminal still runs");
            drop(hold);
            owner.ok("terminal.close", json!({"id": id, "force": true}));
        });

        j.step(
            "daemon killed: every terminal tree goes with it",
            &["AC-CORE-33", "AC-PTY-24"],
            || {
                let tree = descendants(core.pid);
                assert!(!tree.is_empty(), "the daemon has terminal processes");
                let tree: Vec<(u32, u64, String)> = tree
                    .into_iter()
                    .filter_map(|p| {
                        let image = image_path(p).map(|i| i.display().to_string()).unwrap_or_default();
                        procs::start_time(p).map(|s| (p, s, image))
                    })
                    .collect();
                drop(wire);
                let mut core = inst.daemon();
                core.kill9();
                core.wait_exit(PATIENCE);
                for (pid, start, image) in tree {
                    let what = format!("{pid} ({image}) dies with the daemon");
                    eventually(&what, PATIENCE, || !procs::alive(pid, start));
                }
            },
        );
        drop(block);
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-13", milestone = "M2", platforms = "windows", tier = "full",
    fn e2e_13_inbox_and_app_kill_full(j) {
        let inbox = j_instance_inbox();
        j.step(
            "inbox ConPTY: the core warns conpty_inbox and terminals run without the bundled console host",
            &["AC-PTY-21"],
            || {
                let inst = &inbox;
                let mut wire = TestApp::connect_as(inst, "cli");
                let core = inst.daemon();
                let warnings = core.core_status()["warnings"].clone();
                assert!(warnings.as_array().is_some_and(|w| w.contains(&json!("conpty_inbox"))), "{warnings}");
                let id = wire.terminal(&strs(&pwsh_argv("'zk-inbox'; Read-Host")), None);
                wait_line(&mut wire, &id, "zk-inbox");
                assert!(!modules(core.pid).iter().any(|m| m == "conpty.dll"), "the bundled ConPTY is loaded");
                assert!(children_named(core.pid, "openconsole.exe").is_empty(), "the bundled console host runs");
                wire.ok("terminal.close", json!({"id": id, "force": true}));
            },
        );

        j.step(
            "inbox ConPTY: the app's environment tooltip says Status degraded (inbox ConPTY)",
            &["AC-STATE-17"],
            || {
                let mut app = AppDriver::launch(&inbox);
                let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
                let native = state["rail"].as_array().and_then(|r| r.iter().find(|e| e["id"] == "native"));
                let native = native.unwrap_or_else(|| panic!("no native rail button: {state:#}"));
                let note = native["tooltip_note"].as_str().unwrap_or_default();
                assert_eq!(note.lines().last(), Some("Status degraded (inbox ConPTY)"), "{state:#}");
            },
        );
        inbox.assert_sentinels_untouched();

        let inst = j.instance(|b| b);
        j.step(
            "app killed: the bridges die and the core stops counting it within 1 s (no inherited pipe handle)",
            &["AC-CORE-34", "AC-PROTO-35", "AC-CORE-32"],
            || {
                let mut app = AppDriver::launch(&inst);
                app.wait(json!({"path": "$.phase", "eq": "connected"}));
                let core = inst.daemon();
                let mut wire = TestApp::connect_as(&inst, "cli");
                let id = wire.terminal(&strs(&pwsh_argv("'zk-lives'; Read-Host")), None);
                wait_line(&mut wire, &id, "zk-lives");
                assert_eq!(core.core_status()["app_attached"], true);
                app.kill();
                eventually("the core drops the app", Duration::from_secs(1), || {
                    core.core_status()["app_attached"] == false
                });
                assert!(core.is_alive() && running(&mut wire, &id), "the daemon and its terminal live");
                wire.ok("terminal.close", json!({"id": id, "force": true}));
            },
        );
        inst.assert_sentinels_untouched();
    }
}

/// An instance whose daemons use the inbox ConPTY (`ZOOKEEPR_TEST_CONPTY=inbox`).
fn j_instance_inbox() -> zookeepr_testkit::Instance {
    zookeepr_testkit::Instance::builder()
        .bootstrap_env("ZOOKEEPR_TEST_CONPTY", "inbox")
        .test_name("e2e_13_inbox_and_app_kill_full")
        .build()
}

zk_journey! {
    id = "E2E-13", milestone = "M2", platforms = "windows", tier = "full",
    fn e2e_13_launcher_job_full(j) {
        use zookeepr_testkit::sys_windows::{assign_current, kill_on_close_job, pid_in_job};

        let inst = j.instance(|b| b);
        // The outer launcher job: kill-on-close, no breakaway. This test process (one per test under nextest) and
        // everything it starts from now on are in it.
        let outer = kill_on_close_job(&format!("zk-e2e13-outer-{}", std::process::id())).expect("the outer job");
        assign_current(&outer).expect("join the outer job");

        j.step(
            "the app under an outer job: the core still starts, inside the outer job, and reports degraded",
            &["AC-WSL-11", "AC-STATE-18"],
            || {
                let mut app = AppDriver::launch(&inst);
                app.wait(json!({"path": "$.phase", "eq": "connected"}));
                let core = inst.daemon();
                assert_eq!(pid_in_job(core.pid, &outer), Some(true), "the daemon is inside the outer job");
                let status = core.core_status();
                assert_eq!(status["persistence"], "degraded", "{status}");
                assert!(status["warnings"].as_array().is_some_and(|w| w.contains(&json!("outer_kill_job"))), "{status}");
                assert_eq!(status["persistence_note"], super::app_steps::copy("outer_kill_job"), "{status}");
                // The app's banner and environment tooltip read the launcher copy, not the generic failure text.
                let want = super::app_steps::copy("outer_kill_job");
                let state = app.wait(json!({"path": "$.banners", "contains": "degraded"}));
                let native = state["rail"].as_array().and_then(|r| r.iter().find(|e| e["id"] == "native"));
                let note = native.map(|e| e["tooltip_note"].clone()).unwrap_or_default();
                assert_eq!(note, want.as_str(), "{state:#}");
                assert!(!note.as_str().unwrap_or_default().contains("Can't start a persistent core"), "{note}");
                app.tray("quit");
                assert!(app.wait_exit(PATIENCE).is_some_and(|s| s.success()));
                inst.cli().args(["core", "stop"]).run().assert_ok();
            },
        );

        j.step(
            "a bridge started directly in the job fails with breakaway_denied and leaves no daemon",
            &["AC-CORE-31"],
            || {
                let out = inst
                    .command(inst.zookeepr())
                    .args(["core", "connect"])
                    .stdin(std::process::Stdio::null())
                    .output()
                    .expect("run core connect");
                assert_eq!(out.status.code(), Some(3), "{out:?}");
                let stderr = String::from_utf8_lossy(&out.stderr);
                let last: serde_json::Value =
                    serde_json::from_str(stderr.lines().last().unwrap_or_default()).expect("a JSON stderr line");
                assert_eq!(last["code"], "breakaway_denied", "{stderr}");
                assert!(inst.serve_processes().is_empty(), "a daemon was left running");
            },
        );
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-13", milestone = "M3", platforms = "windows", tier = "full",
    fn e2e_13_harness_resolution_full(j) {
        use crate::git_steps::{ok, until};
        use crate::life_steps::{argv, launch};

        let inst = j.instance(|b| b.fake_harnesses(&["claude", "pi", "codex"]));
        // `claude` is installed twice: a real `.exe` and an npm `.cmd`; `pi` only as an npm shim (`install`).
        inst.fake().npm_shim("claude");
        let mut app = AppDriver::launch(&inst);
        app.wait(json!({"path": "$.phase", "eq": "connected"}));
        let dir = app.add_folder_project("app");
        let cwd = dir.to_str().expect("UTF-8").to_owned();
        let core = u64::from(inst.daemon().pid);
        // Spawns through the CLI; the app shows the agent's tab. Returns the launch and the spawn result.
        let mut spawn = |inst: &zookeepr_testkit::Instance, args: &[&str]| -> (serde_json::Value, serde_json::Value) {
            let mut all = vec!["agent", "spawn"];
            all.extend_from_slice(args);
            let r = ok(inst, &all);
            let t = r["terminal"]["id"].as_str().expect("terminal id").to_owned();
            until(&mut app, &format!("{t}'s tab"), |state| {
                state["facts"]["strip"].as_array()?.contains(&json!(t)).then_some(())
            });
            (launch(inst, &t, 0), r)
        };

        j.step("a real .exe is preferred over the npm shim, started with no cmd.exe between", &["AC-AGENT-36"], || {
            let (l, r) = spawn(&inst, &["claude", "--cwd", &cwd, "--prompt", "fix it"]);
            assert_eq!((&l["name"], &l["node_entry"]), (&json!("claude"), &serde_json::Value::Null), "{l}");
            assert_eq!(l["ppid"].as_u64(), Some(core), "the harness is the daemon's own child: {l}");
            let session = r["session_id"].as_str().expect("session id");
            assert_eq!(argv(&l), ["--session-id", session, "--", "fix it"]);
        });

        j.step("an npm shim resolves to its node entry point, which runs directly", &["AC-AGENT-37"], || {
            let (l, r) = spawn(&inst, &["pi", "--cwd", &cwd, "--prompt", "fix it"]);
            let entry = inst.fake().npm_entry_path("pi").to_string_lossy().replace('/', "\\");
            assert_eq!(l["node_entry"].as_str().map(|e| e.replace('/', "\\")), Some(entry), "{l}");
            assert_eq!(l["ppid"].as_u64(), Some(core), "no cmd.exe between: {l}");
            let session = r["session_id"].as_str().expect("session id");
            assert_eq!(argv(&l), ["--session-id", session, "--", "fix it"]);
        });

        j.step("a long prompt reaches a real .exe byte for byte", &["AC-AGENT-39"], || {
            let prompt: String = "日本 \"q\" & x ".repeat(2000).chars().take(20_000).collect();
            let (l, r) = spawn(&inst, &["codex", "--cwd", &cwd, "--prompt", &prompt]);
            assert_eq!(r["prompt"], "argv", "{r}");
            assert_eq!(argv(&l).last(), Some(&prompt));
        });
        drop(spawn);
        // The app goes first: its console children name no home, so the second instance would take them for its own.
        drop(app);

        j.step("only an opaque shim: its prompt limits fail closed and nothing is spawned", &["AC-AGENT-38"], || {
            let shim = j_instance_shim();
            // A batch file running a copy of the fake under another name, in `fakebin` where the fake finds its home.
            std::fs::copy(shim.helper("zk-fake-harness"), shim.path("fakebin/claude-real.exe")).expect("copy the fake");
            std::fs::write(shim.path("fakebin/claude.cmd"), "@\"%~dp0claude-real.exe\" %*\r\n").expect("write the shim");
            let dir = shim.path("src/w");
            shim.add_folder(&dir);
            let cwd = dir.to_str().expect("UTF-8");
            let r = ok(&shim, &["agent", "spawn", "claude", "--cwd", cwd, "--prompt", "fix it"]);
            let t = r["terminal"]["id"].as_str().expect("terminal id");
            let l = launch(&shim, t, 0);
            assert_ne!(l["ppid"].as_u64(), Some(u64::from(shim.daemon().pid)), "a shim runs through cmd.exe: {l}");
            assert_eq!(argv(&l).last().map(String::as_str), Some("fix it"));
            let terminals = || ok(&shim, &["terminal", "list"]).as_array().map_or(0, Vec::len);
            let (before, launches) = (terminals(), shim.fake().launches().len());
            let long = "x".repeat(9000);
            let err = shim
                .cli()
                .args(["agent", "spawn", "claude", "--cwd", cwd, "--prompt", &long])
                .run()
                .assert_err("prompt_too_long")
                .clone();
            assert!(err["hint"].as_str().is_some_and(|h| h.contains("file")), "{err}");
            shim.cli()
                .args(["agent", "spawn", "claude", "--cwd", cwd, "--prompt", "two\nlines"])
                .run()
                .assert_err("prompt_unencodable");
            assert_eq!((terminals(), shim.fake().launches().len()), (before, launches), "nothing was spawned");
        });
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-13", milestone = "M3", platforms = "windows", tier = "full",
    fn e2e_13_resume_after_daemon_kill_full(j) {
        let inst = j.instance(|b| b.fake_harnesses(&["claude"]));
        inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
        inst.fake().script("hold.zkfake", "print ready\nwait ctl\n");
        inst.start_daemon_direct();
        let cwd = inst.path("src/w");
        inst.add_folder(&cwd);
        let cwd = cwd.to_string_lossy().into_owned();
        let launches = |t: &str| -> Vec<serde_json::Value> {
            inst.fake()
                .launches()
                .into_iter()
                .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
                .collect()
        };
        let pid_of = |l: &serde_json::Value| u32::try_from(l["pid"].as_u64().expect("pid")).expect("pid");

        j.step(
            "daemon killed: no claude.exe of the old tree survives, so exactly one resume runs after the next start",
            &["AC-RESUME-24"],
            || {
                let r = inst.cli().args(["agent", "spawn", "claude", "--cwd", &cwd]).run().assert_ok().clone();
                let t = r["terminal"]["id"].as_str().expect("terminal id").to_owned();
                let u = r["session_id"].as_str().expect("session id").to_owned();
                let first = wait_for("the first launch", PATIENCE, || launches(&t).first().cloned());
                let old = pid_of(&first);
                let old_start = procs::start_time(old).expect("the first claude.exe runs");

                let mut daemon = inst.daemon();
                daemon.kill9();
                daemon.wait_exit(PATIENCE);
                inst.start_daemon_direct();
                let resumed = wait_for("the resume launch", PATIENCE, || launches(&t).get(1).cloned());
                let args: Vec<String> = serde_json::from_value(resumed["argv"].clone()).expect("argv");
                assert_eq!((resumed["name"].as_str(), args), (Some("claude"), vec!["--resume".to_owned(), u]));
                assert!(!procs::alive(old, old_start), "the old claude.exe {old} survived the daemon");
                let new = pid_of(&resumed);
                assert!(procs::start_time(new).is_some_and(|s| procs::alive(new, s)), "the resumed claude.exe runs");
                assert_eq!(launches(&t).len(), 2, "exactly one resume");
            },
        );
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-13", milestone = "M2", platforms = "windows", tier = "full",
    fn e2e_13_install_dir_full(j) {
        use zookeepr_proto::msg::Reply;
        use zookeepr_testkit::wire::RawConn;

        let inst = j.instance(|b| b);
        inst.project();
        let core = inst.daemon();

        j.step(
            "the install-dir exe is overwritten and then deleted while the daemon serves",
            &["AC-UPG-02"],
            || {
                let exe = inst.zookeepr();
                let original = std::fs::read(&exe).expect("read the install-dir exe");
                let status = || {
                    let mut conn = RawConn::connect_as(inst.socket(), "cli").expect("connect to the daemon");
                    matches!(conn.call("core.status", json!({})).expect("core.status"), Reply::Ok(_))
                };
                assert!(status());
                // The harness installs a hard link to the shared test binary, which another instance's running
                // bridge pins; a release install is its own file. Make it one first.
                std::fs::remove_file(&exe).expect("detach the hard link");
                std::fs::write(&exe, &original).expect("install a private copy");
                let mut longer = original.clone();
                longer.push(0);
                std::fs::write(&exe, &longer).expect("overwrite the install-dir exe");
                assert!(core.is_alive() && status(), "the daemon serves after the overwrite");
                std::fs::remove_file(&exe).expect("delete the install-dir exe");
                assert!(core.is_alive() && status(), "the daemon serves after the delete");
                // Put it back: the harness stops the daemon through it.
                std::fs::write(&exe, &original).expect("restore the install-dir exe");
            },
        );
        inst.assert_sentinels_untouched();
    }
}

/// The second instance of E2E-13 (g): no harness but the opaque shim the step writes.
fn j_instance_shim() -> zookeepr_testkit::Instance {
    zookeepr_testkit::Instance::builder()
        .test_name("e2e_13_harness_resolution_full")
        .build()
}
