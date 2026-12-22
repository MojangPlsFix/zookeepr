//! One daemon life with three sentinels and one search over every file under `<h>`: the provider token (AC-USE-22,
//! AC-USE-23), the content of a terminal's screen (AC-PERSIST-18, AC-VT-28) and a secret in the daemon's environment
//! (AC-SHELL-22). An instance's `TMPDIR` is `<h>/tmp`, so the search covers the files they create there.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::usage::{
    CLAUDE_URL, CODEX_URL, SENTINEL, claude_200, claude_credentials, codex_200, codex_credentials, http_calls,
    http_requests, http_script,
};
use zookeepr_testkit::{DaemonHandle, Instance, PATIENCE, TestApp, wait_for};

const SECRET_KEY: &str = "ZOOKEEPR_TEST_SECRET_SENTINEL";
/// `core.log` rotates when a record would take it past this.
const LOG_MAX: u64 = 5 * 1024 * 1024;

/// Every regular file under `root` by its path relative to it, unread; the directories `skip` names are left out.
fn files(root: &Path, skip: &[&str]) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .expect("under root")
                .to_string_lossy()
                .into_owned();
            let kind = entry.file_type().expect("file type");
            if kind.is_dir() && !skip.contains(&rel.as_str()) {
                dirs.push(path);
            } else if kind.is_file() {
                out.insert(rel, path);
            }
        }
    }
    out
}

/// A byte string that may only be in the files whose relative path starts with one of `allowed`.
struct Needle {
    what: &'static str,
    bytes: Vec<u8>,
    allowed: &'static [&'static str],
}

/// Searches every file under `<h>` but the executables (the install and versioned copies) for every needle;
/// returns the relative paths it read.
#[track_caller]
fn assert_absent(inst: &Instance, needles: &[Needle], when: &str) -> Vec<String> {
    let mut read = Vec::new();
    for (rel, path) in files(inst.root(), &[]) {
        let Ok(bytes) = fs::read(&path) else { continue };
        if bytes.starts_with(b"\x7fELF") {
            continue;
        }
        for needle in needles {
            if needle.allowed.iter().any(|prefix| rel.starts_with(prefix)) {
                continue;
            }
            let first = needle.bytes[0];
            let found = bytes
                .iter()
                .enumerate()
                .any(|(i, b)| *b == first && bytes[i..].starts_with(&needle.bytes));
            assert!(!found, "{when}: {} is in {rel}", needle.what);
        }
        read.push(rel);
    }
    read
}

#[track_caller]
fn assert_read(read: &[String], wanted: &[&str]) {
    for file in wanted {
        assert!(read.iter().any(|r| r == file), "the search never saw {file}: {read:?}");
    }
}

/// Bytes and mtime: what "the same credential file" means (AC-USE-23).
fn facts(path: &Path) -> (Vec<u8>, SystemTime) {
    let meta = fs::metadata(path).expect("credential file");
    (fs::read(path).expect("read"), meta.modified().expect("mtime"))
}

/// Length and mtime of every file of the instance outside `<h>/state` and `<h>/run`. `test/` holds the fixture
/// transport's request log and `artifacts/` the testkit's transcripts.
fn outside_state_and_run(inst: &Instance) -> BTreeMap<String, (u64, SystemTime)> {
    files(inst.root(), &["state", "run", "test", "artifacts"])
        .into_iter()
        .map(|(rel, path)| {
            let meta = fs::metadata(&path).expect("stat");
            (rel, (meta.len(), meta.modified().expect("mtime")))
        })
        .collect()
}

fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn new_shell(inst: &Instance) -> String {
    ok(inst, &["terminal", "new"])["id"]
        .as_str()
        .expect("terminal id")
        .to_owned()
}

fn text(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "read", t, "--lines", "2000"])["text"]
        .as_str()
        .expect("text")
        .to_owned()
}

/// Types `line` into shell `t` and waits for a screen line that is exactly `want`.
#[track_caller]
fn type_and_wait(inst: &Instance, t: &str, line: &str, want: &str) {
    ok(inst, &["terminal", "send", t, line]);
    wait_for(&format!("{want} in {t}"), PATIENCE, || {
        text(inst, t).lines().any(|l| l.trim() == want).then_some(())
    });
}

#[test]
fn no_sentinel_reaches_a_file_or_a_reply() {
    let inst = Instance::builder()
        .home_name("h")
        .virtual_clock()
        .fake_harnesses(&["claude", "codex"])
        .bootstrap_env("ZOOKEEPR_LOG", "trace")
        .build();
    let unique = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after 1970")
            .as_nanos()
    );
    let secret = format!("zk-secret-{unique}");
    let screen = format!("ZK-SENTINEL-{unique}");
    // Outside `<h>`.
    let sentinel_file = inst.base().join("sentinel.txt");
    fs::write(&sentinel_file, format!("{screen}\n").repeat(20_000)).expect("sentinel file");
    let cat = format!("cat '{}'; echo done-$((6*7))", sentinel_file.display());

    let claude_file = claude_credentials(&inst);
    let codex_file = codex_credentials(&inst, "acc-1");
    let auth: Value = serde_json::from_slice(&facts(&codex_file).0).expect("auth.json");
    let codex_token = |key: &str| auth["tokens"][key].as_str().expect("token").to_owned();
    // Every error answer carries the token back, and `echo` answers 200 with the request's own headers.
    let hostile = |status: u16| json!({"status": status, "body": format!("Authorization: Bearer {SENTINEL}")});
    let answers = |first: Value| {
        let mut throttled = hostile(429);
        throttled["retry_after"] = json!("60");
        json!([first, throttled, hostile(500), {"echo": true}, hostile(401), hostile(403)])
    };
    http_script(
        &inst,
        &json!({"claude": answers(claude_200(42.0, 18.0)), "codex": answers(codex_200(10.0, 5.0))}),
    );

    let token = |what, bytes: &str| Needle {
        what,
        bytes: bytes.as_bytes().to_vec(),
        // The fixtures that are meant to hold it.
        allowed: &["providers/", "test/http.json", "test/http-requests.jsonl"],
    };
    let needles = [
        token("the access token", SENTINEL),
        token("Codex's access token", &codex_token("access_token")),
        token("Codex's id token", &codex_token("id_token")),
        token("`Bearer `", "Bearer "),
        Needle {
            what: "the screen sentinel",
            bytes: screen.clone().into_bytes(),
            // The testkit's own transcripts of the wire and of CLI calls, where `terminal read` answers belong.
            allowed: &["artifacts/wire-", "artifacts/cli.jsonl"],
        },
        Needle {
            what: "the secret of the daemon's environment",
            bytes: secret.clone().into_bytes(),
            allowed: &[],
        },
    ];

    // The first daemon alone carries the secret, in its environment and in no file.
    let mut first = DaemonHandle::start_direct_with(&inst, &[(SECRET_KEY, &secret)]);
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    inst.project();

    // Usage: 200, 429, 500, an echo of the request headers, 401 and, on new credentials, 403.
    // The session hooks go into the providers' config dirs at the start, on a thread of their own: they are done first.
    wait_for("the session hooks", PATIENCE, || {
        inst.core_log().contains("session hooks synced").then_some(())
    });
    let untouched = outside_state_and_run(&inst);
    let mut credentials = [facts(&claude_file), facts(&codex_file)];
    for step in 0..6 {
        if step == 5 {
            assert_eq!(
                [facts(&claude_file), facts(&codex_file)],
                credentials,
                "zookeepr changed a credential file"
            );
            // The 401 holds both providers until their credential files change.
            claude_credentials(&inst);
            codex_credentials(&inst, "acc-1");
            credentials = [facts(&claude_file), facts(&codex_file)];
        }
        for (provider, url) in [("claude", CLAUDE_URL), ("codex", CODEX_URL)] {
            let (_, reply) = app.call_op("usage.refresh", json!({"provider": provider}));
            assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
            assert_eq!(http_calls(&inst, url), step + 1, "{provider} step {step}: {reply:?}");
        }
        inst.clock().advance(Duration::from_secs(61));
    }
    let snapshot = TestApp::connect_as(&inst, "cli").subscribe();
    assert!(snapshot["usage"].is_array(), "{snapshot}");

    // AC-USE-23.
    assert_eq!(
        [facts(&claude_file), facts(&codex_file)],
        credentials,
        "zookeepr changed a credential file"
    );
    let requests = http_requests(&inst);
    assert!(
        requests.iter().all(|r| r["url"] == CLAUDE_URL || r["url"] == CODEX_URL),
        "only the usage URLs: {requests:?}"
    );
    assert!(
        requests.iter().any(|r| r.to_string().contains(SENTINEL)),
        "the provider was sent the token"
    );
    assert_eq!(
        inst.fake().launches(),
        Vec::<Value>::new(),
        "a claude or codex process ran"
    );
    let mut after = outside_state_and_run(&inst);
    let mut before = untouched;
    for rewritten in [
        "providers/claude/.credentials.json",
        "providers/claude/.claude.json",
        "providers/codex/auth.json",
    ] {
        assert!(before.remove(rewritten).is_some() && after.remove(rewritten).is_some());
    }
    assert_eq!(after, before, "something was written outside <h>/state and <h>/run");

    // Screens and environment: three terminals, one of which shows the screen sentinel.
    let shell = new_shell(&inst);
    let second = new_shell(&inst);
    ok(&inst, &["terminal", "new", "--", "sleep", "600"]);
    // The terminals did get the secret: the daemon had something to persist.
    type_and_wait(
        &inst,
        &second,
        &format!("echo inherited=${{{SECRET_KEY}:+yes}}"),
        "inherited=yes",
    );
    // Temporary files of this daemon and its successors land under `<h>`, where they are searched.
    let in_tmp = format!(
        "test \"$TMPDIR\" = '{}' && echo tmp-$((6*7))",
        inst.path("tmp").display()
    );
    type_and_wait(&inst, &second, &in_tmp, "tmp-42");
    type_and_wait(&inst, &shell, &cat, "done-42");
    let stream = app.attach(&shell, 100, 30, true);
    app.until_painted(stream);
    assert!(app.mirror(stream).text().contains(&screen));
    app.ok("terminal.update", json!({"id": shell, "title": "zk-title"}));
    drop(app);

    // Rotate: the records up to here end up in `core.log.1`.
    let log = inst.layout().core_log();
    let size = fs::metadata(&log).expect("core.log").len();
    let filler = vec![b'.'; usize::try_from(LOG_MAX - 64 - size).expect("size")];
    fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .expect("open core.log")
        .write_all(&filler)
        .expect("fill core.log");

    ok(&inst, &["core", "restart"]);
    first.wait_exit(PATIENCE);
    // The holder keeps a live screen over a restart and a killed core ("PTY holder now", AC-CORE-55/56), so
    // "after resume" is a new program's screen (below); here the sentinel went through both handovers.
    assert!(text(&inst, &shell).contains(&screen));
    assert_absent(&inst, &needles, "after core restart");
    let mut restarted = inst.daemon();
    restarted.kill9();
    restarted.wait_exit(PATIENCE);
    assert!(text_after_autostart(&inst, &shell).contains(&screen));
    let read = assert_absent(&inst, &needles, "after restart and kill -9");
    assert_read(
        &read,
        &[
            "state/core.log",
            "state/core.log.1",
            "state/usage.json",
            "state/workspace.json",
            "state/workspace.json.bak",
        ],
    );
    assert!(
        read.iter().any(|f| f.starts_with("run/h-") && f.ends_with(".json")),
        "no holder record: {read:?}"
    );
    let old_log = fs::read_to_string(log.with_file_name("core.log.1")).expect("core.log.1");
    assert!(old_log.contains("DEBUG"), "core.log.1 holds no trace-level record");
    assert_eq!(
        inst.workspace_json().expect("workspace.json")["terminals"]
            .as_array()
            .expect("terminals")
            .iter()
            .filter(|t| t["title_user"] == "zk-title")
            .count(),
        1,
        "the title was persisted"
    );

    ok(&inst, &["core", "stop"]);
    assert_absent(&inst, &needles, "after core stop");
    // The autostarting caller holds the secret too: the launcher must not hand it on into a file.
    // Not through `Cli`, whose transcript would name the variable's value.
    let autostart = inst
        .command(inst.zookeepr())
        .env(SECRET_KEY, &secret)
        .args(["terminal", "list"])
        .output()
        .expect("run the CLI");
    assert!(autostart.status.success(), "{autostart:?}");
    let stopped = inst.cli().args(["terminal", "read", &shell, "--lines", "2000"]).run();
    assert!(!format!("{stopped:?}").contains(&screen), "{stopped:?}");
    assert_absent(&inst, &needles, "after core stop and an autostart");

    // A reboot-like loss: the core and its holder die, and the next start resumes the shell with an empty screen.
    let resumed = new_shell(&inst);
    type_and_wait(&inst, &resumed, &cat, "done-42");
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    wait_for("the resumed shell", PATIENCE, || {
        ok(&inst, &["terminal", "list"])
            .as_array()
            .expect("terminals")
            .iter()
            .any(|t| t["id"] == resumed.as_str() && t["running"] == true)
            .then_some(())
    });
    type_and_wait(&inst, &resumed, "echo fresh-$((6*7))", "fresh-42");
    assert!(!text(&inst, &resumed).contains(&screen));
    ok(&inst, &["core", "stop"]);
    let read = assert_absent(&inst, &needles, "at the end");
    assert!(
        read.iter().any(|f| f.starts_with("artifacts/wire-")),
        "no captured frames: {read:?}"
    );
}

/// `terminal read` as the call that autostarts the next core.
fn text_after_autostart(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "list"]);
    text(inst, t)
}
