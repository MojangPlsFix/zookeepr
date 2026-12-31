//! The `terminal` CLI verbs against a real daemon in a temp `ZOOKEEPR_HOME` (M3.C2; D44, D46): `terminal new`
//! and `terminal list` shapes, placement and errors (AC-CLI-21), `terminal send` as a bracketed paste then Enter
//! after 50 ms (AC-CLI-22), its all-or-nothing refusals (AC-CLI-23), `terminal read` bounds without a resize
//! (AC-CLI-24) and `terminal close` killing the process tree, `busy` without `--force` (AC-CLI-25).
//!
//! The program that records its input is this test binary run as [`input_logger`]: raw mode through the testkit's
//! probe terminal, every chunk it reads appended to a log with its arrival time. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::msg::{EventBody, Reply};
use zookeepr_testkit::probe::Term;
use zookeepr_testkit::script::unescape;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, procs, wait_for};

/// The libtest filter that runs [`input_logger`] as a program.
const LOGGER: &str = "input_logger";
/// The argument naming the logger's log file (a libtest filter that matches no test).
const LOG_ARG: &str = "zk-c2-log=";
/// The argument carrying what the logger prints first (`\e` escapes, like `zk-emit --text`).
const PRINT_ARG: &str = "zk-c2-print=";
/// What the logger prints once its terminal is raw and its preamble is out.
const READY: &str = "zk-c2-ready";
/// Mode 2004 on.
const BRACKETED: &str = "\\e[?2004h";

fn instance(builder: zookeepr_testkit::InstanceBuilder) -> Instance {
    let inst = builder.build();
    inst.start_daemon_direct();
    inst.project();
    inst
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn id_of(v: &Value) -> String {
    v["id"].as_str().unwrap().to_owned()
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(id_of).collect()
}

/// A terminal running the input logger after printing `print`; returns its id and log once it is ready.
fn logger(inst: &Instance, print: &str) -> (String, PathBuf) {
    let log = inst.path(&format!("test/input-{}.log", inst.next_id()));
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(&log, "").unwrap();
    let exe = s(&std::env::current_exe().unwrap());
    let (log_arg, print_arg) = (format!("{LOG_ARG}{}", s(&log)), format!("{PRINT_ARG}{print}"));
    let mut argv: Vec<&str> = vec!["terminal", "new", "--"];
    argv.extend([exe.as_str(), "--exact", "--nocapture", LOGGER, &log_arg, &print_arg]);
    let t = id_of(&ok(inst, &argv));
    wait_for("the input logger", PATIENCE, || {
        let text = ok(inst, &["terminal", "read", &t])["text"].as_str().unwrap().to_owned();
        text.contains(READY).then_some(())
    });
    (t, log)
}

/// The logged chunks: arrival in ms since the logger started, and the bytes. A last line still being written
/// (no newline yet) is left for the next read.
fn chunks(log: &Path) -> Vec<(u64, Vec<u8>)> {
    let text = fs::read_to_string(log).unwrap();
    let complete = text.rfind('\n').map_or("", |end| &text[..end]);
    complete
        .lines()
        .map(|line| {
            let (ms, hex) = line.split_once(' ').unwrap();
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            (ms.parse().unwrap(), bytes)
        })
        .collect()
}

/// Everything logged, waiting until it holds `want` bytes.
fn received(log: &Path, want: usize) -> Vec<(u64, Vec<u8>)> {
    wait_for("the program's input", PATIENCE, || {
        let got = chunks(log);
        (got.iter().map(|(_, b)| b.len()).sum::<usize>() >= want).then_some(got)
    })
}

fn concat(chunks: &[(u64, Vec<u8>)]) -> Vec<u8> {
    chunks.iter().flat_map(|(_, b)| b.clone()).collect()
}

/// The arrival time of the chunk holding byte offset `at` of the stream.
fn arrival(chunks: &[(u64, Vec<u8>)], at: usize) -> u64 {
    let mut seen = 0;
    for (ms, bytes) in chunks {
        seen += bytes.len();
        if at < seen {
            return *ms;
        }
    }
    panic!("offset {at} was never received")
}

/// The running `zk-test-block` programs of this instance (not a shell whose command line names one).
fn blockers(inst: &Instance) -> usize {
    procs::scan(inst.base(), false)
        .iter()
        .filter(|p| {
            let program = p.cmdline.split_whitespace().next().unwrap_or_default();
            program.contains("zk-test-block") && procs::alive(p.pid, p.stat.start)
        })
        .count()
}

/// The test binary as a program (not a test): with a [`LOG_ARG`] argument it makes its terminal raw, prints the
/// [`PRINT_ARG`] preamble and [`READY`], then appends every input chunk to the log as `<ms> <hex>` for 60 s.
#[test]
fn input_logger() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |prefix: &str| args.iter().find_map(|a| a.strip_prefix(prefix).map(str::to_owned));
    let Some(log) = arg(LOG_ARG) else {
        // not-a-skip: the program a test starts in a terminal; nothing to do in a normal run
        return;
    };
    // `\r` must reach the log as `\r`, not translated by the line discipline.
    #[cfg(unix)]
    std::process::Command::new("stty").arg("-icrnl").status().unwrap();
    let mut term = Term::open().unwrap();
    let mut preamble = unescape(&arg(PRINT_ARG).unwrap_or_default()).unwrap();
    preamble.extend_from_slice(format!("\r\n{READY}\r\n").as_bytes());
    term.write(&preamble).unwrap();
    let mut out = fs::OpenOptions::new().append(true).open(log).unwrap();
    let start = Instant::now();
    let end = start + Duration::from_secs(60);
    while Instant::now() < end {
        let bytes = term.read(end).unwrap();
        if bytes.is_empty() {
            continue;
        }
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        writeln!(out, "{} {hex}", start.elapsed().as_millis()).unwrap();
        out.flush().unwrap();
        // Echoed after it is logged, for a test that waits for a text.
        term.write(&bytes).unwrap();
    }
}

#[test]
fn terminal_new_list_shapes() {
    // AC-CLI-21.
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let app_dir = inst.path("src").join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let project = ok(&inst, &["project", "add", &s(&app_dir), "--folder"]);
    let worktree = ok(
        &inst,
        &["worktree", "list", "--project", project["id"].as_str().unwrap()],
    )[0]
    .clone();
    let w = id_of(&worktree);

    let shell = ok(&inst, &["terminal", "new", "--worktree", &w]);
    assert!(shell["id"].as_str().unwrap().starts_with("t_"), "{shell}");
    assert_eq!(shell["kind"], "shell");
    assert_eq!(shell["running"], true);
    assert_eq!(shell["env"], "native");
    assert_eq!(shell["cwd"], s(&app_dir));
    assert_eq!(shell["focused"], false);
    assert!(
        shell["title"].is_string() && shell["persistence"].is_string(),
        "{shell}"
    );

    let emit = s(&inst.helper("zk-emit"));
    let cmd = ok(
        &inst,
        &[
            "terminal",
            "new",
            "--cwd",
            &s(&app_dir),
            "--title",
            "job",
            "--",
            &emit,
            "--text",
            "hi",
        ],
    );
    assert_eq!(cmd["kind"], "command");
    assert_eq!(cmd["title"], "job");

    let before = ok(&inst, &["terminal", "list"]);
    let missing = s(&inst.path("nonexistent"));
    err(
        &inst,
        &["terminal", "new", "--worktree", &w, "--", &missing],
        "spawn_failed",
    );
    err(
        &inst,
        &["terminal", "new", "--worktree", "w_unknown"],
        "worktree_not_found",
    );
    assert_eq!(
        ids(&ok(&inst, &["terminal", "list"])),
        ids(&before),
        "no tab for a failed start"
    );

    // No terminal outside a project (2026-12-14): a cwd outside every worktree is refused, in both verbs, and
    // leaves no tab.
    for args in [&["terminal", "new"][..], &["agent", "spawn", "claude"][..]] {
        let refused = err(&inst, args, "not_in_project");
        assert_eq!(refused["hint"], "zookeepr project add <path>");
    }
    err(
        &inst,
        &["terminal", "new", "--cwd", &s(&inst.path("nonexistent"))],
        "not_in_project",
    );
    assert_eq!(
        ids(&ok(&inst, &["terminal", "list"])),
        ids(&before),
        "no tab for a refused start"
    );

    // From a cwd inside the project, `--focus` with no app is a no-op.
    let at = |args: &[&str]| inst.cli().cwd(&app_dir).args(args.iter().copied()).run();
    let home = at(&["terminal", "new", "--focus"]).assert_ok().clone();
    assert_eq!(home["focused"], false);
    assert_eq!(home["cwd"], s(&app_dir));
    let all = ok(&inst, &["terminal", "list"]);
    assert_eq!(ids(&all), [id_of(&shell), id_of(&cmd), id_of(&home)]);
    assert_eq!(
        ids(&ok(&inst, &["terminal", "list", "--worktree", &w])),
        [id_of(&shell), id_of(&cmd), id_of(&home)]
    );
    let p = project["id"].as_str().unwrap();
    assert_eq!(
        ids(&ok(&inst, &["terminal", "list", "--project", p])),
        [id_of(&shell), id_of(&cmd), id_of(&home)]
    );
    let workspace = inst.workspace_json().unwrap();
    let tabs = &workspace["projects"][0]["worktrees"][0]["tab_order"];
    assert_eq!(tabs, &json!([id_of(&shell), id_of(&cmd), id_of(&home)]), "{workspace}");

    // Inside a managed terminal: a new terminal starts in the caller's worktree, `current` is the caller.
    let inside = |args: &[&str]| {
        inst.cli()
            .env("ZOOKEEPR_TERMINAL_ID", id_of(&shell))
            .args(args.iter().copied())
            .run()
    };
    assert_eq!(inside(&["terminal", "new"]).assert_ok()["cwd"], s(&app_dir));
    assert_eq!(
        inside(&["terminal", "read", "current"]).assert_ok()["terminal"],
        id_of(&shell).as_str()
    );
    err(&inst, &["terminal", "read", "current"], "terminal_not_found");

    // With an app attached, `--focus` asks it to show the new tab.
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok("app.view", json!({"visible": true, "focused": true}));
    let focused = ok(&inst, &["terminal", "new", "--worktree", &w, "--focus"]);
    assert_eq!(focused["focused"], true);
    let t = id_of(&focused);
    app.until("focus_requested", |app| {
        app.events.iter().any(|e| {
            matches!(&e.body, EventBody::FocusRequested(f) if f.terminal.as_ref().map(ToString::to_string) == Some(t.clone()))
        })
    });
}

/// AC-CLI-51: a tab takes the name and the place an agent gives it, its own as `current`.
#[test]
fn a_tab_is_renamed_and_moved() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dir = inst.path("src").join("app");
    fs::create_dir_all(&dir).unwrap();
    ok(&inst, &["project", "add", &s(&dir), "--folder"]);
    let new = |title: &str| id_of(&ok(&inst, &["terminal", "new", "--cwd", &s(&dir), "--title", title]));
    let (a, b, c) = (new("a"), new("b"), new("c"));
    let list = || ok(&inst, &["terminal", "list"]);
    ok(&inst, &["terminal", "move", &c, "0"]);
    assert_eq!(ids(&list()), [&c, &a, &b].map(String::as_str));
    ok(&inst, &["terminal", "rename", &c, "tests"]);
    assert_eq!(list()[0]["title"], "tests");
    inst.cli()
        .env("ZOOKEEPR_TERMINAL_ID", &a)
        .args(["terminal", "rename", "current", "mine"])
        .run()
        .assert_ok();
    assert_eq!(list()[1]["title"], "mine");
    // Without a name the tab has the program's title again.
    ok(&inst, &["terminal", "rename", &c, ""]);
    assert_ne!(list()[0]["title"], "tests");
    err(&inst, &["terminal", "move", "t_nope", "0"], "terminal_not_found");
}

/// AC-CLI-65: a pin is the tab's, not its program's: it is told in the list, survives a new core with the program running and
/// one without, comes back with a closed tab and goes when it is taken away.
#[test]
fn a_pin_stays_with_its_tab() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dir = inst.path("src").join("app");
    fs::create_dir_all(&dir).unwrap();
    ok(&inst, &["project", "add", &s(&dir), "--folder"]);
    let new = |title: &str| id_of(&ok(&inst, &["terminal", "new", "--cwd", &s(&dir), "--title", title]));
    let (a, b) = (new("a"), new("b"));
    let pinned = || -> Vec<String> {
        let list = ok(&inst, &["terminal", "list"]);
        let rows = list.as_array().unwrap().iter().filter(|t| t["pinned"] == true);
        rows.map(id_of).collect()
    };
    assert!(pinned().is_empty());
    inst.cli()
        .env("ZOOKEEPR_TERMINAL_ID", &b)
        .args(["terminal", "pin", "current"])
        .run()
        .assert_ok();
    assert_eq!(pinned(), [b.as_str()]);
    ok(&inst, &["core", "restart"]);
    assert_eq!(pinned(), [b.as_str()], "its program ran on");
    ok(&inst, &["core", "stop"]);
    inst.start_daemon_direct();
    assert_eq!(pinned(), [b.as_str()], "its program ended with the core");
    ok(&inst, &["terminal", "close", &b, "--force"]);
    let back = id_of(&ok(&inst, &["terminal", "reopen", &b]));
    assert_eq!(pinned(), [back.as_str()], "closed and opened again");
    ok(&inst, &["terminal", "unpin", &back]);
    assert!(pinned().is_empty());
    ok(&inst, &["terminal", "pin", &a]);
    assert_eq!(pinned(), [a.as_str()]);
    err(&inst, &["terminal", "pin", "t_nope"], "terminal_not_found");
}

#[test]
fn send_bracketed_paste_then_enter() {
    // AC-CLI-22.
    let inst = instance(Instance::builder());
    let paste = b"\x1b[200~hello\x1b[201~";
    for (print, typed) in [(BRACKETED, paste.as_slice()), ("", b"hello".as_slice())] {
        let (t, log) = logger(&inst, print);
        // The program sees the Enter at least 50 ms after the text, on every send (AC-CLI-22): each send waits for
        // its own bytes before the next, so the gaps are independent.
        let mut gaps = Vec::new();
        for round in 1..=3 {
            let sent = ok(&inst, &["terminal", "send", &t, "hello"]);
            assert_eq!(sent, json!({"sent": typed.len() + 1}));
            let want = round * (typed.len() + 1);
            let got = received(&log, want);
            let all = concat(&got);
            assert_eq!(&all[want - typed.len() - 1..], [typed, b"\r"].concat(), "{got:?}");
            gaps.push(arrival(&got, want - 1) - arrival(&got, want - 2));
        }
        assert!(
            gaps.iter().all(|&gap| gap >= 50),
            "Enter after the text on every send: {gaps:?} ms"
        );
    }

    let (quiet, log) = logger(&inst, "");
    assert_eq!(
        ok(&inst, &["terminal", "send", &quiet, "hello", "--no-enter"]),
        json!({"sent": 5})
    );
    received(&log, 5);
    // No Enter follows `--no-enter`; the wait is the longest the suite sleeps.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(concat(&chunks(&log)), b"hello", "no Enter with --no-enter");
}

#[test]
fn concurrent_sends_never_interleave() {
    // AC-CLI-22: each send is one ordered input, text then its Enter: two sends at once never give
    // `text text Enter Enter`.
    let inst = instance(Instance::builder());
    let (t, log) = logger(&inst, "");
    let words = ["aaaa", "bbbb", "cccc", "dddd"];
    std::thread::scope(|scope| {
        for word in words {
            let (inst, t) = (&inst, &t);
            scope.spawn(move || {
                assert_eq!(ok(inst, &["terminal", "send", t, word]), json!({"sent": 5}));
            });
        }
    });
    let got = concat(&received(&log, words.len() * 5));
    let mut lines: Vec<&[u8]> = got.chunks(5).collect();
    assert!(lines.iter().all(|line| line.ends_with(b"\r")), "{got:?}");
    lines.sort_unstable();
    let mut want: Vec<Vec<u8>> = words.iter().map(|w| format!("{w}\r").into_bytes()).collect();
    want.sort_unstable();
    assert_eq!(lines, want.iter().map(Vec::as_slice).collect::<Vec<_>>(), "{got:?}");
}

#[test]
fn an_input_never_lands_between_a_send_and_its_enter() {
    // AC-CLI-22, D46: every input of a terminal goes through one ordered writer. A `--no-enter` send that arrives
    // while another send's Enter is still due is written after that Enter, never between the text and the Enter
    // (which would submit both).
    let inst = instance(Instance::builder());
    let (t, log) = logger(&inst, "");
    let mut first = RawConn::connect(inst.socket()).unwrap();
    let mut second = RawConn::connect(inst.socket()).unwrap();
    std::thread::scope(|scope| {
        let sending = scope.spawn(|| {
            first
                .call("terminal.send", json!({"id": t, "text": "aaaa", "enter": true}))
                .unwrap()
        });
        // The text reached the program: its Enter is due 100 ms later.
        received(&log, 4);
        let typed = second
            .call("terminal.send", json!({"id": t, "text": "bbbb", "enter": false}))
            .unwrap();
        assert!(matches!(typed, Reply::Ok(_)), "{typed:?}");
        let sent = sending.join().unwrap();
        assert!(matches!(sent, Reply::Ok(_)), "{sent:?}");
    });
    let got = received(&log, 9);
    assert_eq!(concat(&got), b"aaaa\rbbbb", "{got:?}");
}

#[test]
fn send_refusals_all_or_nothing() {
    // AC-CLI-23 (the `agent send` / `not_an_agent` part lands with the agent verbs, M3.C3).
    let inst = instance(Instance::builder());
    let (blocked, log) = logger(&inst, "\\e]7501;state=blocked\\e\\\\");
    let refused = err(&inst, &["terminal", "send", &blocked, "yes"], "target_blocked");
    assert!(refused["hint"].as_str().unwrap().contains("only the user"));
    std::thread::sleep(Duration::from_millis(100));
    assert!(chunks(&log).is_empty(), "zero bytes reach a blocked agent");
    ok(&inst, &["terminal", "send", &blocked, "yes", "--force"]);
    assert_eq!(concat(&received(&log, 4)), b"yes\r");

    let emit = s(&inst.helper("zk-emit"));
    let gone = id_of(&ok(&inst, &["terminal", "new", "--", &emit, "--text", "bye"]));
    wait_for("the program's exit", PATIENCE, || {
        let list = ok(&inst, &["terminal", "list"]);
        list.as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == gone.as_str() && t["running"] == false)
            .then_some(())
    });
    err(&inst, &["terminal", "send", &gone, "x"], "not_running");
    err(&inst, &["terminal", "send", "t_00000001", "x"], "terminal_not_found");

    // Over the 1 MiB input cap: refused whole by a raw client (the CLI never takes a 1 MiB argv).
    let (big, log) = logger(&inst, "");
    let mut app = TestApp::connect(&inst);
    let text = "a".repeat((1 << 20) + 1);
    match app.call("terminal.send", json!({"id": big, "text": text, "enter": false})) {
        Reply::Err(e) => assert_eq!(serde_json::to_value(e.code).unwrap(), "input_overflow"),
        other => panic!("{other:?}"),
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(chunks(&log).is_empty(), "never a partial paste");
}

#[test]
fn oversize_send_maps_to_input_overflow() {
    // AC-CLI-23, the CLI mapping: the daemon's `send.overflow` fault refuses the next send.
    let inst = instance(Instance::builder().bootstrap_env("ZOOKEEPR_TEST_FAULT", "send.overflow"));
    let (t, log) = logger(&inst, "");
    err(&inst, &["terminal", "send", &t, "small"], "input_overflow");
    std::thread::sleep(Duration::from_millis(100));
    assert!(chunks(&log).is_empty());
    assert_eq!(
        ok(&inst, &["terminal", "send", &t, "ok", "--no-enter"]),
        json!({"sent": 2})
    );
}

#[test]
fn read_defaults_and_never_resizes() {
    // AC-CLI-24 (`agent output` lands with the agent verbs, M3.C3).
    let inst = instance(Instance::builder());
    let emit = s(&inst.helper("zk-emit"));
    let t = id_of(&ok(&inst, &["terminal", "new", "--", &emit, "--lines", "3000"]));
    let first = wait_for("the last line", PATIENCE, || {
        let read = ok(&inst, &["terminal", "read", &t]);
        read["text"].as_str().unwrap().contains("3000").then_some(read)
    });
    for key in ["terminal", "cols", "rows", "alt_screen", "cursor", "text"] {
        assert!(first.get(key).is_some(), "{key}: {first}");
    }
    assert_eq!(first["terminal"], t.as_str());
    assert_eq!(first["alt_screen"], false);
    let lines = |v: &Value| -> Vec<String> {
        v["text"]
            .as_str()
            .unwrap()
            .lines()
            .map(|l| l.trim_end().to_owned())
            .collect()
    };
    let text = lines(&first);
    let numbered: Vec<&String> = text.iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(text.len(), 60, "{text:?}");
    assert_eq!(numbered.last().unwrap().as_str(), "3000");

    let mut app = TestApp::connect(&inst);
    let stream = app.attach(&t, 100, 30, false);
    app.until_painted(stream);
    let sizes = app.mirror(stream).sizes.len();
    let long = ok(&inst, &["terminal", "read", &t, "--lines", "2000"]);
    assert_eq!(lines(&long).len(), 2000);
    assert_eq!(
        (long["cols"].clone(), long["rows"].clone()),
        (first["cols"].clone(), first["rows"].clone())
    );
    app.drain_for(Duration::from_millis(100));
    assert_eq!(app.mirror(stream).sizes.len(), sizes, "a read never resizes");
    err(&inst, &["terminal", "read", "t_00000001"], "terminal_not_found");
}

#[test]
fn close_kills_tree_busy_without_force() {
    // AC-CLI-25.
    let inst = instance(Instance::builder());
    let block = s(&inst.helper("zk-test-block"));
    #[cfg(unix)]
    let argv = [
        "sh".to_owned(),
        "-c".to_owned(),
        "\"$0\" & exec \"$0\"".to_owned(),
        block,
    ];
    #[cfg(windows)]
    let argv = [
        s(&zookeepr_testkit::instance::pwsh()),
        "-NoProfile".to_owned(),
        "-Command".to_owned(),
        format!("Start-Process -NoNewWindow '{block}'; & '{block}'"),
    ];
    let mut args = vec!["terminal", "new", "--"];
    args.extend(argv.iter().map(String::as_str));
    let t = id_of(&ok(&inst, &args));
    let started = Instant::now();
    while blockers(&inst) != 2 {
        let screen = ok(&inst, &["terminal", "read", &t]);
        assert!(started.elapsed() < PATIENCE, "{} blockers: {screen}", blockers(&inst));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(ok(&inst, &["terminal", "close", &t]), json!({"closed": true}));
    wait_for("the process tree's end", PATIENCE, || {
        (blockers(&inst) == 0).then_some(())
    });
    assert!(!ids(&ok(&inst, &["terminal", "list"])).contains(&t));

    let (working, _) = logger(&inst, "\\e]7501;state=working\\e\\\\");
    err(&inst, &["terminal", "close", &working], "busy");
    let list = ok(&inst, &["terminal", "list"]);
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == working.as_str() && r["running"] == true)
    );
    assert_eq!(
        ok(&inst, &["terminal", "close", &working, "--force"]),
        json!({"closed": true})
    );
    assert!(!ids(&ok(&inst, &["terminal", "list"])).contains(&working));
}

/// Calls `test.clock` to move the virtual clock by `ms`.
fn advance(inst: &Instance, ms: u64) {
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let reply = conn.call("test.clock", json!({"advance_ms": ms})).unwrap();
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
}

/// How many lines of the core log hold `line`.
fn logged(inst: &Instance, line: &str) -> usize {
    inst.core_log().matches(line).count()
}

/// Runs `args` on a thread and returns once the core logged `line` once more, so the call waits there.
fn waiting(inst: &Instance, args: &[&str], line: &str) -> std::thread::JoinHandle<(i32, Value)> {
    let before = logged(inst, line);
    let cli = inst.cli().args(args.iter().copied());
    let call = std::thread::spawn(move || {
        let out = cli.run();
        (out.exit, out.envelope.unwrap_or_default())
    });
    wait_for(line, PATIENCE, || (logged(inst, line) > before).then_some(()));
    call
}

#[cfg(unix)]
const HELD: &str = "message held for the user's line";
const WATCHING: &str = "terminal wait watching";

/// An instance on the virtual clock whose core logs what waits.
fn waiting_instance() -> Instance {
    instance(
        Instance::builder()
            .virtual_clock()
            .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug"),
    )
}

/// `terminal send-key`: the keys as the terminal's modes encode them, refused into a blocked agent. Exact bytes
/// are a Unix terminal's: ConPTY rewrites input.
#[cfg(unix)]
#[test]
fn send_key_follows_the_terminals_modes_and_spares_a_blocked_agent() {
    let inst = instance(Instance::builder());
    let (plain, log) = logger(&inst, "");
    ok(&inst, &["terminal", "send-key", &plain, "up", "ctrl+l", "f5"]);
    assert_eq!(concat(&received(&log, 9)), b"\x1b[A\x0c\x1b[15~");
    // DECCKM, then the kitty protocol's own Esc.
    let (app, log) = logger(&inst, "\\e[?1h");
    ok(&inst, &["terminal", "send-key", &app, "up"]);
    assert_eq!(concat(&received(&log, 3)), b"\x1bOA");
    let (kitty, log) = logger(&inst, "\\e[>1u");
    ok(&inst, &["terminal", "send-key", &kitty, "esc"]);
    assert_eq!(concat(&received(&log, 5)), b"\x1b[27u");
    err(&inst, &["terminal", "send-key", &plain, "ctlr+c"], "bad_request");

    let (blocked, log) = logger(&inst, "\\e]7501;state=blocked\\e\\\\");
    err(&inst, &["terminal", "send-key", &blocked, "enter"], "target_blocked");
    std::thread::sleep(Duration::from_millis(100));
    assert!(chunks(&log).is_empty(), "zero bytes reach a blocked agent");
    ok(&inst, &["terminal", "send-key", &blocked, "y", "--force"]);
    assert_eq!(concat(&received(&log, 1)), b"y");
}

/// A message sent by command waits while the user has an unfinished line, and goes in after he sends it.
#[cfg(unix)]
#[test]
fn a_message_waits_for_the_users_line() {
    let inst = waiting_instance();
    let (t, log) = logger(&inst, "");
    let mut app = TestApp::connect(&inst);
    let stream = app.attach(&t, 100, 30, true);
    app.until_painted(stream);
    app.input(stream, b"half");
    received(&log, 4);

    let sending = waiting(&inst, &["terminal", "send", &t, "msg"], HELD);
    assert_eq!(concat(&chunks(&log)), b"half", "nothing is glued to his line");
    // Nothing says that this program took what Enter sent; he does, with a click. A command cannot say it.
    app.input(stream, b"\r");
    received(&log, 5);
    advance(&inst, 10_000);
    assert_eq!(concat(&chunks(&log)), b"half\r");
    let mut cli = RawConn::connect(inst.socket()).unwrap();
    let refused = cli.call("terminal.line_empty", json!({"id": t})).unwrap();
    assert!(
        matches!(&refused, Reply::Err(err) if err.code == zookeepr_proto::error::ErrorCode::BadRequest),
        "{refused:?}"
    );
    app.ok("terminal.line_empty", json!({"id": t}));
    let (code, out) = sending.join().unwrap();
    assert_eq!((code, &out["result"]), (0, &json!({"sent": 4})), "{out}");
    assert_eq!(concat(&received(&log, 9)), b"half\rmsg\r");

    // `--force`, a text without Enter and the app's own text wait for nothing.
    app.input(stream, b"x");
    received(&log, 10);
    ok(&inst, &["terminal", "send", &t, "a", "--no-enter"]);
    app.ok("terminal.send", json!({"id": t, "text": "b", "enter": false}));
    ok(&inst, &["terminal", "send", &t, "c", "--force"]);
    assert_eq!(concat(&received(&log, 14)), b"half\rmsg\rxabc\r");

    // He never sends it: the message fails after a minute, saying why, and is not delivered later.
    app.input(stream, b"y");
    received(&log, 15);
    let sending = waiting(&inst, &["terminal", "send", &t, "late"], HELD);
    advance(&inst, 60_000);
    let (code, out) = sending.join().unwrap();
    assert_eq!((code, out["error"]["code"].as_str()), (1, Some("busy")), "{out}");
    assert!(
        out["error"]["message"].as_str().unwrap().contains("unfinished line"),
        "{out}"
    );
    ok(&inst, &["terminal", "send", &t, "d", "--no-enter"]);
    assert_eq!(concat(&received(&log, 16)), b"half\rmsg\rxabc\ryd");
}

/// `terminal wait`: a program's end with its code, a text on the screen or printed later, a timeout.
#[test]
fn wait_for_a_programs_end_or_a_text() {
    let inst = waiting_instance();
    let emit = s(&inst.helper("zk-emit"));
    let t = id_of(&ok(&inst, &["terminal", "new", "--", &emit, "--text", "bye"]));
    let waited = ok(&inst, &["terminal", "wait", &t]);
    assert_eq!(
        (
            waited["reason"].as_str(),
            waited["exit_code"].as_i64(),
            waited["timed_out"].as_bool()
        ),
        (Some("exit"), Some(0), Some(false)),
        "{waited}"
    );

    let (t, _log) = logger(&inst, "");
    let waited = ok(&inst, &["terminal", "wait", &t, "--for", READY]);
    assert_eq!(waited["reason"], "text", "on the screen already: {waited}");

    let waiting_call = waiting(
        &inst,
        &["terminal", "wait", &t, "--for", "never", "--timeout", "7"],
        WATCHING,
    );
    advance(&inst, 7_000);
    let (code, out) = waiting_call.join().unwrap();
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["result"]["timed_out"], true, "{out}");
    assert!(out["result"].get("reason").is_none(), "{out}");

    // A text that arrives later: what the program is sent, it echoes back onto its screen.
    let waiting_call = waiting(&inst, &["terminal", "wait", &t, "--for", "marker-7"], WATCHING);
    ok(&inst, &["terminal", "send", &t, "marker-7"]);
    let (_, out) = waiting_call.join().unwrap();
    assert_eq!(out["result"]["reason"], "text", "{out}");

    err(&inst, &["terminal", "wait", "t_00000001"], "terminal_not_found");
}
