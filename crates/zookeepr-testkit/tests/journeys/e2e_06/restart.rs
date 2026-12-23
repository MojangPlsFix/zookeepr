//! E2E-06's guarded `restart_if_idle` steps (M5.X1; the flow is M5.D1's): the app meets a core of another build of
//! its protocol (`ZOOKEEPR_TEST_BUILD`) and restarts it silently only when nothing would be lost.

use std::path::Path;
use std::sync::{Arc, Barrier, mpsc};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{GitFixture, Repo, TestApp};

use super::*;

/// The build the old cores report.
const OLD_BUILD: &str = "0.0.1+0ld0ld00";

/// The races of AC-UPG-09's e2e variant.
const RACES: usize = 50;

/// An old core of another build (the current protocol), with `extra` env, from its versioned dir
/// `<core>/0.0.1-0ld0ld00/` (a copy of the install dir: the binary and, on Windows, its DLLs and `conpty\`).
fn start_old_build(inst: &Instance, extra: &[(&str, String)]) -> (Child, DaemonHandle) {
    let install = inst.path("install");
    let dir = inst.layout().core_version_dir(OLD_BUILD);
    copy_dir(&install, &dir);
    let exe = dir.join(inst.zookeepr().file_name().expect("the binary's name"));
    let mut env = vec![("ZOOKEEPR_TEST_BUILD", OLD_BUILD.to_owned())];
    env.extend(extra.iter().cloned());
    let (child, old) = start_core_with(inst, &exe, &env);
    assert_eq!(
        old.exe().as_deref(),
        Some(exe.as_path()),
        "the old core runs from its versioned dir"
    );
    assert_eq!(
        (old.build.as_str(), old.proto),
        (OLD_BUILD, u64::from(PROTO)),
        "the old core"
    );
    (child, old)
}

/// FNV-1a 32 of `bytes`, 8 lowercase hex digits: a binary's `<hash8>`.
fn fnv8(bytes: &[u8]) -> String {
    let hash = bytes
        .iter()
        .fold(0x811c_9dc5_u32, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    format!("{hash:08x}")
}

/// An old core of the app's own version but another binary, with no build hook (the user's WSL core of 2026-12-17:
/// an earlier build of this version): the install dir's binary with one byte appended, from its versioned dir
/// `<core>/<ver>-<hash8>/`. It reports its own build, `<ver>+<hash8>`.
fn start_other_binary(inst: &Instance) -> (Child, DaemonHandle) {
    let mut bytes = std::fs::read(inst.zookeepr()).expect("read the install-dir binary");
    bytes.push(0);
    let build = format!("{}+{}", env!("CARGO_PKG_VERSION"), fnv8(&bytes));
    let dir = inst.layout().core_version_dir(&build);
    copy_dir(&inst.path("install"), &dir);
    let exe = dir.join(inst.zookeepr().file_name().expect("the binary's name"));
    if std::fs::metadata(&exe).expect("the copied binary").len() != bytes.len() as u64 {
        std::fs::write(&exe, &bytes).expect("write the other binary");
    }
    let (child, old) = start_core_with(inst, &exe, &[]);
    assert_eq!(
        (old.build.as_str(), old.proto),
        (build.as_str(), u64::from(PROTO)),
        "the old core reports the build of its own binary"
    );
    (child, old)
}

/// Copies the files under `from` to `to` (an existing copy is kept: a running old core may hold it).
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create the versioned dir");
    for entry in std::fs::read_dir(from).expect("read the install dir") {
        let entry = entry.expect("install dir entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else if !target.exists() {
            std::fs::copy(entry.path(), &target).expect("copy into the versioned dir");
        }
    }
}

fn wall_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).expect("wall clock");
    u64::try_from(since.as_millis()).expect("ms")
}

/// The `started_ms` of `core status`.
fn started_ms(core: &DaemonHandle) -> u64 {
    core.core_status()["started_ms"].as_u64().expect("started_ms")
}

/// Reaps `child` on a thread as soon as it exits; the receiver gets the wall time of its exit.
fn reap_at_exit(child: Child) -> mpsc::Receiver<u64> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        reap(child);
        tx.send(wall_ms()).ok();
    });
    rx
}

/// The current core after a restart: the app's build from its versioned copy, the only `core serve` of `<h>`.
fn assert_current_core(inst: &Instance, old: &DaemonHandle) -> DaemonHandle {
    let new = inst.daemon();
    assert!(!new.same_process(old), "a new core serves");
    assert_ne!(new.build, OLD_BUILD, "the app's build");
    assert_eq!(inst.serve_processes().len(), 1, "exactly one core serve for <h>");
    let exe = new.exe().expect("the new core's image");
    let versioned = exe
        .parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    // Its build is its versioned copy's key: `<ver>+<hash8>` in `<core>/<ver>-<hash8>/`.
    assert!(
        exe.starts_with(&inst.layout().core) && versioned == Some(new.build.replace('+', "-")),
        "the new core ({}) runs from its versioned copy: {}",
        new.build,
        exe.display()
    );
    let install = std::fs::read(inst.zookeepr()).expect("read the install-dir binary");
    assert_eq!(
        new.build,
        format!("{}+{}", env!("CARGO_PKG_VERSION"), fnv8(&install)),
        "the app's build is the install dir's binary"
    );
    new
}

/// The update banner's action for `live` terminals, once the app shows it: (the state, the action's id).
fn banner_action(app: &mut AppDriver, live: u32) -> (Value, String) {
    let action = match live {
        1 => copy("restart_core_action_one"),
        n => copy("restart_core_action").replace("{n}", &n.to_string()),
    };
    let id = format!("term.banner.action:{action}");
    let state = wait_for(&format!("{id} shown"), PATIENCE, || {
        let state = app.query();
        shows(&state, &id).then_some(state)
    });
    (state, id)
}

/// The app's state once it is connected to a core other than `old` without a connection banner (`update` included).
fn connected_clean(app: &mut AppDriver, old: &DaemonHandle) -> Value {
    app.wait(json!({"path": "$.core_pid", "ne": old.pid}));
    let state = app.wait(json!({"path": "$.phase", "eq": "connected"}));
    if connection_banners(&state).is_empty() {
        state
    } else {
        wait_no_connection_banner(app)
    }
}

zk_journey! {
    id = "E2E-06", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_06_build_mismatch(j) {
        let inst = j.instance(|b| b);
        let block = BlockHandle::new(&inst);

        j.step(
            "idle: the app's guarded restart stops the old build, its own build autostarts and no banner remains",
            &["AC-STATE-12", "AC-UPG-01", "AC-UPG-13"],
            || {
                let (child, old) = start_old_build(&inst, &[]);
                let exited = reap_at_exit(child);
                let mut app = AppDriver::launch(&inst);
                let state = connected_clean(&mut app, &old);
                let exited_ms = exited.recv_timeout(PATIENCE).expect("the old core exits");
                assert!(!old.is_alive());
                let new = assert_current_core(&inst, &old);
                assert_eq!(state["core_pid"], new.pid, "{state:#}");
                let started_ms = started_ms(&new);
                assert!(started_ms >= exited_ms, "the new core started at {started_ms}, before the old one exited at {exited_ms}");
                assert!(!shows(&state, "term.banner:update"), "{state:#}");
                drop(app);
                inst.cli().args(["core", "stop"]).run().assert_ok();
            },
        );

        let (child, old) = start_old_build(&inst, &[]);
        let terminals = [terminal_with(&inst, &block, &[]), terminal_with(&inst, &block, &[])];
        let mut app = AppDriver::launch(&inst);
        j.step(
            "busy: two live terminals; the banner offers the restart with their count, the pid stays, the CLI is busy",
            &["AC-STATE-12", "AC-STATE-23", "AC-UPG-10"],
            || {
                let (state, _) = banner_action(&mut app, 2);
                assert!(shows(&state, "term.banner:update"), "{state:#}");
                assert_eq!(state["core_pid"], old.pid, "the app works with the old core: {state:#}");
                assert!(old.is_alive(), "no restart before consent");
                inst.cli().args(["core", "restart", "--if-idle"]).run().assert_err("busy");
                assert_eq!(inst.daemon().pid, old.pid, "the pid is unchanged");
                assert_eq!(inst.cli().args(["core", "status"]).run().assert_ok()["live_terminals"], 2);
            },
        );

        j.step(
            "confirm: the old core's terminals are left lost, and the app's build resumes them",
            &["AC-CLI-41", "AC-RESUME-08", "AC-STATE-12"],
            || {
                let (_, action) = banner_action(&mut app, 2);
                app.click(&action);
                let state = connected_clean(&mut app, &old);
                reap(child);
                assert!(!old.is_alive());
                let new = assert_current_core(&inst, &old);
                assert_eq!(state["core_pid"], new.pid, "{state:#}");
                eventually("the old core's terminals are resumed", PATIENCE, || {
                    let list = inst.cli().args(["terminal", "list"]).run().assert_ok().clone();
                    terminals.iter().all(|id| {
                        list.as_array()
                            .and_then(|l| l.iter().find(|t| t["id"] == id.as_str()))
                            .unwrap_or_else(|| panic!("{id} lost across the restart: {list}"))["running"]
                            == true
                    })
                });
            },
        );
        drop(app);
        drop(block);
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-06", milestone = "M5", platforms = "linux,windows", tier = "fast",
    fn e2e_06_same_version_rebuild(j) {
        let inst = j.instance(|b| b);
        let block = BlockHandle::new(&inst);

        j.step(
            "idle: a core of the app's version but another binary is another build; the guarded restart replaces it",
            &["AC-STATE-12", "AC-UPG-01", "AC-UPG-13"],
            || {
                let (child, old) = start_other_binary(&inst);
                let exited = reap_at_exit(child);
                let mut app = AppDriver::launch(&inst);
                let state = connected_clean(&mut app, &old);
                exited.recv_timeout(PATIENCE).expect("the old core exits");
                let new = assert_current_core(&inst, &old);
                assert_eq!(state["core_pid"], new.pid, "{state:#}");
                assert!(!shows(&state, "term.banner:update"), "{state:#}");
                drop(app);
                inst.cli().args(["core", "stop"]).run().assert_ok();
            },
        );

        j.step(
            "busy: with a live terminal it keeps serving the app behind the update banner, unrestarted",
            &["AC-STATE-12", "AC-STATE-23"],
            || {
                let (child, old) = start_other_binary(&inst);
                let terminal = terminal_with(&inst, &block, &[]);
                let mut app = AppDriver::launch(&inst);
                let (state, _) = banner_action(&mut app, 1);
                assert!(shows(&state, "term.banner:update"), "{state:#}");
                assert_eq!(state["core_pid"], old.pid, "the app works with the old core: {state:#}");
                assert!(old.is_alive(), "no restart before consent");
                drop(app);
                inst.cli().args(["terminal", "close", &terminal, "--force"]).run().assert_ok();
                inst.cli().args(["core", "stop"]).run().assert_ok();
                reap(child);
            },
        );
        drop(block);
        inst.assert_sentinels_untouched();
    }
}

/// What one side of a race got: ok, or refused (`busy`, or the core gone before admission).
fn outcome(reply: std::io::Result<Reply>, side: &str) -> (bool, Option<Value>) {
    match reply {
        Ok(Reply::Ok(ok)) => (true, Some(ok)),
        Ok(Reply::Err(err)) if err.code == ErrorCode::Busy => (false, None),
        // The core drained and closed this link before reading the request: refused before admission.
        Err(_) if side == "spawn" => (false, None),
        other => panic!("{side}: {other:?}"),
    }
}

/// The live `zk-test-block` processes holding `block`.
fn blocked(inst: &Instance, block: &BlockHandle) -> Vec<(u32, u64)> {
    procs::scan(inst.base(), false)
        .into_iter()
        .filter(|p| p.cmdline.contains(&block.arg()) && procs::alive(p.pid, p.stat.start))
        .map(|p| (p.pid, p.stat.start))
        .collect()
}

zk_journey! {
    id = "E2E-06", milestone = "M5", platforms = "linux,windows", tier = "full",
    fn e2e_06_guarded_restart_full(j) {
        let inst = j.instance(|b| b.git_fixture());

        j.step(
            "pending work: a held worktree create keeps the guarded restart busy; once released the next check restarts",
            &["AC-STATE-12", "AC-UPG-13"],
            || {
                let (child, old) = start_old_build(&inst, &[("ZOOKEEPR_TEST_HOLD", "worktree.create".to_owned())]);
                let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 1)).clone("app").build();
                inst.cli().args(["project", "add", repo.root.to_str().expect("UTF-8")]).run().assert_ok();
                inst.cli()
                    .env("ZOOKEEPR_TEST_CLI_DEADLINE_MS", "300")
                    .args(["worktree", "create", "feat/held", "--project", "app"])
                    .run()
                    .assert_err("timeout");
                let mut app = AppDriver::launch(&inst);
                // 0 terminals: the pending work alone keeps it busy.
                banner_action(&mut app, 0);
                assert!(old.is_alive(), "no restart with pending work");
                let exited = reap_at_exit(child);
                let mut wire = TestApp::connect(&inst);
                assert_eq!(wire.ok("test.release", json!({"point": "worktree.create"}))["released"], true);
                drop(wire);
                eventually("the next guarded restart is accepted", PATIENCE, || {
                    let out = inst.cli().args(["core", "restart", "--if-idle"]).run();
                    out.exit == 0 || {
                        out.assert_err("busy");
                        false
                    }
                });
                let exited_ms = exited.recv_timeout(PATIENCE).expect("the old core exits");
                assert!(repo.has_ref("refs/heads/feat/held"), "the held create finished before the restart");
                let state = connected_clean(&mut app, &old);
                let new = assert_current_core(&inst, &old);
                assert_eq!(state["core_pid"], new.pid, "the app reconnects to its build: {state:#}");
                let started_ms = started_ms(&new);
                assert!(started_ms >= exited_ms, "the new core started at {started_ms}, before the old one exited at {exited_ms}");
                drop(app);
            },
        );

        j.step(
            "race: terminal.new against restart_if_idle, 50 times; one side wins and no spawned PTY dies",
            &["AC-UPG-09"],
            || {
                let project = inst.project();
                let block_exe = inst.helper("zk-test-block");
                let mut daemon = inst.daemon();
                let mut outcomes = [0usize; 2];
                for race in 0..RACES {
                    let block = BlockHandle::new(&inst);
                    let params = json!({"cwd": project.to_str().expect("UTF-8"), "argv": [block_exe.to_str().expect("UTF-8"), block.arg()]});
                    let barrier = Arc::new(Barrier::new(2));
                    let mut spawner = RawConn::connect_as(inst.socket(), "cli").expect("spawn link");
                    let mut restarter = RawConn::connect_as(inst.socket(), "cli").expect("restart link");
                    let spawn = thread::spawn({
                        let barrier = Arc::clone(&barrier);
                        move || {
                            barrier.wait();
                            spawner.call("terminal.new", params)
                        }
                    });
                    let restart = thread::spawn({
                        let barrier = Arc::clone(&barrier);
                        move || {
                            barrier.wait();
                            restarter.call("core.restart", json!({"if_idle": true}))
                        }
                    });
                    let (spawned, terminal) = outcome(spawn.join().expect("spawn thread"), "spawn");
                    let (restarted, _) = outcome(restart.join().expect("restart thread"), "restart");
                    match (spawned, restarted) {
                        (true, false) => {
                            let pty = wait_for("the spawned PTY", PATIENCE, || blocked(&inst, &block).pop());
                            assert!(daemon.is_alive(), "race {race}: the busy core keeps serving");
                            assert!(procs::alive(pty.0, pty.1), "race {race}: the spawned PTY {} runs", pty.0);
                            let id = terminal.expect("the new terminal")["id"].as_str().expect("terminal id").to_owned();
                            inst.cli().args(["terminal", "close", &id, "--force"]).run().assert_ok();
                            block.release();
                            eventually("the terminal gone", PATIENCE, || daemon.core_status()["live_terminals"] == 0);
                            outcomes[0] += 1;
                        }
                        (false, true) => {
                            daemon.wait_exit(PATIENCE);
                            assert_eq!(blocked(&inst, &block), [], "race {race}: nothing was launched");
                            drop(block);
                            daemon = inst.start_daemon_direct();
                            outcomes[1] += 1;
                        }
                        other => panic!("race {race}: (spawn ok, restart ok) = {other:?}: {}", inst.core_log()),
                    }
                }
                journey::record("races", json!({"spawn_ok_restart_busy": outcomes[0], "spawn_busy_restart_ok": outcomes[1]}));
            },
        );

        // An instance of its own: the install-dir binary must be the file its first launcher ran from.
        let private = j.instance(|b| b);
        j.step(
            "the install-dir binary is overwritten and then deleted while the daemon serves",
            &["AC-UPG-02"],
            || {
                let exe = private.zookeepr();
                let original = std::fs::read(&exe).expect("read the install-dir binary");
                let install = |bytes: &[u8]| {
                    std::fs::write(&exe, bytes).expect("write the install-dir binary");
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
                    }
                };
                // The harness installs a hard link to the shared test binary; a release install is its own file,
                // and the daemon is started from it.
                std::fs::remove_file(&exe).expect("detach the hard link");
                install(&original);
                private.cli().args(["terminal", "list"]).run().assert_ok();
                let core = private.daemon();
                let status = || {
                    let mut conn = RawConn::connect_as(private.socket(), "cli").expect("connect to the daemon");
                    matches!(conn.call("core.status", json!({})).expect("core.status"), Reply::Ok(_))
                };
                assert!(status());
                let mut longer = original.clone();
                longer.push(0);
                std::fs::write(&exe, &longer).expect("overwrite the install-dir binary");
                assert!(core.is_alive() && status(), "the daemon serves after the overwrite");
                std::fs::remove_file(&exe).expect("delete the install-dir binary");
                assert!(core.is_alive() && status(), "the daemon serves after the delete");
                // Put it back: the harness stops the daemon through it.
                install(&original);
            },
        );
        private.assert_sentinels_untouched();
        inst.assert_sentinels_untouched();
    }
}
