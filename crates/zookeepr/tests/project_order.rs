//! Stable user order of projects and worktrees against real daemons under a temp `ZOOKEEPR_HOME` (M2.D1, M2.U1,
//! M2.G3; D26, D31): AC-PROJ-27, and AC-PROJ-28 with real git listings.
#![cfg(target_os = "linux")]

mod cli_home;
mod git_fixture;

use std::fs;

use cli_home::Home;
use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap().to_owned())
        .collect()
}

fn call(home: &Home, m: &str, p: Value) -> Reply {
    RawConn::connect_as(&home.layout.socket, "cli")
        .unwrap()
        .call(m, p)
        .unwrap()
}

#[test]
fn project_order_user_defined_and_persisted() {
    let home = Home::new();
    let add = |name: &str| {
        let dir = home.path(name);
        fs::create_dir_all(&dir).unwrap();
        home.run(&["project", "add", "--folder", dir.to_str().unwrap()]).ok()
    };
    let list = || names(&home.run(&["project", "list"]).ok());
    add("A");
    add("B");
    let c = add("C");
    assert_eq!(list(), ["A", "B", "C"]);

    assert_eq!(
        call(&home, "project.update", json!({"id": c["id"], "order": 0})),
        Reply::Ok(json!({}))
    );
    assert_eq!(list(), ["C", "A", "B"]);

    home.run(&["core", "stop"]).ok();
    home.wait_gone();
    assert_eq!(list(), ["C", "A", "B"], "after core stop and autostart");

    add("D");
    assert_eq!(list(), ["C", "A", "B", "D"], "a new project goes to the end");
    home.run(&["project", "remove", "A"]).ok();
    assert_eq!(list(), ["C", "B", "D"], "a removal keeps the others' order");
    let orders: Vec<u64> = home
        .run(&["project", "list"])
        .ok()
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["order"].as_u64().unwrap())
        .collect();
    assert_eq!(orders, [0, 1, 2]);
}

#[test]
fn worktree_order_main_first_then_user_order() {
    // AC-PROJ-28.
    let home = Home::new();
    let repo = git_fixture::Repo::new(&home.path("t"));
    let root = git_fixture::s(&repo.root);
    let wts = repo.root.parent().unwrap().join("app.worktrees");
    let wt = |name: &str| wts.join(name);
    let path = |name: &str| git_fixture::s(&wt(name));
    home.run(&["project", "add", &root]).ok();
    let list = || home.run(&["worktree", "list", "--refresh", "--project", "app"]).ok();
    let order = || -> Vec<String> {
        list()
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["path"].as_str().unwrap().to_owned())
            .collect()
    };
    let id = |name: &str| -> Value {
        list()
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["path"] == path(name))
            .unwrap()["id"]
            .clone()
    };
    assert_eq!(order(), std::slice::from_ref(&root));
    for name in ["w1", "w2", "w3"] {
        repo.linked(&wt(name), name);
    }
    assert_eq!(
        order(),
        [root.clone(), path("w1"), path("w2"), path("w3")],
        "new ones are appended"
    );

    assert_eq!(
        call(&home, "worktree.update", json!({"id": id("w3"), "order": 1})),
        Reply::Ok(json!({}))
    );
    let user = [root.clone(), path("w3"), path("w1"), path("w2")];
    assert_eq!(order(), user);
    home.run(&["core", "stop"]).ok();
    home.wait_gone();
    assert_eq!(order(), user, "after core stop and autostart");

    repo.git(&repo.root, &["worktree", "remove", "--force", &path("w1")]);
    assert_eq!(
        order(),
        [root.clone(), path("w3"), path("w2")],
        "a vanished one keeps the others' order"
    );
    repo.linked(&wt("w4"), "w4");
    let after = [root, path("w3"), path("w2"), path("w4")];
    assert_eq!(order(), after, "an external one is appended at the end");

    repo.commit(&wt("w2"), "c.txt");
    std::fs::write(wt("w3").join("dirty.txt"), "x").unwrap();
    home.run(&["worktree", "rename", id("w2").as_str().unwrap(), "Renamed"])
        .ok();
    assert_eq!(order(), after, "a commit, a status change or an alias never reorders");
    let mains: Vec<bool> = list().as_array().unwrap().iter().map(|w| w["main"] == true).collect();
    assert_eq!(mains, [true, false, false, false]);
}

#[test]
fn worktree_list_puts_the_main_checkout_first_and_it_never_moves() {
    let home = Home::new();
    let dir = home.path("notes");
    fs::create_dir_all(&dir).unwrap();
    home.run(&["project", "add", "--folder", dir.to_str().unwrap()]).ok();
    let list = home.run(&["worktree", "list", "--project", "notes"]).ok();
    let wts = list.as_array().unwrap();
    assert_eq!(wts.len(), 1);
    assert_eq!(wts[0]["main"], true);
    assert_eq!(wts[0]["path"], dir.to_str().unwrap());
    assert!(wts[0]["branch"].is_null() && wts[0]["status"].is_null());
    let Reply::Err(err) = call(&home, "worktree.update", json!({"id": wts[0]["id"], "order": 1})) else {
        panic!("the main checkout moved")
    };
    assert_eq!(serde_json::to_value(err.code).unwrap(), "is_main_worktree");
    let Reply::Err(err) = call(&home, "worktree.update", json!({"id": "w_00000000", "order": 1})) else {
        panic!("an unknown worktree moved")
    };
    assert_eq!(serde_json::to_value(err.code).unwrap(), "worktree_not_found");
}
