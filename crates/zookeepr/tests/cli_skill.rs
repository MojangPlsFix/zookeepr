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
    let verbs: [(&str, &[&str]); 9] = [
        ("project", &["add", "list", "remove", "rename"]),
        ("worktree", &["list", "current", "create", "rename", "move", "remove"]),
        ("group", &["create", "rename", "remove"]),
        ("terminal", &["new", "list", "send", "read", "close"]),
        ("agent", &["spawn", "list", "send", "output", "wait", "resume"]),
        ("notify", &[]),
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
        "connect",
        "keepalive",
        "report-claude",
        "env list",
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
