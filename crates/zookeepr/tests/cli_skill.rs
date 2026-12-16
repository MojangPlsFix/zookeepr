//! `zookeepr skill install|remove [--target claude|agents]` against a real daemon in a temp `ZOOKEEPR_HOME`
//! (M3.A14; D44, D47): AC-SKILL-17.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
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
