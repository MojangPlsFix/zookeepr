//! `zookeepr skill install|remove [--target claude|agents]` against a real daemon in a temp `ZOOKEEPR_HOME`
//! (M3.A14; D44, D47): AC-SKILL-17; and the daemon-free `zookeepr skill` guide (M3.C4): AC-CLI-34, AC-CLI-35.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use zookeepr::skill::{GUIDE, stub};
use zookeepr_proto::error::ErrorCode;
use zookeepr_testkit::Instance;

fn file(inst: &Instance, target: &str) -> PathBuf {
    let roots = &inst.layout().skills;
    match target {
        "claude" => roots.claude.join("SKILL.md"),
        _ => roots.agents.join("SKILL.md"),
    }
}

/// The `{target, path, state}` rows the daemon of `inst` reports, all in `state`.
fn rows(inst: &Instance, targets: &[&str], state: &str) -> Value {
    let rows: Vec<Value> = targets
        .iter()
        .map(|&t| json!({"target": t, "path": file(inst, t).to_str().unwrap(), "state": state}))
        .collect();
    json!({ "targets": rows })
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[test]
fn skill_install_remove_verbs() {
    // AC-SKILL-17.
    let inst = Instance::builder().build();
    // Usage errors exit 2 before any connect: no daemon starts, no socket appears.
    for args in [
        &["skill", "install", "--target", "codex"][..],
        &["skill", "remove", "--target"],
    ] {
        let out = inst.cli().args(args.iter().copied()).run();
        assert_eq!(out.exit, 2, "{args:?}: {out:?}");
    }
    assert!(
        !inst.daemon_lock_held() && !inst.socket().exists(),
        "a usage error contacted the daemon"
    );

    // The caller's own environment: the daemon of its endpoint writes the instance roots.
    let both = ["claude", "agents"];
    let out = inst.cli().args(["skill", "install"]).run();
    assert_eq!(out.exit, 0, "{out:?}");
    assert_eq!(out.envelope.as_ref().unwrap()["ok"], true);
    assert_eq!(out.assert_ok(), &rows(&inst, &both, "installed"));
    assert!(file(&inst, "claude").is_file() && file(&inst, "agents").is_file());
    assert_eq!(ok(&inst, &["skill", "remove"]), rows(&inst, &both, "not_installed"));
    assert!(!file(&inst, "claude").exists() && !file(&inst, "agents").exists());

    for (target, other) in [("claude", "agents"), ("agents", "claude")] {
        let installed = ok(&inst, &["skill", "install", "--target", target]);
        assert_eq!(installed, rows(&inst, &[target], "installed"));
        assert!(
            file(&inst, target).is_file() && !file(&inst, other).exists(),
            "{target}"
        );
        let removed = ok(&inst, &["skill", "remove", "--target", target]);
        assert_eq!(removed, rows(&inst, &[target], "not_installed"));
        assert!(!file(&inst, target).exists(), "{target}");
    }

    // A modified target: both verbs exit 1 with `conflict` and leave it as is.
    let mine = file(&inst, "claude");
    fs::create_dir_all(mine.parent().unwrap()).unwrap();
    fs::write(&mine, "# my own skill\n").unwrap();
    for verb in ["install", "remove"] {
        for args in [&["skill", verb][..], &["skill", verb, "--target", "claude"]] {
            inst.cli().args(args.iter().copied()).run().assert_err("conflict");
        }
    }
    assert_eq!(fs::read_to_string(&mine).unwrap(), "# my own skill\n");
}

#[test]
fn skill_prints_text_without_daemon() {
    // AC-CLI-34: plain text from the binary; no socket, lock or daemon appears.
    let inst = Instance::builder().build();
    let out = inst.cli().arg("skill").run();
    assert_eq!(out.exit, 0, "{out:?}");
    assert!(out.envelope.is_none() && !out.stdout.starts_with('{'), "{out:?}");
    assert_eq!(out.stdout, GUIDE);
    assert!(out.stderr.is_empty(), "{out:?}");
    assert!(
        !inst.daemon_lock_held() && !inst.socket().exists(),
        "the guide contacted the daemon"
    );
}

/// The guide's lines that mention `noun`.
fn lines_of<'a>(noun: &str) -> Vec<&'a str> {
    GUIDE.lines().filter(|l| l.contains(noun)).collect()
}

#[test]
fn guide_covers_verbs_codes_and_rules() {
    // AC-CLI-35.
    let verbs: [(&str, &[&str]); 15] = [
        ("files", &["list", "find", "open"]),
        (
            "changes",
            &[
                "list",
                "show",
                "bases",
                "stage",
                "unstage",
                "open",
                "comment ",
                "comments",
                "comment-done",
                "comment-edit",
                "comment-remove",
            ],
        ),
        ("project", &["add", "list", "remove", "rename", "move"]),
        ("worktree", &["list", "current", "create", "rename", "move", "remove"]),
        ("group", &["create", "rename", "remove"]),
        ("terminal", &["new", "list", "send", "read", "rename", "move", "close"]),
        (
            "agent",
            &["spawn", "list", "send", "output", "wait", "resume", "update"],
        ),
        (
            "env",
            &[
                "list",
                "add",
                "edit",
                "remove",
                "connect",
                "disconnect",
                "show",
                "hide",
                "move",
            ],
        ),
        ("config", &["list", "get", "set", "reset"]),
        ("update", &["check"]),
        ("notify", &[]),
        ("errors", &["--json"]),
        ("skill", &["install", "remove"]),
        ("core", &["status", "stop", "restart"]),
        ("status", &[]),
    ];
    for (noun, verbs) in verbs {
        let command = format!("zookeepr {noun}");
        let lines = lines_of(&command);
        assert!(!lines.is_empty(), "no command line for {noun}");
        for verb in verbs {
            assert!(
                lines.iter().any(|l| l.contains(verb)),
                "the guide does not name `{noun} {verb}`"
            );
        }
    }
    for code in ErrorCode::ALL {
        let code = serde_json::to_value(code).unwrap();
        let code = code.as_str().unwrap();
        assert!(GUIDE.contains(code), "the guide does not name the error code {code}");
    }
    for needle in [
        "sandbox_denied",
        "escalated permissions",
        "`agent wait`",
        "sleep loop",
        "--focus",
        "permission prompt",
        "only what you created",
        "--prompt",
        "environment",
        "--until turn-end",
    ] {
        assert!(GUIDE.contains(needle), "the guide lacks `{needle}`");
    }
    // Internal verbs and withdrawn ones do not appear.
    for hidden in [
        "core serve",
        "core connect",
        "keepalive",
        "report-claude",
        "--env",
        "worktree prune",
        "agent clear",
        "--until idle",
    ] {
        assert!(!GUIDE.contains(hidden), "the guide mentions `{hidden}`");
    }
    // The stub installed in the agents' skill roots points here.
    assert!(stub().contains("Run `zookeepr skill`"));
    assert!(GUIDE.lines().count() >= 60, "{} lines", GUIDE.lines().count());
}

#[cfg(target_os = "linux")]
#[test]
fn skill_guide_is_identical_on_a_terminal() {
    // AC-CLI-34: the same bytes whether stdout is a pipe or a PTY (a PTY only turns `\n` into `\r\n`).
    use std::io::Read;
    use std::os::fd::OwnedFd;
    use std::process::Stdio;

    let inst = Instance::builder().build();
    let piped = inst.cli().arg("skill").run().stdout;
    let master = rustix::pty::openpt(rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY).unwrap();
    rustix::pty::grantpt(&master).unwrap();
    rustix::pty::unlockpt(&master).unwrap();
    let name = rustix::pty::ptsname(&master, Vec::new()).unwrap();
    let slave = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap();
    let mut master = fs::File::from(master);
    // Drain while the child writes: the guide is larger than the PTY buffer.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = master.read(&mut buf) {
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        out
    });
    let mut child = inst
        .home()
        .command(inst.home().zookeepr())
        .env_clear()
        .envs(inst.home().env().iter().cloned())
        .arg("skill")
        .stdin(Stdio::null())
        .stdout(Stdio::from(OwnedFd::from(slave)))
        .spawn()
        .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let text = String::from_utf8(reader.join().unwrap()).unwrap().replace("\r\n", "\n");
    assert_eq!(text, piped);
    assert_eq!(text, GUIDE);
}
