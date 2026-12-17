//! The Claude statusline injection and reporter against a real daemon with the fake harnesses (M4.Q10, Q11,
//! INT-14; AC-USE-01, -02, -04, -06, -07): the `--settings` argv of a spawn, a chained user statusline, user
//! files left alone, and a reporter post that reaches `usage.claude_statusline` and becomes `usage.changed`.
//! Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::msg::EventBody;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const TERMINAL: &str = "t_00000001";
const LIMITS: &str = r#"{"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":4102444800},"seven_day":{"used_percentage":41.2}}}"#;

fn instance() -> Instance {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.start_daemon_direct();
    inst
}

/// `<h>/providers/claude`: the user-scoped Claude config of this isolated instance.
fn claude_dir(inst: &Instance) -> PathBuf {
    let dir = inst.path("providers/claude");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn(inst: &Instance, cwd: &Path) -> Vec<String> {
    let r = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd"])
        .arg(cwd.to_string_lossy())
        .run()
        .assert_ok()
        .clone();
    let t = r["terminal"]["id"].as_str().unwrap().to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str() && l["mode"] != "help")
    });
    serde_json::from_value(launch["argv"].clone()).unwrap()
}

/// The daemon's own executable: the path a statusline command must name.
fn daemon_exe(inst: &Instance) -> String {
    let exe = inst.daemon().exe().expect("the daemon's executable");
    fs::canonicalize(exe).unwrap().to_string_lossy().into_owned()
}

fn settings_arg(argv: &[String]) -> &str {
    let at = argv
        .iter()
        .position(|a| a == "--settings")
        .expect("--settings in the argv");
    &argv[at + 1]
}

fn project(inst: &Instance) -> PathBuf {
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    dir
}

#[test]
fn spawn_passes_settings_argv() {
    let inst = instance();
    let cwd = project(&inst);
    let argv = spawn(&inst, &cwd);
    assert_eq!(argv[0], "--session-id");
    assert_eq!(
        settings_arg(&argv),
        format!(
            r#"{{"statusLine":{{"type":"command","command":"{} usage report-claude"}}}}"#,
            daemon_exe(&inst)
        )
    );
    assert!(!argv.iter().any(|a| a.contains("--chain")));
}

#[test]
fn spawn_chains_the_user_statusline() {
    let inst = instance();
    fs::write(
        claude_dir(&inst).join("settings.json"),
        r#"{"statusLine":{"type":"command","command":"echo \"ü $HOME\""}}"#,
    )
    .unwrap();
    let cwd = project(&inst);
    let argv = spawn(&inst, &cwd);
    let setting: Value = serde_json::from_str(settings_arg(&argv)).unwrap();
    let command = setting["statusLine"]["command"].as_str().unwrap();
    let chain = command.split_once(" --chain ").expect("a chained command").1;
    assert_eq!(chain, "ZWNobyAiw7wgJEhPTUUi");
}

#[test]
fn repo_statusline_is_not_injected() {
    let inst = instance();
    let cwd = project(&inst);
    fs::create_dir_all(cwd.join(".claude")).unwrap();
    fs::write(
        cwd.join(".claude/settings.local.json"),
        r#"{"statusLine":{"type":"command","command":"repo"}}"#,
    )
    .unwrap();
    let argv = spawn(&inst, &cwd);
    assert!(!argv.iter().any(|a| a == "--settings"), "{argv:?}");
}

fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let md = fs::metadata(&path).unwrap();
                out.push((path.clone(), fs::read(&path).unwrap(), md.modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn injection_never_touches_user_settings() {
    let inst = instance();
    let user = claude_dir(&inst);
    fs::write(
        user.join("settings.json"),
        r#"{"statusLine":{"type":"command","command":"x"}}"#,
    )
    .unwrap();
    let cwd = project(&inst);
    fs::create_dir_all(cwd.join(".claude")).unwrap();
    fs::write(cwd.join(".claude/settings.json"), r#"{"model":"opus"}"#).unwrap();
    let before = (snapshot(&user), snapshot(&cwd.join(".claude")));
    spawn(&inst, &cwd);
    spawn(&inst, &cwd);
    assert_eq!((snapshot(&user), snapshot(&cwd.join(".claude"))), before);
}

/// `zookeepr usage report-claude` with `stdin`, as a statusline in terminal [`TERMINAL`]; returns its stdout.
fn report(inst: &Instance, args: &[&str], stdin: &[u8]) -> Vec<u8> {
    let mut cmd: Command = inst.command(inst.zookeepr());
    cmd.args(["usage", "report-claude"])
        .args(args)
        .env("ZOOKEEPR_TERMINAL_ID", TERMINAL)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn claude_changed(app: &TestApp) -> bool {
    app.events.iter().any(|e| {
        matches!(&e.body, EventBody::UsageChanged { readings, .. }
            if readings.to_string().contains("ClaudeStatusline") || readings.to_string().contains("claude_statusline"))
    })
}

#[test]
fn reporter_posts_and_daemon_emits_changed() {
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let out = report(&inst, &[], LIMITS.as_bytes());
    assert!(out.is_empty());
    app.until("usage.changed for the statusline post", claude_changed);
    let shown = app.ok("usage.show", json!({}));
    assert!(shown.to_string().contains("five_hour"), "{shown}");
}

#[test]
fn chain_output_is_the_users_byte_for_byte() {
    let inst = instance();
    let coded = "cHJpbnRmICdteS1saW5lXG4nOyB3YyAtYw=="; // printf 'my-line\n'; wc -c
    let out = report(&inst, &["--chain", coded], LIMITS.as_bytes());
    assert_eq!(out, format!("my-line\n{}\n", LIMITS.len()).into_bytes());
    // Input without rate limits sends nothing and the chain still runs.
    let out = report(&inst, &["--chain", coded], b"{}");
    assert_eq!(out, b"my-line\n2\n");
}

#[test]
fn reporter_throttle_stamp_in_instance_layout() {
    let inst = instance();
    let stamp = inst.home().layout().reporter_stamp(TERMINAL);
    assert!(!stamp.exists());
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    report(&inst, &[], LIMITS.as_bytes());
    app.until("the first post", claude_changed);
    assert!(stamp.starts_with(inst.path("")), "{}", stamp.display());
    let seen = app.events.len();
    // A different reading inside the 15 s window is held back; a stamp aged 15 s lets the next one through.
    let next = LIMITS.replace("41.2", "55.0");
    report(&inst, &[], next.as_bytes());
    app.drain_for(Duration::from_millis(100));
    assert_eq!(app.events.len(), seen);
    let old = std::time::SystemTime::now() - Duration::from_secs(16);
    fs::File::options()
        .write(true)
        .open(&stamp)
        .unwrap()
        .set_modified(old)
        .unwrap();
    report(&inst, &[], next.as_bytes());
    app.until("the unthrottled post", |app| app.events.len() > seen);
}

#[test]
fn reporter_edge_inputs_and_no_daemon_are_silent() {
    let inst = Instance::builder().build();
    let big = format!(
        r#"{{"rate_limits":{{"five_hour":{{"used_percentage":1}}}},"pad":"{}"}}"#,
        "a".repeat(1 << 20)
    );
    for input in [&b""[..], b"not json", b"{}", big.as_bytes(), LIMITS.as_bytes()] {
        assert!(report(&inst, &[], input).is_empty());
    }
    for lock in ["core.lock", "spawn.lock"] {
        assert!(!inst.state().join(lock).exists(), "{lock}");
    }
    assert!(!inst.socket().exists());
}
