//! A closed tab opened again, against real daemons: the note of a closed tab outlives the core, a shell comes back in
//! its folder, an agent with its conversation, and a tab whose folder is gone does not come back. Helpers come from
//! `just e2e-build`. So do the tabs of a project whose removal is undone.
#![cfg(feature = "test-hooks")]

use std::path::Path;

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn id(answer: &Value) -> String {
    answer["id"].as_str().unwrap().to_owned()
}

fn closed_ids(inst: &Instance) -> Vec<String> {
    ok(inst, &["terminal", "closed"])
        .as_array()
        .unwrap()
        .iter()
        .map(id)
        .collect()
}

#[test]
fn a_closed_tab_is_opened_again_over_a_restart_of_the_core() {
    // AC-PERSIST-35
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"agent.zkfake\"\n");
    inst.fake()
        .script("agent.zkfake", "session hook\nprint ready\nwait ctl\n");
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let gone_dir = inst.path("src/gone");
    inst.add_folder(&gone_dir);

    let gone = id(&ok(&inst, &["terminal", "new", "--cwd", &gone_dir.to_string_lossy()]));
    let shell = id(&ok(&inst, &["terminal", "new", "--cwd", &cwd]));
    let agent = ok(&inst, &["agent", "spawn", "claude", "--cwd", &cwd]);
    let agent = id(&agent["terminal"]);
    let argv_of = |t: &str| {
        wait_for("the agent's launch", PATIENCE, || {
            let launches = inst.fake().launches();
            let launch = launches
                .into_iter()
                .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")?;
            Some(zookeepr_testkit::fake_harness::launch_argv(&launch))
        })
    };
    let session = |argv: &[String], flag: &str| {
        let at = argv.iter().position(|a| a == flag);
        at.and_then(|at| argv.get(at + 1)).cloned()
    };
    let started = session(&argv_of(&agent), "--session-id").expect("a session of zookeepr's");
    // The hook's report is what says there is a conversation to resume.
    wait_for("the agent's session", PATIENCE, || {
        let listed = ok(&inst, &["agent", "list"]);
        listed.to_string().contains(&started).then_some(())
    });
    for t in [&gone, &shell, &agent] {
        ok(&inst, &["terminal", "close", t, "--force"]);
    }
    std::fs::remove_dir_all(&gone_dir).unwrap();

    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    TestApp::connect(&inst);
    // The last closed first; the tab whose folder is gone is not offered.
    assert_eq!(closed_ids(&inst), [agent.clone(), shell.clone()]);

    let again = id(&ok(&inst, &["terminal", "reopen"]));
    assert_ne!(again, agent);
    let argv = argv_of(&again);
    assert_eq!(session(&argv, "--resume"), Some(started), "{argv:?}");

    let back = ok(&inst, &["terminal", "reopen", &shell]);
    // As paths: on Windows the core writes a folder with one kind of separator.
    let at = back["cwd"].as_str().map(Path::new);
    assert_eq!((at, back["running"].as_bool()), (Some(Path::new(&cwd)), Some(true)));
    assert_eq!(closed_ids(&inst), Vec::<String>::new());
}

/// AC-PROJ-42: a project is off the list with its tab, and the undo brings both back, the shell in the folder it was in.
#[test]
fn a_removed_project_comes_back_with_its_tabs() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let cwd = dir.to_string_lossy().into_owned();
    let tab = id(&ok(&inst, &["terminal", "new", "--cwd", &cwd]));
    let project = id(&ok(&inst, &["project", "list"])[0]);
    ok(&inst, &["project", "remove", &project]);
    assert_eq!(ok(&inst, &["project", "list"]), json!([]));
    app.ok("project.undo_remove", json!({"id": project}));
    assert_eq!(id(&ok(&inst, &["project", "list"])[0]), project);
    let back = ok(&inst, &["terminal", "list"]);
    let at = back[0]["cwd"].as_str().map(Path::new);
    assert_eq!(
        (at, back[0]["running"].as_bool()),
        (Some(Path::new(&cwd)), Some(true)),
        "{back}"
    );
    assert_ne!(back[0]["id"], tab.as_str(), "a tab of its own");
    assert_eq!(closed_ids(&inst), Vec::<String>::new());
}
