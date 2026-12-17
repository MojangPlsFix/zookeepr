//! The skill stub against a real daemon in a temp `ZOOKEEPR_HOME` (M3.A14; D47, D52): nothing is written without
//! an explicit install (AC-SKILL-11), the stub's content (AC-SKILL-03), the four states (AC-SKILL-12), install,
//! update and remove (AC-SKILL-13…15), modified files left alone (AC-SKILL-16), the wire shape (AC-SKILL-20), an
//! unwritable root (AC-SKILL-21) and untouched repositories (AC-SKILL-08). The daemon's `git` is the testkit's
//! `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr::skill::{MARKER, seal, stub};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

/// A stub an earlier build shipped.
const EARLIER: &str = "---\nname: zookeepr\ndescription: an earlier stub\n---\n<!-- zookeepr:managed v1 -->\nold\n";

fn instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim())
}

/// [`instance`] with a fake `claude` for `worktree create --agent claude`.
fn agent_instance() -> Instance {
    git_fixture::serve(Instance::builder().git_shim().fake_harnesses(&["claude"]))
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

#[track_caller]
fn call(app: &mut TestApp, m: &str, p: Value) -> Result<Value, Value> {
    match app.call(m, p) {
        Reply::Ok(v) => Ok(v),
        Reply::Err(e) => Err(serde_json::to_value(e).unwrap()),
        other => panic!("{m}: {other:?}"),
    }
}

/// `skill.*` → `[(target, state)]`, checking each row's `path`.
#[track_caller]
fn states(inst: &Instance, result: &Value) -> Vec<(String, String)> {
    let rows = result["targets"].as_array().expect("targets");
    rows.iter()
        .map(|row| {
            let target = row["target"].as_str().unwrap().to_owned();
            assert_eq!(row["path"], s(&file(inst, &target)), "{row}");
            (target, row["state"].as_str().unwrap().to_owned())
        })
        .collect()
}

fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter().map(|&(t, st)| (t.to_owned(), st.to_owned())).collect()
}

/// The instance's `SKILL.md` of `target`.
fn file(inst: &Instance, target: &str) -> PathBuf {
    let roots = &inst.layout().skills;
    match target {
        "claude" => roots.claude.join("SKILL.md"),
        "agents" => roots.agents.join("SKILL.md"),
        other => panic!("target {other}"),
    }
}

/// Puts `text` at `path` by temp file + rename, so a concurrent reader never sees this write half done.
fn plant(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let tmp = path.with_file_name("plant.part");
    fs::write(&tmp, text).unwrap();
    fs::rename(&tmp, path).unwrap();
}

/// What identifies a file's version: its inode (Unix) and mtime.
fn ident(path: &Path) -> (u64, SystemTime) {
    let meta = fs::metadata(path).unwrap();
    #[cfg(unix)]
    let ino = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(windows)]
    let ino = 0;
    (ino, meta.modified().unwrap())
}

/// Every path under `dir` (relative) outside git's own `.git`, sorted; empty when `dir` is absent.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name() == ".git" {
                continue;
            }
            out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            if path.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Stops the daemon and starts a new one.
fn restart(inst: &Instance) {
    ok(inst, &["core", "stop"]);
    wait_for("the daemon to exit", PATIENCE, || {
        (!inst.daemon_lock_held()).then_some(())
    });
    ok(inst, &["status"]);
}

/// A folder of `<h>` with a fresh git repository (`<base>/src/app`) added as a project.
fn project(inst: &Instance) -> Repo {
    let repo = Repo::new(&inst.path("t"));
    ok(inst, &["project", "add", &s(&repo.root)]);
    repo
}

/// A status turn: OSC 7501 `working` then `done` from a program in `cwd`, read back from its terminal.
fn status_turn(inst: &Instance, app: &mut TestApp, cwd: &Path) {
    let emit = s(&inst.helper("zk-emit"));
    let text = "\\e]7501;state=working:app=claude\\x07\\e]7501;state=done\\x07zk-turn-ended";
    let id = app.terminal(&[&emit, "--text", text], Some(cwd));
    wait_for("the turn to be parsed", PATIENCE, || {
        app.read(&id, 5)["text"]
            .as_str()
            .is_some_and(|t| t.contains("zk-turn-ended"))
            .then_some(())
    });
}

#[test]
fn nothing_written_without_explicit_install() {
    // AC-SKILL-11.
    let inst = agent_instance();
    let skills = inst.path("skills");
    let repo = project(&inst);
    let created = ok(
        &inst,
        &["worktree", "create", "feat", "--project", "app", "--agent", "claude"],
    );
    assert!(created["agent_terminal"].is_string(), "{created}");
    let mut app = TestApp::connect(&inst);
    assert_eq!(app.ok("core.settings", json!({})), json!({}));
    let worktree = repo.root.parent().unwrap().join("app.worktrees").join("feat");
    status_turn(&inst, &mut app, &worktree);
    let guide = inst.cli().arg("skill").run();
    assert_eq!(guide.exit, 0, "{guide:?}");
    assert!(guide.stdout.starts_with("# zookeepr agent guide"), "{guide:?}");
    let status = app.ok("skill.status", json!({}));
    drop(app);
    restart(&inst);
    assert_eq!(tree(&skills), Vec::<String>::new(), "{}", skills.display());
    for harness in [".claude", ".agents"] {
        assert!(!inst.path("home").join(harness).join("skills").join("zookeepr").exists());
    }
    inst.assert_sentinels_untouched();
    let rows = pairs(&[("claude", "not_installed"), ("agents", "not_installed")]);
    assert_eq!(states(&inst, &status), rows);
    let mut app = TestApp::connect(&inst);
    assert_eq!(states(&inst, &app.ok("skill.status", json!({}))), rows);
    assert_eq!(tree(&skills), Vec::<String>::new());
}

#[test]
fn stub_content_contract() {
    // AC-SKILL-03.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    app.ok("skill.install", json!({"target":"claude"}));
    let text = fs::read_to_string(file(&inst, "claude")).unwrap();
    let front = text.strip_prefix("---\n").expect("YAML frontmatter");
    let (front, body) = front.split_once("\n---\n").expect("frontmatter end");
    assert!(front.lines().any(|l| l == "name: zookeepr"), "{front}");
    let description = front
        .lines()
        .find_map(|l| l.strip_prefix("description: "))
        .expect("description");
    for word in ["worktree", "terminal", "start", "check", "ZOOKEEPR_TERMINAL_ID"] {
        assert!(description.contains(word), "description lacks {word}: {description}");
    }
    assert!(body.lines().any(|l| l == MARKER), "{body}");
    assert!(
        body.contains("If `ZOOKEEPR_TERMINAL_ID` is unset, you are not inside zookeepr"),
        "{body}"
    );
    assert!(body.contains("Run `zookeepr skill` once and follow"), "{body}");
    assert!(
        body.contains("`sandbox_denied`") && body.contains("escalated permissions"),
        "{body}"
    );
}

#[test]
fn wire_shape_and_bad_target() {
    // AC-SKILL-20.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    let both = pairs(&[("claude", "not_installed"), ("agents", "not_installed")]);
    assert_eq!(states(&inst, &app.ok("skill.status", json!({}))), both);
    let installed = pairs(&[("claude", "installed"), ("agents", "installed")]);
    assert_eq!(states(&inst, &app.ok("skill.install", json!({}))), installed);
    assert_eq!(states(&inst, &app.ok("skill.remove", json!({}))), both);
    for m in ["skill.install", "skill.remove"] {
        for target in [json!("codex"), json!("CLAUDE"), json!(null), json!(["claude"])] {
            if target.is_null() {
                assert!(
                    call(&mut app, m, json!({ "target": target })).is_ok(),
                    "{m}: null is both"
                );
                continue;
            }
            let err = call(&mut app, m, json!({ "target": target })).unwrap_err();
            assert_eq!(err["code"], "bad_request", "{m} {target}: {err}");
        }
    }
    // The instance roots (AC-SKILL-02), never the fake HOME.
    let h = inst.root();
    assert_eq!(
        file(&inst, "claude"),
        h.join("skills").join("claude").join("zookeepr").join("SKILL.md")
    );
    assert_eq!(
        file(&inst, "agents"),
        h.join("skills").join("agents").join("zookeepr").join("SKILL.md")
    );
}

#[test]
fn status_detects_four_states() {
    // AC-SKILL-12.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    let (claude, agents) = (file(&inst, "claude"), file(&inst, "agents"));
    let cases: [(&str, String, &str); 4] = [
        ("current", stub(), "installed"),
        ("earlier", seal(EARLIER), "update_available"),
        ("unmarked", "# my own skill\n".to_owned(), "modified"),
        ("edited", seal(EARLIER).replace("old", "mine"), "modified"),
    ];
    for (name, text, want) in &cases {
        plant(&claude, text);
        let _ = fs::remove_file(&agents);
        let before = ident(&claude);
        let rows = states(&inst, &app.ok("skill.status", json!({})));
        assert_eq!(rows, pairs(&[("claude", want), ("agents", "not_installed")]), "{name}");
        assert_eq!(ident(&claude), before, "{name}: status touched the file");
        assert_eq!(fs::read_to_string(&claude).unwrap(), *text, "{name}");
        assert!(!agents.exists(), "{name}: status created a file");
    }
    // Independent per target.
    plant(&agents, &stub());
    plant(&claude, &seal(EARLIER));
    let rows = states(&inst, &app.ok("skill.status", json!({})));
    assert_eq!(rows, pairs(&[("claude", "update_available"), ("agents", "installed")]));
}

#[test]
fn install_explicit_and_idempotent() {
    // AC-SKILL-13.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    let (claude, agents) = (file(&inst, "claude"), file(&inst, "agents"));
    let first = app.ok("skill.install", json!({"target":"claude"}));
    assert_eq!(states(&inst, &first), pairs(&[("claude", "installed")]));
    assert!(claude.is_file() && !agents.exists());

    let first = app.ok("skill.install", json!({}));
    let installed = pairs(&[("claude", "installed"), ("agents", "installed")]);
    assert_eq!(states(&inst, &first), installed);
    let text = fs::read(&claude).unwrap();
    assert_eq!(text, fs::read(&agents).unwrap());
    assert!(String::from_utf8(text).unwrap().lines().any(|l| l == MARKER));
    for harness in [".claude", ".agents"] {
        assert!(!inst.path("home").join(harness).join("skills").exists());
    }
    let before = (ident(&claude), ident(&agents));
    assert_eq!(app.ok("skill.install", json!({})), first);
    assert_eq!(
        (ident(&claude), ident(&agents)),
        before,
        "a second install rewrote a file"
    );
    inst.assert_sentinels_untouched();
}

#[test]
fn update_atomic_and_idempotent() {
    // AC-SKILL-14.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    let claude = file(&inst, "claude");
    let dir = claude.parent().unwrap().to_owned();
    let earlier = seal(EARLIER);
    let current = stub();
    plant(&claude, &earlier);

    let stop = Arc::new(AtomicBool::new(false));
    let reader = {
        let (stop, path, earlier, current) = (Arc::clone(&stop), claude.clone(), earlier.clone(), current.clone());
        std::thread::spawn(move || {
            let mut reads = 0u32;
            while !stop.load(Ordering::Relaxed) {
                // The name always resolves to a whole file: a missing file fails the test on every platform. A
                // read the other process's rename briefly refuses (Windows) is not a missing file.
                let text = match fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(err) if cfg!(windows) && err.kind() != std::io::ErrorKind::NotFound => continue,
                    Err(err) => panic!("{} unreadable during an update: {err}", path.display()),
                };
                assert!(
                    text == earlier || text == current,
                    "a reader saw {} bytes: {text:?}",
                    text.len()
                );
                reads += 1;
            }
            reads
        })
    };
    for round in 0..100 {
        let rows = states(&inst, &app.ok("skill.install", json!({"target":"claude"})));
        assert_eq!(rows, pairs(&[("claude", "installed")]), "round {round}");
        plant(&claude, &earlier);
    }
    stop.store(true, Ordering::Relaxed);
    assert!(reader.join().expect("the reader saw a partial file") > 0);

    app.ok("skill.install", json!({"target":"claude"}));
    assert_eq!(fs::read_to_string(&claude).unwrap(), current);
    let before = ident(&claude);
    let again = app.ok("skill.install", json!({"target":"claude"}));
    assert_eq!(states(&inst, &again), pairs(&[("claude", "installed")]));
    assert_eq!(ident(&claude), before, "an installed target was rewritten");
    assert_eq!(tree(&dir), vec!["SKILL.md".to_owned()], "a temp file remains");
}

#[test]
fn remove_idempotent_marker_managed_only() {
    // AC-SKILL-15.
    let inst = instance();
    let mut app = TestApp::connect(&inst);
    let skills = inst.path("skills");
    let (claude, agents) = (file(&inst, "claude"), file(&inst, "agents"));
    // Install then Remove restores the original tree, here with a user file beside the agents stub.
    // The harnesses' `skills/` dirs exist (an install creates them when missing; a remove never deletes them, as
    // they may be the user's).
    fs::create_dir_all(claude.parent().unwrap().parent().unwrap()).unwrap();
    let neighbour = agents.parent().unwrap().join("notes.txt");
    plant(&neighbour, "mine\n");
    let original = tree(&skills);
    app.ok("skill.install", json!({}));
    let gone = pairs(&[("claude", "not_installed"), ("agents", "not_installed")]);
    assert_eq!(states(&inst, &app.ok("skill.remove", json!({}))), gone);
    assert_eq!(tree(&skills), original);
    assert_eq!(fs::read_to_string(&neighbour).unwrap(), "mine\n");
    fs::remove_file(&neighbour).unwrap();
    fs::remove_dir(neighbour.parent().unwrap()).unwrap();

    // An earlier stub is managed too; the zookeepr/ dir goes once empty; removing one target leaves the other.
    plant(&claude, &seal(EARLIER));
    plant(&agents, &stub());
    let before = ident(&agents);
    let rows = states(&inst, &app.ok("skill.remove", json!({"target":"claude"})));
    assert_eq!(rows, pairs(&[("claude", "not_installed")]));
    assert!(!claude.parent().unwrap().exists());
    assert_eq!(ident(&agents), before);
    let tree_now = tree(&skills);
    let again = app.ok("skill.remove", json!({"target":"claude"}));
    assert_eq!(states(&inst, &again), pairs(&[("claude", "not_installed")]));
    assert_eq!(tree(&skills), tree_now, "a second remove changed something");
    let rows = states(&inst, &app.ok("skill.remove", json!({"target":"agents"})));
    assert_eq!(rows, pairs(&[("agents", "not_installed")]));
    assert!(!agents.exists());
}

#[test]
fn modified_file_never_overwritten() {
    // AC-SKILL-16.
    let inst = instance();
    let (claude, agents) = (file(&inst, "claude"), file(&inst, "agents"));
    for mine in ["# my own skill\n".to_owned(), seal(EARLIER).replace("old", "mine")] {
        plant(&claude, &mine);
        let _ = fs::remove_file(&agents);
        let before = ident(&claude);
        let mut app = TestApp::connect(&inst);
        let check = |app: &mut TestApp, agents_state: &str| {
            assert_eq!(fs::read_to_string(&claude).unwrap(), mine);
            assert_eq!(ident(&claude), before);
            let rows = states(&inst, &app.ok("skill.status", json!({})));
            assert_eq!(rows, pairs(&[("claude", "modified"), ("agents", agents_state)]));
        };
        for m in ["skill.install", "skill.remove"] {
            for p in [json!({}), json!({"target":"claude"})] {
                let err = call(&mut app, m, p.clone()).unwrap_err();
                assert_eq!(err["code"], "conflict", "{m} {p}: {err}");
                assert!(err["message"].as_str().unwrap().contains(&s(&claude)), "{err}");
            }
        }
        // The other target was processed before the conflict: installed by `install {}`, removed by `remove {}`.
        check(&mut app, "not_installed");
        assert_eq!(
            call(&mut app, "skill.install", json!({})).unwrap_err()["code"],
            "conflict"
        );
        check(&mut app, "installed");
        drop(app);
        restart(&inst);
        let mut app = TestApp::connect(&inst);
        assert_eq!(app.ok("core.settings", json!({})), json!({}));
        check(&mut app, "installed");
        assert_eq!(
            call(&mut app, "skill.remove", json!({})).unwrap_err()["code"],
            "conflict"
        );
        check(&mut app, "not_installed");
    }
}

#[test]
fn unwritable_root_fails_only_that_target() {
    // AC-SKILL-21.
    let inst = instance();
    let blocked = inst.path("skills").join("claude");
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    // Unix: `chmod 500` (unless root ignores it); Windows: the root is a file, so nothing can be created in it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(&blocked).unwrap();
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o500)).unwrap();
        if fs::create_dir(blocked.join("probe")).is_ok() {
            eprintln!("running as root: chmod does not block writes; skipped");
            return;
        }
    }
    #[cfg(windows)]
    fs::write(&blocked, "not a directory\n").unwrap();

    let mut app = TestApp::connect(&inst);
    let err = call(&mut app, "skill.install", json!({})).unwrap_err();
    assert_eq!(err["code"], "internal", "{err}");
    assert_eq!(err["hint"], s(&file(&inst, "claude")), "{err}");
    assert_eq!(fs::read_to_string(file(&inst, "agents")).unwrap(), stub());
    let rows = states(&inst, &app.ok("skill.status", json!({})));
    assert_eq!(rows, pairs(&[("claude", "not_installed"), ("agents", "installed")]));
    ok(&inst, &["status"]);
    assert!(inst.daemon_lock_held());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn repos_never_touched() {
    // AC-SKILL-08.
    let inst = agent_instance();
    let repo = project(&inst);
    let porcelain = |dir: &Path| repo.git(dir, &["status", "--porcelain", "--ignored"]);
    let base = repo.root.parent().unwrap().to_owned();
    let main_before = porcelain(&repo.root);
    let created = ok(
        &inst,
        &["worktree", "create", "feat", "--project", "app", "--agent", "claude"],
    );
    assert!(created["agent_terminal"].is_string(), "{created}");
    let worktree = base.join("app.worktrees").join("feat");
    let wt_before = porcelain(&worktree);
    let before = tree(&base);
    let mut app = TestApp::connect(&inst);
    status_turn(&inst, &mut app, &worktree);
    drop(app);
    restart(&inst);
    let mut app = TestApp::connect(&inst);
    app.ok("skill.install", json!({}));
    app.ok("skill.remove", json!({}));
    assert_eq!(porcelain(&repo.root), main_before);
    assert_eq!(porcelain(&worktree), wt_before);
    assert_eq!(tree(&base), before);
    for path in tree(&base) {
        let name = path.rsplit('/').next().unwrap();
        assert!(
            ![".claude", ".agents", "AGENTS.md", "CLAUDE.md", "SKILL.md"].contains(&name),
            "{path} appeared under the project"
        );
    }
}
