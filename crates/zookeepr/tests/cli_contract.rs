//! The CLI contract against real daemons autostarted under a temp `ZOOKEEPR_HOME` (M1.C1, M1.C2; D43, D44):
//! the envelope shapes on a pipe and on a terminal (AC-CLI-01, AC-CLI-02), usage errors that touch nothing
//! (AC-CLI-03), `unavailable` when autostart is impossible (AC-CLI-04), `sandbox_denied` for every managed
//! connect failure with nothing spawned (AC-CLI-05), the protocol mismatch (AC-CLI-06, `test-hooks`),
//! `--help`/`--version` (AC-CLI-15), `core status|stop|restart` (AC-CLI-17, AC-CLI-18), the folder project verbs
//! (AC-CLI-19), `project.*` persisted across a daemon restart, the `status` verb's transport failures
//! (AC-SEC-02, AC-SEC-07, AC-SEC-15, AC-SEC-16, AC-SEC-17; M3.C1), the terminal verbs' autostart variants (AC-CORE-49) and their records
//! durable before the reply (AC-PERSIST-26).
#![cfg(target_os = "linux")]

mod cli_home;

use std::fs;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cli_home::{Home, is_root};
use serde_json::{Value, json};
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const HINT_SANDBOX: &str = "escalated permissions";

/// Starts a daemon through an unmanaged CLI call and returns its pid.
fn autostarted(home: &Home) -> u64 {
    home.run(&["project", "list"]).ok();
    assert!(home.daemon_running());
    home.daemon_pid()
}

#[test]
fn success_envelope_compact_and_pretty() {
    // AC-CLI-01.
    let home = Home::new();
    let piped = home.run(&["project", "list"]);
    assert_eq!(piped.code, 0, "{}", piped.stderr);
    assert_eq!(piped.stdout, "{\"ok\":true,\"result\":[]}\n");

    // The same command with stdout on a terminal.
    let master = rustix::pty::openpt(rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY).unwrap();
    rustix::pty::grantpt(&master).unwrap();
    rustix::pty::unlockpt(&master).unwrap();
    let name = rustix::pty::ptsname(&master, Vec::new()).unwrap();
    let slave = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap();
    let status = home
        .command(&["project", "list"])
        .stdout(Stdio::from(OwnedFd::from(slave)))
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));
    let mut master = fs::File::from(master);
    let mut buf = vec![0; 4096];
    let n = master.read(&mut buf).unwrap();
    let text = String::from_utf8(buf[..n].to_vec()).unwrap().replace("\r\n", "\n");
    assert!(text.lines().count() > 1, "not pretty: {text:?}");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"ok": true, "result": []})
    );
}

#[test]
fn command_error_envelope_exit_1() {
    // AC-CLI-02 (the enumeration of the error enum is `cli::outcome::tests`).
    let home = Home::new();
    let run = home.run(&["project", "remove", "p_doesnotexist"]);
    let err = run.err(1);
    assert_eq!(err["code"], "project_not_found");
    assert!(!err["message"].as_str().unwrap().is_empty());
    assert_eq!(err.as_object().unwrap().keys().collect::<Vec<_>>(), ["code", "message"]);
    assert_eq!(run.stdout.lines().count(), 1);
}

#[test]
fn usage_errors_exit_2_no_daemon_contact() {
    // AC-CLI-03 (and AC-CLI-10's `--env` refusals).
    let home = Home::new();
    for argv in [
        &["project", "frobnicate"][..],
        &["project", "add"],
        &["project", "add", "--name", "x"],
        &["core", "frobnicate"],
        &["core", "restart", "--now"],
        &["core"],
        &["project", "list", "--env", "native"],
        &["env", "edit", "native"],
        &[],
    ] {
        let run = home.run(argv);
        let err = run.err(2);
        assert_eq!(err["code"], "bad_request", "{argv:?}");
        assert!(!run.stderr.is_empty(), "{argv:?}");
    }
    home.assert_untouched();
}

#[test]
fn autostart_failure_unavailable_exit_3() {
    // AC-CLI-04: the versioned-copy dir is unwritable, so no daemon can be prepared.
    if is_root() {
        return zookeepr_testkit::skip_without("unprivileged", "root writes into a 0500 core dir");
    }
    let home = Home::new();
    fs::create_dir_all(&home.layout.core).unwrap();
    fs::set_permissions(&home.layout.core, fs::Permissions::from_mode(0o500)).unwrap();
    let err = home.run(&["project", "list"]).err(3);
    assert_eq!(err["code"], "unavailable");
    assert!(!home.daemon_running());
}

/// The managed cases of AC-CLI-05 on `home`, whose `ZOOKEEPR_SOCKET` is `socket`, for `project list`, the
/// `status` verb (AC-SEC-17) and `core status` (AC-SEC-07).
fn assert_sandbox_denied(home: &Home, socket: &str, case: &str, extra: &[(&str, &str)]) {
    let mut vars = vec![("ZOOKEEPR_SOCKET", socket), ("ZOOKEEPR_TERMINAL_ID", "t_00000001")];
    vars.extend_from_slice(extra);
    for verb in [&["project", "list"][..], &["status"], &["core", "status"]] {
        let err = home.run_with(verb, &vars).err(3);
        assert_eq!(err["code"], "sandbox_denied", "{case} {verb:?}");
        assert!(err["hint"].as_str().unwrap().contains(HINT_SANDBOX), "{case} {verb:?}");
    }
}

/// How many daemons have started under `home` (their `core serve started` lines in `core.log`).
fn daemon_starts(home: &Home) -> usize {
    fs::read_to_string(home.layout.core_log())
        .unwrap_or_default()
        .matches("core serve started")
        .count()
}

#[test]
fn terminal_verbs_autostart_variants() {
    // AC-CORE-49: an unmanaged `terminal list` with no daemon autostarts one within 15 s (AC-CORE-03).
    let home = Home::new();
    let start = Instant::now();
    assert_eq!(home.run(&["terminal", "list"]).ok(), json!([]));
    assert!(start.elapsed() < Duration::from_secs(15), "{:?}", start.elapsed());
    // A daemon answers before it logs its start: the starts are counted once it is gone.
    let stop = |starts| {
        home.run(&["core", "stop"]).ok();
        home.wait_gone();
        assert_eq!(daemon_starts(&home), starts, "one daemon each time");
    };

    // 16 simultaneous calls start one daemon, 20 times (AC-CORE-04).
    for rep in 0..20 {
        stop(rep + 1);
        let calls: Vec<_> = (0..16)
            .map(|_| {
                home.command(&["terminal", "list"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for call in calls {
            let run: cli_home::Run = call.wait_with_output().unwrap().into();
            assert_eq!(run.ok(), json!([]), "repetition {rep}");
        }
    }
    stop(21);
    assert_eq!(home.run(&["terminal", "list"]).ok(), json!([]));

    // After `kill -9` the stale socket is replaced by an autostarted daemon (AC-CORE-06).
    let old = home.daemon_pid();
    let killed = Command::new("kill").args(["-9", &old.to_string()]).status().unwrap();
    assert!(killed.success());
    home.wait_gone();
    assert!(home.layout.socket.exists(), "the stale socket remains");
    assert_eq!(home.run(&["terminal", "list"]).ok(), json!([]));
    assert_ne!(home.daemon_pid(), old);
}

#[test]
fn cli_lifecycle_durable_before_reply() {
    // AC-PERSIST-26: `kill -9` of the core and its PTY holder (a loss the terminals do not survive) right after
    // `terminal new` printed its result, 50 times (ten in each of five homes at once); each run also closes a
    // terminal first.
    std::thread::scope(|scope| {
        for _ in 0..5 {
            scope.spawn(kill_after_new_and_close);
        }
    });
}

fn kill_after_new_and_close() {
    let home = Home::new();
    let project = home.add_project();
    let kill9 = || {
        let pid = home.daemon_pid().to_string();
        assert!(Command::new("kill").args(["-9", &pid]).status().unwrap().success());
        home.kill_holders();
        home.wait_gone();
    };
    let new = || {
        home.run_in(&project, &["terminal", "new", "--", "/bin/cat"]).ok()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (mut kept, mut closed) = (Vec::new(), Vec::new());
    for _ in 0..10 {
        let gone = new();
        assert_eq!(home.run(&["terminal", "close", &gone]).ok()["closed"], true);
        closed.push(gone);
        kept.push(new());
        kill9();
    }
    home.run(&["terminal", "list"]).ok();
    let text = fs::read_to_string(home.layout.state.join("workspace.json")).unwrap();
    let workspace: Value = serde_json::from_str(&text).unwrap();
    let records = workspace["terminals"].as_array().unwrap();
    let state = |id: &str| {
        records
            .iter()
            .find(|r| r["id"] == id)
            .map(|r| r["state"]["type"].clone())
    };
    // The loop is a crash loop: from the third unclean start the daemon is in safe mode (AC-RESUME-20, D41).
    for id in &kept {
        let rec = records
            .iter()
            .find(|r| r["id"] == *id)
            .unwrap_or_else(|| panic!("{id}: record missing"));
        let post_crash = rec["state"]["type"] == "lost"
            || (rec["state"]["type"] == "stopped" && rec["state"]["reason"] == "safe_mode");
        assert!(post_crash, "{id}: {}", rec["state"]);
    }
    for id in &closed {
        assert_eq!(state(id), None, "{id}: a closed terminal leaves no record");
    }
}

/// Makes `run` a mode-0700 directory of another user: chowned as root, else a link to one of root's own.
fn run_dir_of_another_user(run: &Path) {
    if is_root() {
        fs::create_dir(run).unwrap();
        fs::set_permissions(run, fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::chown(run, Some(65_534), None).unwrap();
        return;
    }
    let ours = rustix::process::geteuid().as_raw();
    let theirs = ["/var/lib/private", "/var/cache/ldconfig", "/root"]
        .into_iter()
        .find(|dir| fs::metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() != ours && m.mode() & 0o777 == 0o700))
        .expect("a mode-0700 directory of another user");
    std::os::unix::fs::symlink(theirs, run).unwrap();
}

#[test]
fn status_verb_bad_run_dir_fails_loudly() {
    // AC-SEC-02 (`core status`) and AC-SEC-15 (`status`): an isolated `<h>/run` at mode 0755, or another user's.
    for verb in [&["status"][..], &["core", "status"]] {
        for (other_owner, reason) in [(false, "has mode 0755"), (true, "is owned by uid")] {
            let home = Home::new();
            let run = home.layout.socket.parent().unwrap().to_path_buf();
            if other_owner {
                run_dir_of_another_user(&run);
            } else {
                fs::create_dir_all(&run).unwrap();
                fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let err = home.run(verb).err(3);
            assert_eq!(err["code"], "unavailable", "{verb:?}");
            let message = err["message"].as_str().unwrap();
            assert!(
                message.contains(&format!("run dir {} {reason}", run.display())),
                "{verb:?}: {message}"
            );
            home.assert_untouched();
        }
    }
}

#[test]
fn status_verb_long_socket_path() {
    // AC-SEC-16: a `ZOOKEEPR_HOME` whose socket path exceeds 106 bytes.
    let mut home = Home::new();
    let long = home.root.join("x".repeat(120));
    fs::create_dir_all(&long).unwrap();
    home.env
        .push(("ZOOKEEPR_HOME".to_owned(), long.to_str().unwrap().to_owned()));
    let err = home.run(&["status"]).err(3);
    assert_eq!(err["code"], "unavailable");
    let message = err["message"].as_str().unwrap();
    let socket = long.join("run").join("core.sock");
    assert!(
        message.contains(&format!("is {} bytes", socket.as_os_str().len())),
        "{message}"
    );
    assert!(!socket.exists(), "nothing is bound");
    assert!(!long.join("run").exists(), "nothing is created");
}

#[test]
fn managed_terminal_never_autostarts() {
    // AC-CLI-05: ENOENT, ECONNREFUSED, EACCES (not as root) and, in `test-hooks` builds, EPERM.
    let home = Home::new();
    let missing = home.run_dir_socket("missing.sock");
    assert_sandbox_denied(&home, missing.to_str().unwrap(), "ENOENT", &[]);
    let stale = home.run_dir_socket("stale.sock");
    drop(UnixListener::bind(&stale).unwrap());
    assert_sandbox_denied(&home, stale.to_str().unwrap(), "ECONNREFUSED", &[]);
    let live = home.run_dir_socket("live.sock");
    let _listener = UnixListener::bind(&live).unwrap();
    if cfg!(feature = "test-hooks") {
        assert_sandbox_denied(
            &home,
            live.to_str().unwrap(),
            "EPERM",
            &[("ZOOKEEPR_TEST_FAULT", "connect.eperm")],
        );
    }
    if is_root() {
        zookeepr_testkit::skip_without("unprivileged", "root ignores mode 000: the EACCES case");
    } else {
        fs::set_permissions(&live, fs::Permissions::from_mode(0o000)).unwrap();
        assert_sandbox_denied(&home, live.to_str().unwrap(), "EACCES", &[]);
    }
    home.assert_untouched();
    assert!(stale.exists(), "the stale socket was removed");

    // A daemon that already runs is left alone.
    let pid = autostarted(&home);
    assert_sandbox_denied(&home, missing.to_str().unwrap(), "ENOENT with a daemon", &[]);
    assert_eq!(home.daemon_pid(), pid);
}

#[test]
fn unmanaged_caller_autostarts_over_missing_and_stale_sockets() {
    // AC-CLI-05 control: the same situations without ZOOKEEPR_SOCKET start a daemon.
    let home = Home::new();
    assert!(!home.layout.socket.exists());
    home.run(&["project", "list"]).ok();
    home.run(&["core", "stop"]).ok();
    home.wait_gone();
    assert!(
        home.layout.socket.exists(),
        "the stale socket is left for the next lock holder"
    );
    home.run(&["project", "list"]).ok();
    assert!(home.daemon_running());
}

#[cfg(feature = "test-hooks")]
#[test]
fn proto_mismatch_exit_3_with_restart_hint() {
    // AC-CLI-06.
    let home = Home::new();
    autostarted(&home);
    let other = (PROTO + 1).to_string();
    let vars = [("ZOOKEEPR_TEST_PROTO", other.as_str())];
    let err = home.run_with(&["project", "list"], &vars).err(3);
    assert_eq!(err["code"], "proto_mismatch");
    assert!(err["hint"].as_str().unwrap().contains("zookeepr core restart"));
    assert_eq!(home.run_with(&["core", "status"], &vars).ok()["running"], true);
}

#[test]
fn help_lists_public_verbs_hides_reporter() {
    // AC-CLI-15.
    let home = Home::new();
    let help = home.run(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(!help.stdout.starts_with('{'));
    for noun in [
        "status", "project", "worktree", "group", "terminal", "agent", "env", "config", "update", "notify", "skill",
        "core",
    ] {
        assert!(
            help.stdout.lines().any(|line| line.trim_start().starts_with(noun)),
            "{noun}:\n{}",
            help.stdout
        );
    }
    assert!(!help.stdout.contains("report-claude"));
    assert!(!help.stdout.lines().any(|l| l.trim_start().starts_with("usage ")));
    home.assert_untouched();

    let version = home.run(&["--version"]);
    assert_eq!(version.code, 0);
    let build = home.run(&["status"]).ok()["core"]["build"].clone();
    let build = build.as_str().unwrap();
    assert_eq!(version.stdout, format!("zookeepr {build}\n"));
    let welcome = raw_hello(&home);
    assert_eq!(welcome["build"], build);
}

/// The `welcome` a raw client gets from the running daemon.
fn raw_hello(home: &Home) -> Value {
    let mut wire = Wire::connect(home);
    wire.welcome.take().unwrap_or_else(|| panic!("no welcome"))
}

#[test]
fn core_status_no_daemon_exact() {
    // AC-CLI-17.
    let home = Home::new();
    let run = home.run(&["core", "status"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "{\"ok\":true,\"result\":{\"running\":false}}\n")
    );
    home.assert_untouched();
    let pid = autostarted(&home);
    let status = home.run(&["core", "status"]).ok();
    assert_eq!(status["running"], true);
    assert_eq!(status["pid"], pid);
}

#[test]
fn core_stop_restart_shapes() {
    // AC-CLI-18.
    let home = Home::new();
    assert_eq!(home.run(&["core", "stop"]).err(3)["code"], "unavailable");
    assert_eq!(home.run(&["core", "restart"]).err(3)["code"], "unavailable");
    home.assert_untouched();

    let pid = autostarted(&home);
    let project = home.add_project();
    let term = home.run_in(&project, &["terminal", "new", "--", "/bin/cat"]).ok();
    assert_eq!(term["running"], true);
    let busy = home.run(&["core", "restart", "--if-idle"]).err(1);
    assert_eq!(busy["code"], "busy");
    assert_eq!(home.daemon_pid(), pid);
    let restarted = home.run(&["core", "restart"]).ok();
    assert_eq!(restarted["restarted"], true);
    assert_eq!(restarted["terminals"], 1);
    assert_ne!(home.run(&["core", "status"]).ok()["pid"], pid);

    let stopped = home.run(&["core", "stop"]).ok();
    assert_eq!(stopped["stopped"], true);
    assert!(stopped["terminals"].is_u64());
    home.wait_gone();
}

#[test]
fn project_verbs_shapes_and_errors() {
    // AC-CLI-19, folder part (M1.C2).
    let home = Home::new();
    let app = home.path("src/app");
    let lib = home.path("src/lib");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir_all(&lib).unwrap();

    let added = home.run(&["project", "add", "src/app", "--folder"]).ok();
    let id = added["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("p_"), "{id}");
    assert_eq!(added["name"], "app");
    assert_eq!(added["env"], "native");
    assert_eq!(added["root"], app.to_str().unwrap());
    assert_eq!(added["kind"], "folder");
    assert_eq!(added["focused"], false);
    let again = home.run(&["project", "add", "--folder", app.to_str().unwrap()]).ok();
    assert_eq!(again["id"], id.as_str());

    let named = home
        .run(&[
            "project",
            "add",
            lib.to_str().unwrap(),
            "--folder",
            "--name",
            "Core lib",
            "--focus",
        ])
        .ok();
    assert_eq!(named["name"], "Core lib");
    assert_eq!(named["focused"], false, "no app attached");

    let list = home.run(&["project", "list"]).ok();
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [id.as_str(), named["id"].as_str().unwrap()]);

    let removed = home.run(&["project", "remove", "Core lib"]).ok();
    assert_eq!(removed, json!({"removed": true, "terminals_closed": []}));
    assert!(lib.is_dir(), "remove forgets only");
    let removed = home.run(&["project", "remove", &id]).ok();
    assert_eq!(removed["removed"], true);
    assert_eq!(home.run(&["project", "list"]).ok(), json!([]));

    let missing = home.run(&["project", "add", "nope", "--folder"]).err(1);
    assert_eq!(missing["code"], "path_not_found");
    let not_repo = home.run(&["project", "add", app.to_str().unwrap()]).err(1);
    assert_eq!(not_repo["code"], "not_a_repo");
    assert!(not_repo["hint"].as_str().unwrap().contains("--folder"));
}

/// A raw protocol client.
struct Wire {
    sock: UnixStream,
    welcome: Option<Value>,
    next: u64,
}

impl Wire {
    fn connect(home: &Home) -> Wire {
        let mut sock = UnixStream::connect(&home.layout.socket).unwrap();
        let hello = json!({"hello": {"proto": PROTO, "client": "cli", "build": "test"}});
        write_frame(&mut sock, 0, Kind::Msg, &serde_json::to_vec(&hello).unwrap()).unwrap();
        let mut wire = Wire {
            sock,
            welcome: None,
            next: 1,
        };
        match wire.recv() {
            DaemonMsg::Welcome(welcome) => wire.welcome = Some(serde_json::to_value(welcome).unwrap()),
            other => panic!("{other:?}"),
        }
        wire
    }

    fn recv(&mut self) -> DaemonMsg {
        loop {
            let frame = read_frame(&mut self.sock, Origin::Daemon).unwrap().unwrap();
            if frame.kind() == Kind::Msg {
                return decode_daemon_msg(frame.payload()).unwrap();
            }
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Reply {
        let id = self.next;
        self.next += 1;
        let req = json!({"id": id, "m": method, "p": params});
        write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(&req).unwrap()).unwrap();
        self.sock.flush().unwrap();
        loop {
            if let DaemonMsg::Response(r) = self.recv()
                && r.id == id
            {
                return r.reply;
            }
        }
    }
}

fn ok(reply: Reply) -> Value {
    match reply {
        Reply::Ok(value) => value,
        other => panic!("{other:?}"),
    }
}

#[test]
fn projects_round_trip_on_the_wire_and_persist_across_restart() {
    // project.add/list/update/remove over a raw socket, with the `upsert`/`remove` events, then a daemon
    // restart: the projects and their user order come back from workspace.json.
    let home = Home::new();
    let dirs: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|n| {
            let dir = home.path(n);
            fs::create_dir_all(&dir).unwrap();
            dir.to_str().unwrap().to_owned()
        })
        .collect();
    autostarted(&home);
    let mut watcher = Wire::connect(&home);
    ok(watcher.call("events.subscribe", json!({})));
    let mut wire = Wire::connect(&home);
    let ids: Vec<String> = dirs
        .iter()
        .map(|dir| {
            let added = ok(wire.call("project.add", json!({"path": dir, "folder": true})));
            added["id"].as_str().unwrap().to_owned()
        })
        .collect();
    let DaemonMsg::Event(event) = watcher.recv() else {
        panic!("no event")
    };
    let event = serde_json::to_value(event).unwrap();
    assert_eq!(
        (event["ev"].clone(), event["kind"].clone()),
        (json!("upsert"), json!("project"))
    );
    assert_eq!(event["value"]["id"], ids[0].as_str());

    assert_eq!(
        ok(wire.call("project.update", json!({"id": ids[2], "order": 0}))),
        json!({})
    );
    ok(wire.call("project.remove", json!({"id": ids[1]})));
    match wire.call("project.update", json!({"id": "p_nope", "order": 0})) {
        Reply::Err(err) => assert_eq!(serde_json::to_value(err.code).unwrap(), "project_not_found"),
        other => panic!("{other:?}"),
    }
    match wire.call("project.add", json!({"folder": true})) {
        Reply::Err(err) => assert_eq!(serde_json::to_value(err.code).unwrap(), "bad_request"),
        other => panic!("{other:?}"),
    }
    let order = |list: Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let expected = vec![ids[2].clone(), ids[0].clone()];
    assert_eq!(order(ok(wire.call("project.list", json!({})))), expected);
    drop((wire, watcher));

    home.run(&["core", "restart"]).ok();
    assert_eq!(order(home.run(&["project", "list"]).ok()), expected);
    home.run(&["core", "stop"]).ok();
    home.wait_gone();
    assert_eq!(order(home.run(&["project", "list"]).ok()), expected);
}
