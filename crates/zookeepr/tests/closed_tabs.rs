//! A closed tab opened again, against real daemons: the note of a closed tab outlives the core, a shell comes back in
//! its folder, an agent with its conversation, and a tab whose folder is gone does not come back. Helpers come from
//! `just e2e-build`. So do the tabs of a project whose removal is undone.
#![cfg(feature = "test-hooks")]

mod git_fixture;

use std::path::Path;

use serde_json::{Value, json};
use zookeepr_proto::msg::EventBody;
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

/// AC-PROJ-42: the app hears who took it off the list; its tabs are among the closed ones, open again once it is back, and
/// `terminal reopen` alone passes them by.
#[test]
fn the_tabs_of_a_removed_project_are_told() {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let (gone, stays) = (inst.path("src/shop"), inst.path("src/stays"));
    inst.add_folder(&gone);
    inst.add_folder(&stays);
    let new_in = |dir: &Path| id(&ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()]));
    let mine = new_in(&stays);
    ok(&inst, &["terminal", "close", &mine]);
    let (one, two) = (new_in(&gone), new_in(&gone));
    let listed = ok(&inst, &["project", "list"]);
    let project = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "shop")
        .map(id)
        .unwrap();
    let remove = ["project", "remove", project.as_str()];
    inst.cli()
        .env("ZOOKEEPR_TERMINAL_ID", &one)
        .args(remove)
        .run()
        .assert_ok();
    let told = |app: &TestApp| {
        let mut events = app.events.iter();
        events.find_map(|event| match &event.body {
            EventBody::TakenOff(taken) => Some(serde_json::to_value(taken).unwrap()),
            _ => None,
        })
    };
    app.until("the removal", |app| told(app).is_some());
    let want = json!({"id": project, "what": "project", "name": "shop", "tabs": 2, "by": one});
    assert_eq!(told(&app), Some(want));

    let closed = ok(&inst, &["terminal", "closed"]);
    let off = |tab: &Value| (id(tab), tab["off_list"] == true);
    let rows: Vec<_> = closed.as_array().unwrap().iter().map(off).collect();
    assert_eq!(rows, [(two.clone(), true), (one.clone(), true), (mine, false)]);
    let refused = inst.cli().args(["terminal", "reopen", &one]).run();
    let why = refused.assert_err("worktree_not_found").to_string();
    assert!(why.contains("not in the list"), "{why}");
    // Without a name it is the last one that has a place.
    let back = ok(&inst, &["terminal", "reopen"]);
    assert_eq!(back["cwd"].as_str().map(Path::new), Some(stays.as_path()));

    // Added again they open one by one, each once.
    inst.add_folder(&gone);
    ok(&inst, &["terminal", "reopen", &one]);
    assert_eq!(closed_ids(&inst), [two]);
}

/// AC-PROJ-42: every tab of it is opened again, however few closed ones are kept, and the user's other closed tabs stay; its
/// comments are on its changes again.
#[test]
fn an_undone_removal_brings_back_all_tabs_and_the_comments() {
    let inst = Instance::builder().git_shim().build();
    inst.start_daemon_direct();
    let mut app = TestApp::connect_answering(&inst);
    app.subscribe();
    app.ok("core.settings", json!({"closed": {"tabs": 2}}));
    let repo = git_fixture::Repo::new(&inst.path("t").join("a"));
    let cwd = git_fixture::s(&repo.root);
    let project = id(&ok(&inst, &["project", "add", &cwd]));
    std::fs::write(repo.root.join("f.txt"), "2\nalpha\nbeta\n").unwrap();
    let comment = ["changes", "note", "f.txt:1", "why two"];
    inst.cli().cwd(&repo.root).args(comment).run().assert_ok();
    let comments = || inst.cli().cwd(&repo.root).args(["changes", "notes"]).run().assert_ok()["notes"].clone();
    let before = comments();
    let other = inst.path("src/other");
    inst.add_folder(&other);
    let mine = id(&ok(&inst, &["terminal", "new", "--cwd", other.to_str().unwrap()]));
    ok(&inst, &["terminal", "close", &mine]);
    for name in ["one", "two", "three", "four"] {
        let tab = id(&ok(&inst, &["terminal", "new", "--cwd", &cwd]));
        ok(&inst, &["terminal", "rename", &tab, name]);
    }
    ok(&inst, &["project", "remove", &project]);
    app.events.clear();
    app.ok("project.undo_remove", json!({"id": project}));
    let back = ok(&inst, &["terminal", "list"]);
    let titles: Vec<&str> = back
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["one", "two", "three", "four"]);
    assert_eq!(closed_ids(&inst), [mine]);
    assert_eq!(before.as_array().unwrap().len(), 1);
    assert_eq!(comments(), before);
    app.until("the app told of the comments", |app| {
        let told =
            |event: &zookeepr_proto::msg::Event| matches!(event.body, zookeepr_proto::msg::EventBody::Notes { .. });
        app.events.iter().any(told)
    });
}

/// AC-RESUME-51: alpha 7 kept no word of the options of an agent whose tab was closed. It is opened with none, and says so; one
/// closed by this build that had none says nothing.
#[test]
fn a_tab_that_alpha_7_closed_says_that_its_options_are_not_known() {
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"agent.zkfake\"\n");
    inst.fake().script("agent.zkfake", "print ready\nwait ctl\n");
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let args = [
        "agent",
        "spawn",
        "claude",
        "--cwd",
        &dir.to_string_lossy(),
        "--prompt",
        "hello",
    ];
    let of_alpha_7 = id(&ok(&inst, &args)["terminal"]);
    let ours = id(&ok(&inst, &args)["terminal"]);
    for t in [&of_alpha_7, &ours] {
        wait_for("the agent", PATIENCE, || {
            let read = ok(&inst, &["terminal", "read", t]);
            read["text"].as_str()?.contains("ready").then_some(())
        });
        ok(&inst, &["terminal", "close", t, "--force"]);
    }
    ok(&inst, &["core", "stop"]);
    let file = inst.state().join("tabs.json");
    let mut tabs: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let notes = tabs["closed"].as_array_mut().unwrap();
    let note = notes
        .iter_mut()
        .find(|note| note["terminal"]["id"] == of_alpha_7.as_str());
    note.unwrap()["terminal"]["argv"] = json!([]);
    std::fs::write(&file, tabs.to_string()).unwrap();
    inst.start_daemon_direct();
    for (t, says) in [(&of_alpha_7, true), (&ours, false)] {
        let opened = id(&ok(&inst, &["terminal", "reopen", t]));
        let text = wait_for("the agent back", PATIENCE, || {
            let read = ok(&inst, &["terminal", "read", &opened]);
            let text = read["text"].as_str()?.replace('\n', " ");
            text.contains("ready").then_some(text)
        });
        assert_eq!(text.contains("could not read which ones"), says, "{text}");
    }
}
