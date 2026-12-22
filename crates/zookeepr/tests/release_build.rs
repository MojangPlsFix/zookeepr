//! What a release build (no `test-hooks`) ignores, on the binary `just no-test-hooks` checks (AC-CORE-48,
//! AC-SEC-11). `just release-allowlist` names it in `ZOOKEEPR_TEST_RELEASE_BIN` and runs these; a plain test run,
//! which builds no release binary, leaves them out.
#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::fs_audit::{Allow, FsAudit};
use zookeepr_testkit::usage::{SENTINEL, claude_credentials, codex_credentials};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{DaemonHandle, Instance, PATIENCE, TestApp, procs, wait_for};

const BIN_VAR: &str = "ZOOKEEPR_TEST_RELEASE_BIN";

/// `inst` running the release binary as its installed `zookeepr`.
fn install_release(inst: &Instance) {
    let release = std::env::var_os(BIN_VAR).map(PathBuf::from);
    let release = release.unwrap_or_else(|| panic!("{BIN_VAR} is unset: run `just release-allowlist`"));
    let bytes = fs::read(&release).unwrap_or_else(|err| panic!("{}: {err}", release.display()));
    let hook = b"ZOOKEEPR_TEST_";
    assert!(
        !bytes.windows(hook.len()).any(|w| w == hook),
        "{} has test hooks: it is no release build",
        release.display()
    );
    fs::remove_file(inst.zookeepr()).expect("remove the test-hooks binary");
    fs::copy(&release, inst.zookeepr()).expect("install the release binary");
}

fn wall_ms() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    u64::try_from(since.expect("after 1970").as_millis()).expect("ms")
}

/// AC-CORE-48: the autostarted daemon gets the allowlist and nothing else, never opens `<h>/test/bootstrap.toml`,
/// keeps the real clock and the 60 s idle timeout.
#[test]
#[ignore = "needs a release binary: `just release-allowlist`"]
fn a_release_build_ignores_the_test_bootstrap_and_the_callers_variables() {
    // The bootstrap file asks for the virtual clock, starting far in the past.
    let inst = Instance::builder().virtual_clock().build();
    install_release(&inst);
    assert!(
        fs::read_to_string(inst.path("test/bootstrap.toml"))
            .expect("bootstrap.toml")
            .contains("ZOOKEEPR_TEST_CLOCK = \"virtual\"")
    );
    let audit = FsAudit::install(&inst);

    let bogus = inst.path("bogus-bin");
    let path = format!("{}:/usr/bin:/bin", bogus.display());
    let before = wall_ms();
    let autostart = inst
        .command(inst.zookeepr())
        .env("PATH", &path)
        .env("ZOOKEEPR_TEST_CLOCK", "virtual")
        .env("ZOOKEEPR_TEST_CANARY", "zk-canary")
        .env("ZK_CALLER_ONLY", "zk-canary")
        .args(["project", "list"])
        .output()
        .expect("run the CLI");
    assert!(autostart.status.success(), "{autostart:?}");
    let daemon = inst.daemon();

    let cmdline = fs::read(format!("/proc/{}/cmdline", daemon.pid)).expect("cmdline");
    assert!(
        cmdline.ends_with(b"\0core\0serve\0"),
        "{}",
        String::from_utf8_lossy(&cmdline)
    );
    let environ = fs::read(format!("/proc/{}/environ", daemon.pid)).expect("environ");
    let environ = String::from_utf8_lossy(&environ);
    let allowed = [
        "ZOOKEEPR_HOME",
        "ZOOKEEPR_STATE_DIR",
        "ZOOKEEPR_SOCKET",
        "ZOOKEEPR_ENV",
        "HOME",
        "USER",
        "SHELL",
        "XDG_RUNTIME_DIR",
        "LANG",
    ];
    for entry in environ.split('\0').filter(|e| !e.is_empty()) {
        let (key, value) = entry.split_once('=').expect("KEY=value");
        assert!(allowed.contains(&key), "the daemon got {entry}");
        assert!(!value.contains("bogus-bin"), "the daemon got {entry}");
    }

    let status = daemon.core_status();
    let started = status["started_ms"].as_u64().expect("started_ms");
    assert!(
        (before - 1_000..=wall_ms() + 1_000).contains(&started),
        "not the real clock: started_ms {started}"
    );
    let mut raw = RawConn::connect(inst.socket()).expect("connect");
    let reply = raw.call("test.clock", json!({"advance_ms": 0})).expect("reply");
    assert!(
        matches!(&reply, Reply::Err(err) if err.code == ErrorCode::BadRequest),
        "{reply:?}"
    );
    drop(raw);

    // Idle from here on: the last counted client has left.
    let idle = Instant::now();
    while idle.elapsed() < Duration::from_secs(55) {
        assert!(daemon.is_alive(), "idle exit after {:?}", idle.elapsed());
        std::thread::sleep(Duration::from_millis(100));
    }
    wait_for("the idle exit at 60 s", Duration::from_secs(20), || {
        (!procs::alive(daemon.pid, daemon.start_time)).then_some(())
    });
    audit.assert_clean(&[inst.path("test/bootstrap.toml")], &Allow::default());
}

/// A proxy that accepts every `CONNECT`, keeps each connection's bytes and hangs up after the TLS hello: nothing
/// ever leaves the machine.
struct Proxy {
    url: String,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Proxy {
    fn start() -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the proxy");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &log);
            }
        });
        Proxy { url, seen }
    }

    /// The first request line of every connection so far.
    fn requests(&self) -> Vec<String> {
        let seen = self.seen.lock().expect("proxy log");
        seen.iter()
            .map(|bytes| {
                String::from_utf8_lossy(bytes)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }
}

fn serve(mut stream: TcpStream, log: &Mutex<Vec<Vec<u8>>>) {
    stream.set_read_timeout(Some(PATIENCE)).expect("read timeout");
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => bytes.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    if bytes.starts_with(b"CONNECT ")
        && stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").is_ok()
        && let Ok(n) = stream.read(&mut buf)
    {
        bytes.extend_from_slice(&buf[..n]);
    }
    log.lock().expect("proxy log").push(bytes);
}

/// Every `ZOOKEEPR_*` name the product's sources and the hook list know.
fn known_variables() -> BTreeSet<String> {
    let workspace = zookeepr_testkit::workspace_target();
    let workspace = workspace.parent().expect("the workspace");
    let mut files = vec![workspace.join("ci/test-hook-names.txt")];
    let mut dirs: Vec<PathBuf> = ["crates/zookeepr/src", "crates/zookeepr-proto/src"]
        .iter()
        .map(|d| workspace.join(d))
        .collect();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("sources").flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }
    }
    let mut names = BTreeSet::new();
    for file in files {
        let text = fs::read_to_string(&file).expect("read a source");
        for (at, _) in text.match_indices("ZOOKEEPR_") {
            let name: String = text[at..]
                .chars()
                .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                .collect();
            if !name.ends_with('_') {
                names.insert(name);
            }
        }
    }
    names
}

/// `[usage]` keys (show_remaining, claude enabled/poll/statusline, codex enabled, copilot enabled) and the
/// providers that then send a credential.
const SWITCHES: [([bool; 6], &[&str]); 4] = [
    (
        [false, true, true, true, true, true],
        &["api.anthropic.com", "chatgpt.com"],
    ),
    (
        [true, true, true, false, true, false],
        &["api.anthropic.com", "chatgpt.com"],
    ),
    ([false, true, false, true, true, true], &["chatgpt.com"]),
    ([true, false, true, true, false, true], &[]),
];

/// AC-SEC-11: whatever `config.toml` and the `ZOOKEEPR_*` environment say, a credential request is a `CONNECT` to
/// port 443 of one of the two provider hosts.
#[test]
#[ignore = "needs a release binary: `just release-allowlist`"]
fn a_release_build_sends_credentials_only_to_the_two_provider_hosts() {
    const EVIL: &str = "https://zk-redirect.invalid:8443/steal";
    let variables = known_variables();
    for name in ["ZOOKEEPR_HOME", "ZOOKEEPR_LOG", "ZOOKEEPR_TEST_HTTP_TIMEOUT_MS"] {
        assert!(variables.contains(name), "the scan missed {name}: {variables:?}");
    }
    for (keys, hosts) in SWITCHES {
        let proxy = Proxy::start();
        let inst = Instance::builder().build();
        install_release(&inst);
        claude_credentials(&inst);
        codex_credentials(&inst, "acc-1");
        let [show_remaining, claude, poll, statusline, codex, copilot] = keys;
        let config = &inst.layout().config;
        fs::create_dir_all(config).expect("config dir");
        fs::write(
            config.join("config.toml"),
            format!(
                "[usage]\nshow_remaining = {show_remaining}\nbase_url = \"{EVIL}\"\n\
                 [usage.claude]\nenabled = {claude}\npoll = {poll}\nstatusline = {statusline}\nurl = \"{EVIL}\"\n\
                 [usage.codex]\nenabled = {codex}\nurl = \"{EVIL}\"\n\
                 [usage.copilot]\nenabled = {copilot}\nurl = \"{EVIL}\"\n"
            ),
        )
        .expect("config.toml");

        // Every variable hostile, but for the two that make this an isolated instance that may call out.
        let mut env: Vec<(&str, &str)> = variables
            .iter()
            .filter(|name| !["ZOOKEEPR_HOME", "ZOOKEEPR_SOCKET", "ZOOKEEPR_STATE_DIR"].contains(&name.as_str()))
            .map(|name| (name.as_str(), EVIL))
            .collect();
        env.extend([("ZOOKEEPR_ALLOW_NETWORK", "1"), ("HTTPS_PROXY", &proxy.url)]);
        let _daemon = DaemonHandle::start_direct_with(&inst, &env);
        let mut app = TestApp::connect(&inst);
        // The app pushes these `config.toml` keys; extra keys are what a redirect setting would look like.
        app.ok(
            "core.settings",
            json!({"usage": {
                "show_remaining": show_remaining, "base_url": EVIL,
                "claude": {"enabled": claude, "poll": poll, "statusline": statusline, "url": EVIL},
                "codex": {"enabled": codex, "url": EVIL},
                "copilot": {"enabled": copilot, "url": EVIL}
            }, "base_url": EVIL}),
        );
        let (_, reply) = app.call_op("usage.refresh", json!({}));
        assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");

        let expected: BTreeSet<String> = hosts.iter().map(|h| format!("CONNECT {h}:443 HTTP/1.1")).collect();
        wait_for("the proxy saw the requests", PATIENCE, || {
            (proxy.requests().len() >= expected.len()).then_some(())
        });
        assert_eq!(
            proxy.requests().into_iter().collect::<BTreeSet<_>>(),
            expected,
            "switches {keys:?}"
        );
        for bytes in proxy.seen.lock().expect("proxy log").iter() {
            let text = String::from_utf8_lossy(bytes);
            assert!(
                !text.to_ascii_lowercase().contains("authorization") && !text.contains(SENTINEL),
                "a credential in cleartext: {text}"
            );
        }
        stop(&inst);
    }
}

fn stop(inst: &Instance) {
    inst.cli().args(["core", "stop"]).run().assert_ok();
}
