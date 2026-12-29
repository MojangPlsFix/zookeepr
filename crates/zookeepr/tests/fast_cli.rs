//! The CLI's connection against a scripted fake daemon on a managed socket (M1.C1; D43, PLAN §Handshake): the
//! `hello` carries `client:"cli"`, this build's proto and the caller context from `ZOOKEEPR_TERMINAL_ID` and
//! the cwd (AC-CLI-09, transport half), the request follows with the mapped params, and every final reply
//! becomes its envelope and exit code: `ok` → 0 after a long operation's op id, `err` → 1, a closed connection
//! → 3. Hermetic: no daemon is started. Part of the mutation suite.
#![cfg(unix)]

mod cli_home;

use std::fs;
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use cli_home::Home;
use serde_json::{Value, json};
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;

/// The next stream-0 message from the CLI.
fn next(sock: &mut UnixStream) -> Value {
    let frame = read_frame(sock, Origin::Client).unwrap().expect("a message");
    assert_eq!(frame.kind(), Kind::Msg);
    serde_json::from_slice(frame.payload()).unwrap()
}

fn send(sock: &mut UnixStream, msg: &Value) {
    write_frame(sock, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap()).unwrap();
}

fn welcome() -> Value {
    json!({"welcome": {"proto": PROTO, "build": "fake", "pid": 1, "started_ms": 0,
        "env": {"id": "native", "kind": "native", "home": "/", "shell": "/bin/sh", "uid": 0},
        "ghostty": "0", "safe_mode": false, "live_terminals": 0, "persistence": "durable"}})
}

/// `msg` framed as a stream-0 message.
fn framed(msg: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_frame(&mut out, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap()).unwrap();
    out
}

/// Runs the CLI as a managed caller against a fake daemon that answers its `hello` with `answer` (raw bytes),
/// then reads the request, if one comes, and lets `script` drive the rest; returns the run and what the CLI sent
/// (`hello`, request or null). Nothing but `hello` may come before the answer: a core that recorded a request
/// and died before answering would otherwise have it run again by its successor.
fn against(
    args: &[&str],
    terminal: Option<&str>,
    answer: Vec<u8>,
    script: impl FnOnce(&mut UnixStream, &Value) + Send + 'static,
) -> (cli_home::Run, Value, Value) {
    let home = Home::new();
    let socket = home.run_dir_socket("core.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let hello = next(&mut sock);
        sock.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let early = std::io::Read::read(&mut sock, &mut [0u8; 1]);
        assert!(
            early
                .as_ref()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock),
            "the request came before the answer: {early:?}"
        );
        sock.set_read_timeout(None).unwrap();
        std::io::Write::write_all(&mut sock, &answer).unwrap();
        let request = match read_frame(&mut sock, Origin::Client) {
            Ok(Some(frame)) => serde_json::from_slice(frame.payload()).unwrap(),
            _ => Value::Null,
        };
        if !request.is_null() {
            script(&mut sock, &request);
        }
        (hello, request)
    });
    let mut vars = vec![("ZOOKEEPR_SOCKET", socket.to_str().unwrap())];
    if let Some(id) = terminal {
        vars.push(("ZOOKEEPR_TERMINAL_ID", id));
    }
    let run = home.run_with(args, &vars);
    // A CLI that never connected leaves the fake blocked in `accept`: this empty connection fails it instead.
    if !server.is_finished() {
        drop(UnixStream::connect(&socket));
    }
    let (hello, request) = server.join().expect("the CLI did not send hello");
    assert!(
        !home.layout.core_lock().exists(),
        "a managed caller never starts a daemon"
    );
    (run, hello, request)
}

#[test]
fn fast_cli_hello_carries_the_caller_context() {
    let (run, hello, request) = against(
        &["project", "list"],
        Some("t_9f2c1a00"),
        framed(&welcome()),
        |sock, req| {
            send(sock, &json!({"id": req["id"], "ok": [{"id": "p_1"}]}));
        },
    );
    assert_eq!(run.ok(), json!([{"id": "p_1"}]));
    let hello = &hello["hello"];
    assert_eq!(hello["client"], "cli");
    assert_eq!(hello["proto"], PROTO);
    assert_eq!(hello["build"], env!("CARGO_PKG_VERSION"));
    assert_eq!(hello["caller"]["terminal"], "t_9f2c1a00");
    let cwd = hello["caller"]["cwd"].as_str().unwrap();
    assert!(cwd.contains("zkcli-"), "{cwd}");
    assert_eq!(request["m"], "project.list");
    assert_eq!(request["p"], json!({}));
}

#[test]
fn fast_cli_request_params_resolve_paths_against_the_cwd() {
    let (run, hello, request) = against(
        &["project", "add", "app", "--folder"],
        None,
        framed(&welcome()),
        |sock, req| {
            send(sock, &json!({"id": req["id"], "ok": {"id": "p_1"}}));
        },
    );
    run.ok();
    assert!(hello["hello"]["caller"].get("terminal").is_none());
    let cwd = hello["hello"]["caller"]["cwd"].as_str().unwrap();
    assert_eq!(request["p"]["path"], format!("{cwd}/app"));
    assert_eq!(request["p"]["folder"], true);
}

#[test]
fn fast_cli_long_operation_then_final_result_exits_0() {
    let (run, _, _) = against(&["status"], None, framed(&welcome()), |sock, req| {
        send(sock, &json!({"ev": "activity", "seq": 1, "terminal": "t_1"}));
        // A frame of another stream is not a stream-0 message.
        write_frame(sock, 5, Kind::Data, b"not json").unwrap();
        send(sock, &json!({"id": 99, "ok": "not mine"}));
        send(sock, &json!({"id": req["id"], "op": "op_3f1a"}));
        send(sock, &json!({"id": req["id"], "ok": {"done": true}}));
    });
    assert_eq!(run.ok(), json!({"done": true}));
    assert_eq!(run.stdout, "{\"ok\":true,\"result\":{\"done\":true}}\n");
}

#[test]
fn fast_cli_command_error_exits_1() {
    let (run, _, _) = against(&["project", "remove", "p_x"], None, framed(&welcome()), |sock, req| {
        send(
            sock,
            &json!({"id": req["id"], "err": {"code": "busy", "message": "agents working", "hint": "use --force"}}),
        );
    });
    let err = run.err(1);
    assert_eq!(
        err,
        json!({"code": "busy", "message": "agents working", "hint": "use --force"})
    );
}

#[test]
fn fast_cli_refused_handshake_is_a_transport_error() {
    let refused = json!({"refused": {"code": "proto_mismatch", "have": PROTO + 1, "build": "x", "live_terminals": 0}});
    let (run, _, request) = against(&["project", "list"], None, framed(&refused), |sock, req| {
        send(
            sock,
            &json!({"id": req["id"], "err": {"code": "proto_mismatch", "message": "m", "hint": "run `zookeepr core restart`"}}),
        );
    });
    assert_eq!(run.err(3)["code"], "proto_mismatch");
    assert_eq!(request["m"], "project.list", "a refused hello still gets the request");
}

#[test]
fn fast_cli_closed_connection_exits_3() {
    let (run, _, _) = against(&["project", "list"], None, framed(&welcome()), |sock, _| {
        sock.shutdown(std::net::Shutdown::Both).unwrap();
    });
    let err = run.err(3);
    assert_eq!(err["code"], "unavailable");
    assert_eq!(err["message"], "the core closed the connection");
}

#[test]
fn fast_cli_broken_frame_exits_3() {
    let (run, _, request) = against(&["project", "list"], None, vec![0xff; 16], |_, _| {});
    assert!(request.is_null(), "a broken answer gets no request: {request}");
    let err = run.err(3);
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .starts_with("the connection to the core broke"),
        "{err}"
    );
}

/// `--version` prints the binary's build `<ver>+<hash8>` (FNV-1a 32 of its bytes, its versioned copy's key): two
/// binaries of one version are two builds (AC-UPG-01), and a daemon of this binary reports the same build.
#[test]
fn fast_cli_version_is_the_build_of_the_binary() {
    let home = Home::new();
    let mut fnv = zookeepr::ipc::launch::versions::Fnv32::default();
    fnv.update(&fs::read(env!("CARGO_BIN_EXE_zookeepr")).unwrap());
    let run = home.run(&["--version"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (
            0,
            format!("zookeepr {}+{}\n", env!("CARGO_PKG_VERSION"), fnv.hash8()).as_str()
        )
    );
    home.assert_untouched();
}

/// `zookeepr agent hooks remove` (the installers' uninstall, D55): takes our session hook out of the instance's
/// harness config, keeps the user's own settings, says what it removed, starts no daemon; a second run finds none.
#[test]
fn fast_cli_agent_hooks_remove_takes_out_only_ours() {
    use zookeepr::agent::harness::Harness;
    use zookeepr::agent::hooks;
    use zookeepr::term::spawn::Os;
    let home = Home::new();
    let dir = home.path("providers/claude");
    fs::create_dir_all(&dir).unwrap();
    let mine = "{\n  // mine\n  \"model\": \"opus\"\n}\n";
    let with_ours = hooks::install(Some(mine), &hooks::group(&Harness::Claude.mark(), Os::Unix))
        .unwrap()
        .unwrap();
    fs::write(dir.join("settings.json"), &with_ours).unwrap();
    let run = home.run(&["agent", "hooks", "remove"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (
            0,
            format!("removed the Claude Code session hook from {}\n", dir.display()).as_str(),
            ""
        )
    );
    assert_eq!(fs::read_to_string(dir.join("settings.json")).unwrap(), mine);
    let run = home.run(&["agent", "hooks", "remove"]);
    assert_eq!((run.code, run.stdout.as_str()), (0, "no session hooks to remove\n"));
    home.assert_untouched();
}

#[test]
fn fast_cli_usage_error_touches_nothing() {
    let home = Home::new();
    let run = home.run(&["project", "add"]);
    assert_eq!(run.err(2)["code"], "bad_request");
    assert!(run.stderr.contains("Usage"), "{}", run.stderr);
    home.assert_untouched();
    let help = home.run(&["project", "--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("add") && help.stderr.is_empty());
    assert!(fs::read_dir(&home.root).unwrap().count() == 1, "only fakehome exists");
}
