//! `envs/*.json` over the in-memory filesystem of the `ui.json` tests: file names, capture and rebuild, the
//! ownership rule, and the debounced writer (AC-PERSIST-21 app part, AC-PERSIST-24; the PROJ cases are in
//! `tests/env_snapshot.rs`).

use serde_json::json;
use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::layout::hash8;
use zookeepr_proto::model::TermState;
use zookeepr_proto::msg::TerminalKind;

use super::*;
use crate::vm::ui_state::FaultPoint;
use crate::vm::ui_state::tests::{Fs, NOW, PID, dir};

const GUID: &str = "{AAAA0000-1111-2222-3333-444455556666}";

fn ui(fs: &Fs) -> UiStore {
    UiStore::new(Box::new(fs.clone()), &dir(), PID)
}

fn native() -> EnvKey {
    EnvKey {
        id: "native".into(),
        name: "Linux".into(),
        guid: None,
    }
}

fn ubuntu(name: &str) -> EnvKey {
    EnvKey {
        id: format!("wsl:{name}"),
        name: name.into(),
        guid: Some(GUID.into()),
    }
}

fn project(id: &str, name: &str) -> ProjectView {
    serde_json::from_value(json!({
        "env": "native", "id": id, "name": name, "alias": format!("{name} alias"), "icon": {"nf": "cod-rocket"},
        "color": "clay", "root": format!("/src/{name}"), "kind": "git", "order": 7, "default_branch": "main",
        "groups": [{"name": "Features"}],
        "worktrees": [{"path": format!("/src/{name}"), "tab_order": ["t_00000001"]}],
    }))
    .expect("project")
}

fn worktree(id: &str, project: &str, path: &str, main: bool) -> Worktree {
    serde_json::from_value(json!({
        "id": id, "project": project, "env": "native", "name": path.rsplit('/').next(), "path": path, "main": main,
        "order": 9, "branch": "feat", "alias": if main { None } else { Some("Feature") },
        "group": if main { None } else { Some("Features") }, "detached": if main { Some("abc1234") } else { None },
        "locked": "busy", "prunable": "gone",
        "status": {"ahead": 1, "behind": 2, "staged": 3, "unstaged": 4, "untracked": 5, "conflicted": 6},
    }))
    .expect("worktree")
}

fn tab(id: &str) -> TerminalInfo {
    serde_json::from_value(json!({
        "id": id, "title": "sh", "env": "native", "cwd": "/src/a", "worktree": "/src/a",
        "kind": "shell", "running": true, "persistence": "durable", "foreground": "sleep",
        "resumable": true, "jobs": ["npm"], "held": ["Claude Code"],
    }))
    .expect("tab")
}

fn lists() -> (Vec<ProjectView>, Vec<Worktree>, Vec<TerminalInfo>) {
    let projects = vec![project("p_0000000a", "a"), project("p_0000000b", "b")];
    let worktrees = vec![
        worktree("w_000000a1", "p_0000000a", "/src/a", true),
        worktree("w_000000a2", "p_0000000a", "/src/a.wt/x", false),
        worktree("w_000000b1", "p_0000000b", "/src/b", true),
    ];
    (projects, worktrees, vec![tab("t_00000001"), tab("t_00000002")])
}

fn content() -> Content {
    let (p, w, t) = lists();
    capture(&native(), &p, &w, &t)
}

fn saved(fs: &Fs, file: &str) -> EnvSnapshot {
    let bytes = fs.get(file).unwrap_or_else(|| panic!("{file} written"));
    serde_json::from_slice(&bytes).expect("snapshot json")
}

/// Files published since the last call (the `.bak` copies not counted).
fn writes(fs: &Fs) -> usize {
    fs.take_ops()
        .iter()
        .filter(|op| op.starts_with("rename ") && !op.contains(".bak"))
        .count()
}

#[test]
fn keys_name_their_files() {
    assert_eq!(native().relative(), Some(PathBuf::from("envs/native.json")));
    let file = format!("envs/wsl-{}.json", hash8(&GUID.to_lowercase()));
    assert_eq!(ubuntu("Ubuntu").relative(), Some(PathBuf::from(&file)));
    assert_eq!(ubuntu("Ubuntu-Work").relative(), Some(PathBuf::from(file)));
    let named = |id: &str| EnvKey {
        id: id.into(),
        ..native()
    };
    assert_eq!(named("ssh:box").relative(), Some(PathBuf::from("envs/ssh-box.json")));
    for bad in ["vm:box", "ssh:../box", "ssh:a/b"] {
        assert_eq!(named(bad).relative(), None, "{bad}");
    }
}

#[test]
fn env_snapshot_default_and_version() {
    assert_eq!(EnvSnapshot::default().version, VERSION);
    let mut old = EnvSnapshot {
        version: 0,
        ..EnvSnapshot::default()
    };
    *old.version_mut() = 5;
    assert_eq!(old.version, 5);
}

#[test]
fn capture_keeps_identity_tree_and_tabs_without_git_facts() {
    let c = content();
    assert_eq!(
        (c.env.as_str(), c.name.as_str(), c.guid.as_deref()),
        ("native", "Linux", None)
    );
    assert!(!c.had_live_agents && c.agents.is_empty());
    let names: Vec<_> = c.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    let a = &c.projects[0];
    assert_eq!(
        (a.alias.as_deref(), a.color.as_deref(), a.default_branch.as_deref()),
        (Some("a alias"), Some("clay"), Some("main"))
    );
    assert_eq!(a.icon, Some(Icon::Nf("cod-rocket".into())));
    assert_eq!(
        (a.kind, a.root.0.as_str(), a.groups.len()),
        (ProjectKind::Git, "/src/a", 1)
    );
    let ids: Vec<Vec<&str>> = c
        .projects
        .iter()
        .map(|p| p.worktrees.iter().map(|w| w.id.as_str()).collect())
        .collect();
    assert_eq!(ids, [vec!["w_000000a1", "w_000000a2"], vec!["w_000000b1"]]);
    let x = &a.worktrees[1];
    assert_eq!(
        (x.path.0.as_str(), x.name.as_str(), x.branch.as_deref(), x.main),
        ("/src/a.wt/x", "x", Some("feat"), false)
    );
    assert_eq!(
        (x.group.as_deref(), x.alias.as_deref()),
        (Some("Features"), Some("Feature"))
    );
    assert_eq!(a.worktrees[0].detached.as_deref(), Some("abc1234"));
    assert_eq!(c.tabs.len(), 2);
    assert_eq!(c.tabs[1].id.as_str(), "t_00000002");
    assert!(
        c.tabs
            .iter()
            .all(|t| t.foreground.is_none() && t.jobs.is_empty() && !t.resumable && t.held.is_empty()),
        "the foreground program and the messages that wait are live state"
    );
    let text = String::from_utf8(to_bytes_of(&c)).expect("utf-8");
    for counter in [
        "ahead",
        "behind",
        "staged",
        "unstaged",
        "untracked",
        "conflicted",
        "locked",
        "prunable",
    ] {
        assert!(!text.contains(counter), "{counter} in {text}");
    }
}

fn to_bytes_of(content: &Content) -> Vec<u8> {
    crate::vm::ui_state::to_bytes(&EnvSnapshot {
        content: content.clone(),
        ..EnvSnapshot::default()
    })
}

#[test]
fn tree_rebuilds_the_lists_in_user_order_without_status() {
    let c = content();
    let env = EnvId::Wsl("Ubuntu".into());
    let (projects, worktrees) = tree(&c, &env);
    let orders: Vec<_> = projects.iter().map(|p| (p.project.order, p.env.clone())).collect();
    assert_eq!(orders, [(0, env.clone()), (1, env.clone())]);
    let rows: Vec<_> = worktrees
        .iter()
        .map(|w| (w.id.as_str(), w.project.as_str(), w.order))
        .collect();
    assert_eq!(
        rows,
        [
            ("w_000000a1", "p_0000000a", 0),
            ("w_000000a2", "p_0000000a", 1),
            ("w_000000b1", "p_0000000b", 0)
        ]
    );
    assert!(worktrees.iter().all(|w| w.status.is_none() && w.env == env));
    assert!(worktrees.iter().all(|w| w.locked.is_none() && w.prunable.is_none()));
    let x = &worktrees[1];
    assert_eq!(
        (x.display_name(), x.branch.as_deref(), x.group.as_deref()),
        ("x", Some("feat"), Some("Features"))
    );
    assert_eq!(worktrees[0].detached.as_deref(), Some("abc1234"));
    let meta = &projects[0].project.worktrees;
    assert_eq!(meta.len(), 2);
    assert_eq!(
        (
            meta[1].path.0.as_str(),
            meta[1].alias.as_deref(),
            meta[1].group.as_deref()
        ),
        ("/src/a.wt/x", Some("Feature"), Some("Features"))
    );
    let p = &projects[0].project;
    assert_eq!(
        (
            p.name.as_str(),
            p.alias.as_deref(),
            p.color.as_deref(),
            p.default_branch.as_deref()
        ),
        ("a", Some("a alias"), Some("clay"), Some("main"))
    );
    assert_eq!(
        (p.icon.is_some(), p.groups.len(), p.root.0.as_str()),
        (true, 1, "/src/a")
    );
    // Capturing the rebuilt lists gives the same content: a cached tree never causes a write by itself.
    assert_eq!(capture(&native(), &projects, &worktrees, &c.tabs), c);
    let relabelled = tabs(&c, &env);
    assert_eq!(relabelled.len(), 2);
    assert!(relabelled.iter().all(|t| t.env == "wsl:Ubuntu"), "{relabelled:?}");
    assert_eq!(relabelled[1].id, c.tabs[1].id);
    assert_eq!(tabs(&c, &EnvId::Native), c.tabs);
}

#[test]
fn belongs_by_guid_else_by_id() {
    let mut c = capture(&ubuntu("Ubuntu"), &[], &[], &[]);
    assert!(belongs(&c, &ubuntu("Ubuntu-Work")), "a rename keeps the GUID");
    c.guid = Some(GUID.to_lowercase());
    assert!(belongs(&c, &ubuntu("Ubuntu")));
    let other = EnvKey {
        guid: Some("{C}".into()),
        ..ubuntu("Ubuntu")
    };
    assert!(!belongs(&c, &other), "a re-registered distro");
    let unguided = EnvKey {
        guid: None,
        ..ubuntu("Ubuntu")
    };
    assert!(!belongs(&c, &unguided));
    let by_name = capture(&unguided, &[], &[], &[]);
    assert!(belongs(&by_name, &unguided));
    assert!(!belongs(&by_name, &ubuntu("Ubuntu")));
    let upper = EnvKey {
        id: "wsl:UBUNTU".into(),
        ..unguided.clone()
    };
    assert!(belongs(&by_name, &upper));
    let debian = EnvKey {
        id: "wsl:Debian".into(),
        ..unguided
    };
    assert!(!belongs(&by_name, &debian));
}

#[test]
fn native_env_snapshot_created() {
    // AC-PERSIST-24: a first start writes `envs/native.json` at once, version 1 and `env:"native"`.
    let fs = Fs::default();
    let mut s = Snapshots::default();
    let opened = s.open(&ui(&fs), native(), NOW);
    assert!(
        opened.cached.is_none() && opened.problems.is_empty(),
        "{:?}",
        opened.problems
    );
    assert!(s.flush(NOW * 1000).is_empty());
    let doc = saved(&fs, "envs/native.json");
    assert_eq!((doc.version, doc.content.env.as_str()), (1, "native"));
    assert_eq!(doc.saved_ms, NOW * 1000);
    fs.take_ops();
    assert!(s.flush(NOW * 1000 + 5).is_empty());
    assert_eq!(writes(&fs), 0, "nothing changed, nothing written");
}

#[test]
fn env_snapshot_shape() {
    // AC-PERSIST-21 (app part): every file holds version, env, name, guid (WSL), saved_ms, had_live_agents,
    // projects and agents, written atomically (temp, `.bak`, rename).
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
    s.flush(1);
    let (p, w, t) = lists();
    s.update("wsl:Ubuntu", &p, &w, &t, 0);
    fs.take_ops();
    s.flush(2);
    let ops = fs.take_ops();
    let file = format!("wsl-{}.json", hash8(&GUID.to_lowercase()));
    let create = ops.iter().position(|o| o == &format!("create {file}.tmp.{PID}"));
    let rename = ops.iter().position(|o| o == &format!("rename {file}.tmp.{PID} {file}"));
    assert!(create.zip(rename).is_some_and(|(c, r)| c < r), "{ops:?}");
    assert!(
        ops.iter().any(|o| o.starts_with(&format!("rename {file}.bak.tmp"))),
        "{ops:?}"
    );
    let value: serde_json::Value =
        serde_json::from_slice(&fs.get(&format!("envs/{file}")).expect("file")).expect("json");
    for key in [
        "version",
        "env",
        "name",
        "guid",
        "saved_ms",
        "had_live_agents",
        "projects",
        "agents",
    ] {
        assert!(value.get(key).is_some(), "{key} in {value}");
    }
    assert_eq!(
        (value["env"].as_str(), value["guid"].as_str()),
        (Some("wsl:Ubuntu"), Some(GUID))
    );
    assert_eq!(value["saved_ms"].as_u64(), Some(2));
}

/// D42 (M3.A13): the flag is a running agent tab (one with a `harness`); a shell or an exited agent is not.
/// [`Snapshots::had_live_agents`] answers from the cache until the lists arrive, then from them.
#[test]
fn live_agents_are_running_agent_tabs() {
    let (p, w, _) = lists();
    let agent = |running: bool| TerminalInfo {
        harness: Some("claude".into()),
        running,
        ..tab("t_00000003")
    };
    let live = |tabs: &[TerminalInfo]| capture(&native(), &p, &w, tabs).had_live_agents;
    assert!(!live(&[]));
    assert!(!live(&[tab("t_00000001")]), "a running shell");
    assert!(!live(&[agent(false)]), "an exited agent");
    assert!(live(&[tab("t_00000001"), agent(true)]));

    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    assert!(!s.had_live_agents("native"), "no snapshot yet");
    s.update("native", &p, &w, &[agent(true)], 0);
    assert!(s.had_live_agents("native"));
    assert!(!s.had_live_agents("wsl:Ubuntu"), "not an environment it knows");
    s.flush(1);
    let mut next = Snapshots::default();
    next.open(&ui(&fs), native(), NOW);
    assert!(next.had_live_agents("native"), "from the cache");
    next.update("native", &p, &w, &[agent(false)], 0);
    assert!(!next.had_live_agents("native"), "every agent exited");
}

#[test]
fn open_uses_the_primary_backup_or_nothing() {
    let fs = Fs::default();
    let mut first = Snapshots::default();
    first.open(&ui(&fs), native(), NOW);
    first.flush(1);
    let (p, w, t) = lists();
    first.update("native", &p, &w, &t, 0);
    first.flush(10);
    fs.take_ops();

    // A good primary: cached, and nothing to write.
    let mut s = Snapshots::default();
    let opened = s.open(&ui(&fs), native(), NOW);
    assert_eq!(opened.cached, Some(content()));
    assert!(s.flush(20).is_empty());
    assert_eq!(writes(&fs), 0);

    // Only the `.bak` (the write before) is usable: cached, and the primary is written back from it.
    fs.put("envs/native.json", b"not json");
    let mut s = Snapshots::default();
    let opened = s.open(&ui(&fs), native(), NOW);
    let before = capture(&native(), &[], &[], &[]);
    assert_eq!(opened.cached.as_ref(), Some(&before), "{:?}", opened.problems);
    fs.take_ops();
    s.flush(30);
    assert_eq!(writes(&fs), 1);
    assert_eq!(saved(&fs, "envs/native.json").content, before);

    // A newer build's file: nothing cached, nothing written, no repeated problem.
    fs.put("envs/native.json", br#"{"version":2}"#);
    let mut s = Snapshots::default();
    let opened = s.open(&ui(&fs), native(), NOW);
    assert_eq!((opened.cached, opened.problems.len()), (None, 1));
    s.update("native", &p, &w, &[], 0);
    assert!(s.flush(40).is_empty());
    assert_eq!(fs.get("envs/native.json").as_deref(), Some(&br#"{"version":2}"#[..]));
}

#[test]
fn open_refuses_another_environments_file_and_bad_ids() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    let key = EnvKey {
        guid: None,
        ..ubuntu("Ubuntu")
    };
    s.open(&ui(&fs), key.clone(), NOW);
    s.flush(1);
    // The name-hashed file holds a registration with a GUID: not this environment's, so replaced.
    let mut t = Snapshots::default();
    let doc = EnvSnapshot {
        content: capture(&ubuntu("Other"), &[], &[], &[]),
        ..EnvSnapshot::default()
    };
    let file = key.relative().expect("file");
    fs.put(file.to_str().expect("utf-8"), &crate::vm::ui_state::to_bytes(&doc));
    let opened = t.open(&ui(&fs), key, NOW);
    assert!(opened.cached.is_none());
    // Another environment's name is for the log alone.
    assert_eq!(opened.problems, Vec::<String>::new());
    assert!(opened.misfit.is_some_and(|why| why.contains("wsl:Other")));
    t.flush(2);
    assert_eq!(saved(&fs, file.to_str().expect("utf-8")).content.env, "wsl:Ubuntu");

    let bad = EnvKey {
        id: "bogus".into(),
        ..native()
    };
    let opened = t.open(&ui(&fs), bad, NOW);
    assert_eq!((opened.cached, opened.problems.len()), (None, 0));
    assert!(opened.misfit.is_some());
}

#[test]
fn a_rename_rewrites_the_same_file_with_the_new_name() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
    s.flush(1);
    let mut s = Snapshots::default();
    let opened = s.open(&ui(&fs), ubuntu("Ubuntu-Work"), NOW);
    assert_eq!(opened.cached.map(|c| c.name), Some("Ubuntu".into()));
    fs.take_ops();
    s.flush(2);
    assert_eq!(writes(&fs), 1);
    let file = ubuntu("Ubuntu").relative().expect("file");
    let doc = saved(&fs, file.to_str().expect("utf-8"));
    assert_eq!(
        (doc.content.name.as_str(), doc.content.env.as_str()),
        ("Ubuntu-Work", "wsl:Ubuntu-Work")
    );
}

#[test]
fn updates_arm_one_debounced_write() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
    s.flush(1);
    let (p, w, t) = lists();
    assert_eq!(s.update("wsl:Nope", &p, &w, &t, 100), None, "an unknown environment");
    assert_eq!(s.update("native", &[], &[], &[], 100), None, "unchanged");
    assert_eq!(s.due(), None);
    assert_eq!(s.update("native", &p, &w, &t, 100), Some(SAVE_DEBOUNCE_MS));
    assert_eq!(s.due(), Some(100 + SAVE_DEBOUNCE_MS));
    assert_eq!(s.update("native", &p, &w, &[], 200), None, "already armed");
    assert_eq!(
        s.update("wsl:Ubuntu", &p, &[], &[], 300),
        None,
        "one timer for every environment"
    );
    fs.take_ops();
    assert!(s.flush(5_000).is_empty());
    assert_eq!((s.due(), writes(&fs)), (None, 2));
    assert!(
        saved(&fs, "envs/native.json").content.tabs.is_empty(),
        "the latest lists are written"
    );
    assert_eq!(
        s.update("native", &p, &w, &[], 6_000),
        None,
        "the file already holds it"
    );
    assert_eq!(s.update("native", &p, &w, &t, 6_000), Some(SAVE_DEBOUNCE_MS));
}

/// AC-PERSIST-33: a save for another reason (`ui.json`, another environment) leaves what may wait where it is.
#[test]
fn only_a_snapshot_whose_time_has_come_is_written() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
    assert_eq!(s.due(), Some(0), "a missing file is due at once");
    assert!(s.take_due(0, 1).run().is_empty());
    assert_eq!((writes(&fs), s.due()), (2, None));
    let (p, w, t) = lists();
    s.update("native", &p, &w, &t, 0);
    s.update("wsl:Ubuntu", &p, &w, &t, 0);
    s.changed(1).run();
    fs.take_ops();

    let mut titled = t.clone();
    titled[1].title = "step 2".into();
    s.update_tabs("native", &titled, 1_000);
    s.update_tabs("wsl:Ubuntu", &titled, 2_000);
    assert!(s.take_due(1_000 + QUIET_SAVE_MS - 1, 2).is_empty());
    // The one's needed change is written at its time, and takes only its own waiting titles with it.
    let closed = &titled[..1];
    assert_eq!(s.update_tabs("wsl:Ubuntu", closed, 3_000), Some(SAVE_DEBOUNCE_MS));
    assert_eq!(s.due(), Some(3_000 + SAVE_DEBOUNCE_MS));
    assert!(s.take_due(3_000 + SAVE_DEBOUNCE_MS, 3).run().is_empty());
    assert_eq!(writes(&fs), 1);
    assert_ne!(saved(&fs, "envs/native.json").content.tabs[1].title, "step 2");
    assert_eq!(s.due(), Some(1_000 + QUIET_SAVE_MS), "the other's time stands");
    // One that failed is tried again with the next save.
    fs.0.fail_at.set(Some(FaultPoint::AfterTmp));
    assert_eq!(s.take_due(1_000 + QUIET_SAVE_MS, 4).run().len(), 1);
    fs.revive();
    assert_eq!(s.due(), None);
    fs.take_ops();
    assert!(s.take_due(0, 5).run().is_empty());
    assert_eq!(writes(&fs), 1);
    assert_eq!(saved(&fs, "envs/native.json").content.tabs[1].title, "step 2");
    // A new name for a file is written at once.
    s.open(&ui(&fs), ubuntu("Ubuntu-Work"), NOW);
    assert_eq!(s.due(), Some(0));
}

#[test]
fn reopening_an_environment_replaces_its_entry() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
    s.open(&ui(&fs), native(), NOW);
    fs.take_ops();
    s.flush(1);
    assert_eq!(writes(&fs), 2, "each environment once");
}

#[test]
fn flush_reports_failures_and_quarantines_at_write_time() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    fs.0.fail_at.set(Some(FaultPoint::AfterTmp));
    let problems = s.flush(1);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("native.json"), "{problems:?}");
    fs.revive();
    // Still unwritten, so the next flush tries again; a version-less file found then is kept aside.
    fs.put("envs/native.json", b"[]");
    assert!(s.flush(1_765_612_345_678).is_empty());
    assert!(
        fs.names().contains(&"native.json.corrupt-1765612345".to_owned()),
        "{:?}",
        fs.names()
    );
    assert_eq!(saved(&fs, "envs/native.json").saved_ms, 1_765_612_345_678);
}

/// What the terminals did waits a minute; what the next start needs is written at once, taking the waiting changes with
/// it.
#[test]
fn what_terminals_do_is_written_within_a_minute() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    let (p, w, t) = lists();
    s.update("native", &p, &w, &t, 0);
    s.flush(1);
    fs.take_ops();
    let with = |change: &dyn Fn(&mut TerminalInfo)| {
        let mut tabs = t.clone();
        change(&mut tabs[1]);
        tabs
    };
    let quiet: [&dyn Fn(&mut TerminalInfo); 4] = [
        &|t| t.title = "step 2".into(),
        &|t| t.cwd = "/tmp".into(),
        &|t| t.last_active_ms = Some(7),
        &|t| t.status = Some(serde_json::from_value(json!({"word": "working", "seq": 1})).expect("status")),
    ];
    for change in quiet {
        assert_eq!(s.update_tabs("native", &with(change), 1_000), Some(QUIET_SAVE_MS));
        assert_eq!(s.due(), Some(1_000 + QUIET_SAVE_MS));
        assert_eq!(s.update_tabs("native", &with(change), 2_000), None, "armed already");
        // Back as it was: the armed write finds nothing to do.
        assert_eq!(s.update_tabs("native", &t, 3_000), None);
        assert!(s.changed(4_000).is_empty());
        assert_eq!(s.due(), None);
    }
    assert_eq!(writes(&fs), 0);
    assert_eq!(
        s.update_tabs("native", &with(&|t| t.foreground = None), 5_000),
        None,
        "not kept"
    );

    let needed: [&dyn Fn(&mut TerminalInfo); 9] = [
        &|t| t.running = false,
        &|t| t.exit_code = Some(1),
        &|t| t.harness = Some("claude".into()),
        &|t| t.state = Some(TermState::Lost),
        &|t| t.worktree = "/src/b".into(),
        &|t| t.kind = TerminalKind::Command,
        &|t| t.id = "t_00000009".parse().expect("id"),
        &|t| t.env = "wsl:Ubuntu".into(),
        &|t| t.persistence = Persistence::Degraded,
    ];
    for change in needed {
        s.update_tabs("native", &with(&|t| t.title = "step 3".into()), 10_000);
        assert_eq!(
            s.update_tabs("native", &with(change), 10_100),
            Some(SAVE_DEBOUNCE_MS),
            "sooner than what was armed"
        );
        assert_eq!(s.update_tabs("native", &with(change), 10_200), None);
        s.update_tabs("native", &t, 10_300);
        s.changed(1);
    }
    assert_eq!(
        s.update_tabs("native", &t[..1], 20_000),
        Some(SAVE_DEBOUNCE_MS),
        "a closed tab"
    );
    s.changed(1);
    assert_eq!(
        s.update("native", &p[..1], &w, &t[..1], 20_000),
        Some(SAVE_DEBOUNCE_MS),
        "a project"
    );
    s.changed(1);
    // Without a worktree of its own the directory places the tab.
    let placed = |cwd: &str| {
        with(&|t| {
            t.worktree = String::new();
            t.cwd = cwd.into();
        })
    };
    s.update_tabs("native", &placed("/src/a"), 30_000);
    s.changed(1);
    assert_eq!(
        s.update_tabs("native", &placed("/src/b"), 30_000),
        Some(SAVE_DEBOUNCE_MS)
    );
    assert_eq!(s.update_tabs("wsl:Nope", &t, 30_000), None);

    // The last state is written whole, whatever part of it waited.
    s.update("native", &p, &w, &with(&|t| t.title = "last".into()), 40_000);
    assert!(s.flush(2).is_empty());
    let doc = saved(&fs, "envs/native.json");
    assert_eq!(
        (doc.content.tabs[1].title.as_str(), doc.content.projects.len()),
        ("last", 2)
    );
    assert_eq!(
        doc.content,
        capture(&native(), &p, &w, &with(&|t| t.title = "last".into()))
    );
}

#[test]
fn a_change_of_the_tabs_moves_the_live_agent_flag() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    let agent = TerminalInfo {
        harness: Some("claude".into()),
        ..tab("t_00000003")
    };
    s.update_tabs("native", std::slice::from_ref(&agent), 0);
    assert!(s.had_live_agents("native"));
    s.update_tabs("native", &[], 0);
    assert!(!s.had_live_agents("native"));
}

/// The caller may write on another thread and quit meanwhile: every snapshot's last write is among those it runs then.
/// A renamed distro keeps its registration and so its file: the new entry goes on with what the old one still had to
/// write, through the same writer, whether that write waits, is given out, or has failed.
#[test]
fn a_rename_takes_over_the_file_with_all_that_is_not_written_yet() {
    let titled = |title: &str| TerminalInfo {
        title: title.into(),
        ..tab("t_00000001")
    };
    let file = ubuntu("Ubuntu").relative().expect("file");
    let file = file.to_str().expect("utf-8");
    let (p, w, _) = lists();
    for case in ["dirty", "given out", "failed"] {
        let fs = Fs::default();
        let mut s = Snapshots::default();
        s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
        s.update("wsl:Ubuntu", &p, &w, &[titled("old")], 0);
        assert!(s.flush(1).is_empty());
        s.update_tabs("wsl:Ubuntu", &[titled("new")], 0);
        let mut before = Writes::default();
        if case != "dirty" {
            before = s.changed(2);
        }
        if case == "failed" {
            fs.0.fail_at.set(Some(FaultPoint::AfterTmp));
            assert_eq!(std::mem::take(&mut before).run().len(), 1);
            fs.revive();
        }

        let opened = s.open(&ui(&fs), ubuntu("Ubuntu-Work"), NOW);
        let cached = opened.cached.expect("the distro's own state");
        assert_eq!(
            (cached.tabs[0].title.as_str(), cached.projects.len()),
            ("new", 2),
            "{case}"
        );
        let after = s.changed(3);
        fs.take_ops();
        assert!(after.run().is_empty() && before.run().is_empty(), "{case}");
        assert_eq!(writes(&fs), 1, "{case}: one writer, and the newest once");
        let doc = saved(&fs, file).content;
        assert_eq!(
            (doc.name.as_str(), doc.tabs[0].title.as_str()),
            ("Ubuntu-Work", "new"),
            "{case}"
        );

        assert_eq!(
            s.update_tabs("wsl:Ubuntu", &[titled("late")], 0),
            None,
            "{case}: retired"
        );
        assert!(s.changed(4).is_empty(), "{case}");
    }
}

/// Two distros that swap their names: each registration's file keeps its own tabs.
#[test]
fn swapped_names_keep_each_registrations_state() {
    let other = |name: &str| EnvKey {
        guid: Some("{BBBB0000-1111-2222-3333-444455556666}".into()),
        ..ubuntu(name)
    };
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), ubuntu("A"), NOW);
    s.open(&ui(&fs), other("B"), NOW);
    s.update_tabs("wsl:A", &[tab("t_0000000a")], 0);
    s.update_tabs("wsl:B", &[tab("t_0000000b")], 0);
    for (key, id) in [(other("A"), "t_0000000b"), (ubuntu("B"), "t_0000000a")] {
        let cached = s.open(&ui(&fs), key, NOW).cached.expect("its own state");
        assert_eq!(cached.tabs[0].id.as_str(), id);
    }
    fs.take_ops();
    assert!(s.flush(1).is_empty());
    assert_eq!(writes(&fs), 2);
    for (key, id) in [(other("A"), "t_0000000b"), (ubuntu("B"), "t_0000000a")] {
        let doc = saved(&fs, key.relative().expect("file").to_str().expect("utf-8")).content;
        assert_eq!((&doc.env, doc.tabs[0].id.as_str()), (&key.id, id));
    }
}

#[test]
fn the_changed_snapshots_are_given_out_once_and_a_failed_one_again() {
    let fs = Fs::default();
    let mut s = Snapshots::default();
    s.open(&ui(&fs), native(), NOW);
    s.open(&ui(&fs), ubuntu("Ubuntu"), NOW);
    let first = s.changed(1_000);
    assert!(!first.is_empty());
    assert!(s.changed(2_000).is_empty());
    // While they are written what the terminals do waits as ever.
    let quiet = tab("t_00000001");
    s.update_tabs("native", std::slice::from_ref(&quiet), 0);
    let second = s.changed(3_000);
    let titled = TerminalInfo {
        title: "step".into(),
        ..quiet
    };
    assert_eq!(s.update_tabs("native", &[titled], 0), Some(QUIET_SAVE_MS));
    assert_eq!(first.run(), Vec::<String>::new());
    assert_eq!(writes(&fs), 2);
    assert_eq!(saved(&fs, "envs/native.json").saved_ms, 3_000, "the newest");
    assert_eq!(second.run(), Vec::<String>::new());
    assert_eq!(writes(&fs), 0);

    let (p, w, t) = lists();
    s.update("native", &p, &w, &t, 0);
    fs.0.fail_at.set(Some(FaultPoint::AfterTmp));
    assert_eq!(s.changed(4_000).run().len(), 1);
    fs.revive();
    // The next event asks for the write again, though it changes nothing.
    assert_eq!(s.update_tabs("native", &t, 500), Some(SAVE_DEBOUNCE_MS));
    assert_eq!(s.changed(5_000).run(), Vec::<String>::new());
    assert_eq!(saved(&fs, "envs/native.json").saved_ms, 5_000);
    fs.take_ops();
    // What the last write runs over writes nothing twice.
    assert_eq!(s.writes().run(), Vec::<String>::new());
    assert_eq!(writes(&fs), 0);
}

/// AC-SSH-42: what a removed environment showed goes with it, also when it was hidden and so never opened; the others stay.
#[test]
fn a_removed_environment_leaves_no_file() {
    let fs = Fs::default();
    let server = |id: &str| EnvKey {
        id: id.into(),
        ..native()
    };
    let mut s = Snapshots::default();
    for key in [native(), server("ssh:box"), server("ssh:hidden")] {
        s.open(&ui(&fs), key, NOW);
    }
    // Twice, so each has its `.bak`.
    s.flush(1);
    let (p, w, t) = lists();
    for id in ["native", "ssh:box", "ssh:hidden"] {
        s.update(id, &p, &w, &t, 0);
    }
    s.flush(2);
    assert_eq!((s.keeps("ssh:box"), s.keeps("ssh:other")), (true, false));

    assert_eq!(s.remove(&ui(&fs), "ssh:box"), Vec::<String>::new());
    assert!(!s.keeps("ssh:box") && s.keeps("native"));
    assert!(Snapshots::default().remove(&ui(&fs), "ssh:hidden").is_empty());
    assert!(
        s.remove(&ui(&fs), "ssh:hidden").is_empty(),
        "a file that is gone is fine"
    );
    assert!(s.remove(&ui(&fs), "vm:none").is_empty());
    assert_eq!(fs.names(), ["native.json", "native.json.bak"]);

    fs.0.crash_at.set(Some(FaultPoint::AfterTmp));
    s.update("native", &[], &[], &[], 3);
    s.flush(4);
    let failed = s.remove(&ui(&fs), "native");
    assert!(
        matches!(failed.as_slice(), [why] if why.contains("native.json: ")),
        "{failed:?}"
    );
}
