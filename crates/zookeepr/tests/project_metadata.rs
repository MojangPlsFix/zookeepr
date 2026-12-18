//! Aliases, icons, colours and manual groups against real daemons under a temp `ZOOKEEPR_HOME` (M2.P8; D31, R2–R4):
//! the daemon side of AC-PROJ-11, 13, 14, 17–21 and 25 over the wire methods `project.rename`,
//! `worktree.rename|move` and `group.create|rename|remove`, on folder projects (their single worktree is a
//! worktree like any other here). The CLI halves of these criteria (exit 2 usage errors, relative `--icon` paths,
//! `<project>/<name>` selectors) arrive with the verbs in M2.C1; the git-worktree criteria (AC-PROJ-22–24) with
//! the daemon's git listing.
#![cfg(target_os = "linux")]

mod cli_home;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cli_home::Home;
use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;

fn call(home: &Home, m: &str, p: Value) -> Reply {
    RawConn::connect_as(&home.layout.socket, "cli")
        .unwrap()
        .call(m, p)
        .unwrap()
}

fn ok(home: &Home, m: &str, p: Value) -> Value {
    match call(home, m, p.clone()) {
        Reply::Ok(value) => value,
        other => panic!("{m} {p}: {other:?}"),
    }
}

/// The error code of a refused call.
fn code(home: &Home, m: &str, p: Value) -> String {
    match call(home, m, p.clone()) {
        Reply::Err(err) => serde_json::to_value(err.code).unwrap().as_str().unwrap().to_owned(),
        other => panic!("{m} {p} should fail: {other:?}"),
    }
}

fn add(home: &Home, name: &str) -> Value {
    let dir = home.path(name);
    fs::create_dir_all(&dir).unwrap();
    home.run(&["project", "add", "--folder", dir.to_str().unwrap()]).ok()
}

fn workspace_file(home: &Home) -> PathBuf {
    home.layout.state.join("workspace.json")
}

/// The project record named `name` in `workspace.json`, once `want` holds for it (the debounced write).
fn on_disk(home: &Home, name: &str, want: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let doc: Value = fs::read(workspace_file(home))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let found = doc["projects"]
            .as_array()
            .and_then(|ps| ps.iter().find(|p| p["name"] == name).cloned());
        if let Some(project) = found.filter(|p| want(p)) {
            return project;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{name} never reached disk as wanted: {doc}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn restart(home: &Home) {
    home.run(&["core", "stop"]).ok();
    home.wait_gone();
}

fn listed(home: &Home, name: &str) -> Value {
    home.run(&["project", "list"])
        .ok()
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .cloned()
        .unwrap()
}

fn main_worktree(home: &Home, project: &str) -> Value {
    ok(home, "worktree.list", json!({"project": project}))[0].clone()
}

#[test]
fn project_alias_set_clear_and_usage_error() {
    let home = Home::new();
    add(&home, "app");
    let p = ok(&home, "project.rename", json!({"id":"app","name":"My app"}));
    assert_eq!((p["alias"].as_str(), p["name"].as_str()), (Some("My app"), Some("app")));
    assert_eq!(listed(&home, "app")["alias"], "My app");
    let p = ok(&home, "project.rename", json!({"id":"app","name":""}));
    assert!(p.get("alias").is_none_or(Value::is_null), "{p}");
    assert_eq!(code(&home, "project.rename", json!({"id":"app"})), "bad_request");
    assert_eq!(
        code(&home, "project.rename", json!({"id":"nope","name":"X"})),
        "project_not_found"
    );
    for bad in ["   ", "a\nb", "a\u{7}b", "x\u{7f}"] {
        assert_eq!(
            code(&home, "project.rename", json!({"id":"app","name":bad})),
            "invalid_name"
        );
    }
}

#[test]
fn nf_icon_name_and_codepoint() {
    let home = Home::new();
    add(&home, "app");
    ok(
        &home,
        "project.rename",
        json!({"id":"app","name":"My app","color":"sage"}),
    );
    ok(&home, "project.rename", json!({"id":"app","icon":"md-owl"}));
    let p = on_disk(&home, "app", |p| p["icon"] == json!({"nf":"md-owl"}));
    assert_eq!(
        (p["alias"].as_str(), p["color"].as_str()),
        (Some("My app"), Some("sage"))
    );
    ok(&home, "project.rename", json!({"id":"app","icon":"u+f03d2"}));
    let g = ok(
        &home,
        "group.create",
        json!({"project":"app","name":"Pets","icon":"cod-squirrel"}),
    );
    assert_eq!(g, json!({"name":"Pets","icon":{"nf":"cod-squirrel"}}));
    on_disk(&home, "app", |p| {
        p["icon"] == json!({"nf":"U+F03D2"}) && p["groups"][0] == g
    });
    restart(&home);
    let p = listed(&home, "app");
    assert_eq!((&p["icon"], &p["groups"][0]), (&json!({"nf":"U+F03D2"}), &g));
    for bad in ["U+110000", "U+D800", "U+ZZZZ", "U+12", "md owl", "MD-OWL", "-owl"] {
        assert_eq!(
            code(&home, "project.rename", json!({"id":"app","icon":bad})),
            "invalid_name"
        );
    }
    assert_eq!(listed(&home, "app")["icon"], json!({"nf":"U+F03D2"}));
}

#[test]
fn image_icon_paths() {
    let home = Home::new();
    add(&home, "app");
    let img = home.path("img");
    fs::create_dir_all(img.join("dir.svg")).unwrap();
    let (svg, png) = (img.join("zebra.svg"), img.join("zebra.png"));
    fs::write(&svg, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
    fs::write(&png, b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(img.join("zebra.gif"), b"GIF89a").unwrap();
    for file in [&svg, &png] {
        let p = ok(&home, "project.rename", json!({"id":"app","icon":file}));
        assert_eq!(p["icon"], json!({"image": file}));
    }
    for bad in ["missing.png", "dir.svg", "zebra.gif"] {
        let bad = img.join(bad);
        assert_eq!(
            code(&home, "project.rename", json!({"id":"app","icon":bad})),
            "invalid_name"
        );
    }
    assert_eq!(listed(&home, "app")["icon"], json!({"image": png}));
    fs::remove_file(&png).unwrap();
    restart(&home);
    assert_eq!(
        listed(&home, "app")["icon"],
        json!({"image": png}),
        "a deleted image still loads"
    );
}

#[test]
fn clear_icon_and_color() {
    let home = Home::new();
    add(&home, "app");
    ok(
        &home,
        "project.rename",
        json!({"id":"app","name":"My app","icon":"md-owl","color":"#A1B2C3"}),
    );
    ok(
        &home,
        "group.create",
        json!({"project":"app","name":"Pets","icon":"md-owl","color":"rose"}),
    );
    on_disk(&home, "app", |p| p["color"] == "#a1b2c3");
    let p = ok(
        &home,
        "project.rename",
        json!({"id":"app","icon":"none","color":"none"}),
    );
    assert!(p.get("icon").is_none() && p.get("color").is_none(), "{p}");
    let g = ok(
        &home,
        "group.rename",
        json!({"project":"app","group":"Pets","icon":"none"}),
    );
    assert_eq!(g, json!({"name":"Pets","color":"rose"}));
    let p = on_disk(&home, "app", |p| {
        p.get("icon").is_none() && p["groups"][0].get("icon").is_none()
    });
    assert_eq!((p["alias"].as_str(), p.get("color")), (Some("My app"), None));
}

#[test]
fn group_create_rules() {
    let home = Home::new();
    add(&home, "app");
    add(&home, "lib");
    let g = ok(
        &home,
        "group.create",
        json!({"project":"app","name":"Features","color":"sage"}),
    );
    assert_eq!(g, json!({"name":"Features","color":"sage"}));
    on_disk(&home, "app", |p| p["groups"] == json!([g]));
    assert_eq!(
        code(&home, "group.create", json!({"project":"app","name":"Features"})),
        "invalid_name"
    );
    for bad in ["", "none", "NONE"] {
        assert_eq!(
            code(&home, "group.create", json!({"project":"app","name":bad})),
            "invalid_name"
        );
    }
    ok(&home, "group.create", json!({"project":"lib","name":"Features"}));
    assert_eq!(
        code(&home, "group.create", json!({"project":"nope","name":"X"})),
        "project_not_found"
    );
    for bad in ["#abc", "red", "#12345g", "a1b2c3"] {
        let p = json!({"project":"app","name":"New","color":bad});
        assert_eq!(code(&home, "group.create", p), "invalid_name");
    }
}

#[test]
fn groups_one_level_only() {
    let home = Home::new();
    add(&home, "app");
    ok(&home, "group.create", json!({"project":"app","name":"Features"}));
    let sub = ok(
        &home,
        "group.create",
        json!({"project":"app","name":"Sub","parent":"Features"}),
    );
    assert_eq!(sub, json!({"name":"Sub"}));
    let p = on_disk(&home, "app", |p| p["groups"].as_array().is_some_and(|g| g.len() == 2));
    assert_eq!(p["groups"], json!([{"name":"Features"},{"name":"Sub"}]));
    let w = main_worktree(&home, "app");
    let moved = json!({"id": w["id"], "group": "Features/Sub"});
    assert_eq!(code(&home, "worktree.move", moved), "group_not_found");
}

#[test]
fn worktree_move_in_and_out() {
    let home = Home::new();
    add(&home, "app");
    add(&home, "lib");
    ok(&home, "group.create", json!({"project":"app","name":"Features"}));
    ok(&home, "group.create", json!({"project":"lib","name":"Elsewhere"}));
    let id = main_worktree(&home, "app")["id"].clone();
    let w = ok(&home, "worktree.move", json!({"id": id, "group": "Features"}));
    assert_eq!(w["group"], "Features");
    on_disk(&home, "app", |p| p["worktrees"][0]["group"] == "Features");
    for missing in ["Nope", "Elsewhere"] {
        assert_eq!(
            code(&home, "worktree.move", json!({"id": id, "group": missing})),
            "group_not_found"
        );
    }
    let nope = json!({"id": "w_00000000", "group": "Features"});
    assert_eq!(code(&home, "worktree.move", nope), "worktree_not_found");
    let w = ok(&home, "worktree.move", json!({"id": id, "group": "none"}));
    assert!(w.get("group").is_none_or(Value::is_null), "{w}");
    on_disk(&home, "app", |p| p["worktrees"][0].get("group").is_none());
}

#[test]
fn worktree_alias_keeps_its_path() {
    let home = Home::new();
    add(&home, "app");
    let before = main_worktree(&home, "app");
    let w = ok(
        &home,
        "worktree.rename",
        json!({"id": before["id"], "name": "Login rework"}),
    );
    assert_eq!(
        (w["name"].as_str(), &w["path"]),
        (Some("Login rework"), &before["path"])
    );
    let w = ok(&home, "worktree.rename", json!({"id": before["id"], "name": ""}));
    assert_eq!(w["name"], "app");
    let p = json!({"id": before["id"], "name": "X", "icon": "md-owl"});
    assert!(
        ok(&home, "worktree.rename", p).get("icon").is_none(),
        "worktrees take no icon"
    );
}

#[test]
fn group_rename_and_remove_members() {
    let home = Home::new();
    add(&home, "app");
    ok(&home, "group.create", json!({"project":"app","name":"Features"}));
    ok(&home, "group.create", json!({"project":"app","name":"Fixes"}));
    let id = main_worktree(&home, "app")["id"].clone();
    ok(&home, "worktree.move", json!({"id": id, "group": "Features"}));
    let g = ok(
        &home,
        "group.rename",
        json!({"project":"app","group":"Features","name":"Feats"}),
    );
    assert_eq!(g["name"], "Feats");
    assert_eq!(main_worktree(&home, "app")["group"], "Feats");
    let p = on_disk(&home, "app", |p| p["groups"][0]["name"] == "Feats");
    assert_eq!(p["worktrees"][0]["group"], "Feats", "members move in the same write");
    for bad in ["Fixes", "none"] {
        let p = json!({"project":"app","group":"Feats","name":bad});
        assert_eq!(code(&home, "group.rename", p), "invalid_name");
    }
    let g = ok(
        &home,
        "group.rename",
        json!({"project":"app","group":"Feats","color":"rose"}),
    );
    assert_eq!(g, json!({"name":"Feats","color":"rose"}));
    assert_eq!(
        ok(&home, "group.remove", json!({"project":"app","group":"Feats"})),
        json!({"removed": true})
    );
    let w = main_worktree(&home, "app");
    assert_eq!(
        (w["id"].clone(), w.get("group")),
        (id, None),
        "the member stays, unassigned"
    );
    assert_eq!(
        code(&home, "group.remove", json!({"project":"app","group":"Nope"})),
        "group_not_found"
    );
}

#[test]
fn metadata_survives_stop_and_kill() {
    let home = Home::new();
    add(&home, "app");
    ok(
        &home,
        "project.rename",
        json!({"id":"app","name":"My app","icon":"md-owl","color":"teal"}),
    );
    ok(
        &home,
        "group.create",
        json!({"project":"app","name":"Features","color":"sage"}),
    );
    let id = main_worktree(&home, "app")["id"].clone();
    ok(&home, "worktree.move", json!({"id": id, "group": "Features"}));
    ok(&home, "worktree.rename", json!({"id": id, "name": "Main"}));
    let want = on_disk(&home, "app", |p| p["worktrees"][0]["alias"] == "Main");
    let pid = home.daemon_pid().to_string();
    assert!(
        std::process::Command::new("kill")
            .args(["-9", &pid])
            .status()
            .unwrap()
            .success()
    );
    home.wait_gone();
    let p = listed(&home, "app");
    for key in ["alias", "icon", "color", "groups"] {
        assert_eq!(p[key], want[key], "{key} after kill -9");
    }
    let w = main_worktree(&home, "app");
    assert_eq!(
        (w["name"].as_str(), w["group"].as_str()),
        (Some("Main"), Some("Features"))
    );
    restart(&home);
    assert_eq!(listed(&home, "app")["groups"], want["groups"], "after core stop");
}
