//! The icon and colour of a worktree and a tab through the CLI, against real daemons: what keeps them, what takes them
//! away, and that `workspace.json`, which the release before reads, has nothing of them.
#![cfg(feature = "test-hooks")]

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, TestApp};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// An instance with the repository `app` and its worktree `fix`.
fn repository() -> Instance {
    // On Windows the instance's `PATH` has no git of its own.
    let inst = Instance::builder().git_shim().build();
    inst.start_daemon_direct();
    let dir = inst.path("src/app");
    std::fs::create_dir_all(&dir).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["commit", "-q", "--allow-empty", "-m", "one"],
    ] {
        let mut git = inst.command("git");
        git.current_dir(&dir)
            .args(["-c", "user.name=zk", "-c", "user.email=zk@example.invalid"]);
        assert!(git.args(args).status().expect("git runs").success(), "git {args:?}");
    }
    ok(&inst, &["project", "add", &dir.to_string_lossy()]);
    ok(&inst, &["worktree", "create", "fix", "--project", "app"]);
    inst
}

fn style(row: &Value) -> (Value, Value) {
    (row["icon"].clone(), row["color"].clone())
}

fn worktree(inst: &Instance, branch: &str) -> Value {
    let list = ok(inst, &["worktree", "list"]);
    let found = list.as_array().unwrap().iter().find(|w| w["branch"] == branch);
    found.unwrap_or_else(|| panic!("{branch}: {list}")).clone()
}

fn tab(inst: &Instance, id: &str) -> Value {
    let list = ok(inst, &["terminal", "list"]);
    let found = list.as_array().unwrap().iter().find(|t| t["id"] == id);
    found.unwrap_or_else(|| panic!("{id}: {list}")).clone()
}

/// AC-PROJ-43: a worktree keeps its icon and colour over a new core, and they go with it.
#[test]
fn a_worktree_keeps_its_icon_until_it_goes() {
    let inst = repository();
    let teal_rocket = (json!({"nf": "md-rocket"}), json!("teal"));
    let given = ok(
        &inst,
        &[
            "worktree",
            "rename",
            "app/fix",
            "--icon",
            "md-rocket",
            "--color",
            "teal",
        ],
    );
    assert_eq!((style(&given), &given["name"]), (teal_rocket.clone(), &json!("fix")));
    ok(&inst, &["core", "stop"]);
    let stored = std::fs::read_to_string(inst.state().join("workspace.json")).unwrap();
    assert!(!stored.contains("rocket") && !stored.contains("teal"), "{stored}");
    inst.start_daemon_direct();
    assert_eq!(style(&worktree(&inst, "fix")), teal_rocket);
    assert_eq!(style(&worktree(&inst, "main")), (Value::Null, Value::Null));

    ok(&inst, &["worktree", "remove", "app/fix", "--force", "--delete-branch"]);
    ok(&inst, &["worktree", "create", "fix", "--project", "app"]);
    let anew = worktree(&inst, "fix");
    assert_eq!(
        style(&anew),
        (Value::Null, Value::Null),
        "another worktree at its place"
    );
}

/// AC-CLI-68: a tab keeps its icon and colour with its program running on and without, closed and opened again, and in another
/// worktree; a name alone leaves them, `none` clears each, and a wrong one changes nothing at all.
#[test]
fn a_tab_keeps_its_icon_wherever_it_goes() {
    let inst = repository();
    let id_of = |row: &Value| row["id"].as_str().unwrap().to_owned();
    let id = id_of(&ok(&inst, &["terminal", "new", "--worktree", "app/fix"]));
    let own_title = tab(&inst, &id)["title"].clone();
    let clay_owl = (json!({"nf": "md-owl"}), json!("clay"));
    ok(
        &inst,
        &["terminal", "rename", &id, "--icon", "md-owl", "--color", "clay"],
    );
    assert_eq!(
        (style(&tab(&inst, &id)), &tab(&inst, &id)["title"]),
        (clay_owl.clone(), &own_title)
    );
    ok(&inst, &["terminal", "rename", &id, "logs"]);
    assert_eq!(style(&tab(&inst, &id)), clay_owl);
    ok(&inst, &["terminal", "move", &id, "--worktree", "app/main"]);
    ok(&inst, &["core", "restart"]);
    assert_eq!(style(&tab(&inst, &id)), clay_owl, "its program ran on");
    ok(&inst, &["core", "stop"]);
    inst.start_daemon_direct();
    assert_eq!(style(&tab(&inst, &id)), clay_owl, "its program ended with the core");
    ok(&inst, &["terminal", "close", &id, "--force"]);
    assert_eq!(style(&ok(&inst, &["terminal", "closed"])[0]), clay_owl);
    ok(&inst, &["core", "stop"]);
    inst.start_daemon_direct();
    let back = id_of(&ok(&inst, &["terminal", "reopen", &id]));
    assert_eq!(style(&tab(&inst, &back)), clay_owl, "closed and opened again");

    let wrong = ["terminal", "rename", &back, "other", "--color", "pink"];
    inst.cli().args(wrong).run().assert_err("invalid_name");
    assert_eq!(
        (style(&tab(&inst, &back)), &tab(&inst, &back)["title"]),
        (clay_owl, &json!("logs"))
    );
    ok(&inst, &["terminal", "rename", &back, "--color", "none"]);
    assert_eq!(style(&tab(&inst, &back)), (json!({"nf": "md-owl"}), Value::Null));
    ok(&inst, &["terminal", "rename", &back, "--icon", "none"]);
    assert_eq!(style(&tab(&inst, &back)), (Value::Null, Value::Null));
}

/// AC-TABS-49: a terminal started with a look keeps it over a new core, closed and opened again, until the user gives it
/// another; a picture that is not there keeps no program from its start.
#[test]
fn a_tab_keeps_the_look_it_was_started_with() {
    let inst = repository();
    let mut app = TestApp::connect(&inst);
    let argv = if cfg!(windows) {
        json!(["cmd", "/c", "more"])
    } else {
        json!(["cat"])
    };
    let cwd = inst.path("src/app").to_string_lossy().into_owned();
    let started = json!({"argv": argv, "cwd": cwd, "icon": "md-rocket", "color": "teal"});
    let made = app.ok("terminal.new", started);
    let teal_rocket = (json!({"nf": "md-rocket"}), json!("teal"));
    assert_eq!(style(&made), teal_rocket);
    let gone = inst.path("gone.png").to_string_lossy().into_owned();
    let bare = app.ok(
        "terminal.new",
        json!({"argv": argv, "cwd": cwd, "icon": gone, "color": "clay"}),
    );
    assert_eq!(style(&bare), (Value::Null, json!("clay")));
    drop(app);

    let id = made["id"].as_str().unwrap().to_owned();
    ok(&inst, &["core", "restart"]);
    assert_eq!(style(&tab(&inst, &id)), teal_rocket, "its program ran on");
    ok(&inst, &["core", "stop"]);
    inst.start_daemon_direct();
    assert_eq!(style(&tab(&inst, &id)), teal_rocket, "its program ended with the core");
    ok(&inst, &["terminal", "close", &id, "--force"]);
    let back = ok(&inst, &["terminal", "reopen", &id])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(style(&tab(&inst, &back)), teal_rocket, "closed and opened again");
    ok(&inst, &["terminal", "rename", &back, "--icon", "md-owl"]);
    assert_eq!(style(&tab(&inst, &back)), (json!({"nf": "md-owl"}), json!("teal")));
}
