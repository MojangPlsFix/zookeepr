//! Terminal records in `workspace.json`: the worktree they join, debounced cwd/title, moves inside a worktree.

use zookeepr_proto::model::EnvPath;

use super::*;

fn ids_on_disk(doc: &Value) -> Vec<String> {
    doc["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

fn tab_order(doc: &Value, project: usize) -> Vec<String> {
    doc["projects"][project]["worktrees"][0]["tab_order"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

/// A terminal started through a symlink from outside the project into it belongs to the worktree it really
/// runs in, so it is listed and removed with it.
#[cfg(unix)]
#[test]
fn a_terminal_started_through_an_alias_joins_the_real_worktree() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let proj = tmp.dir("proj");
    let inner = tmp.dir("proj/src");
    let alias = format!("{}/alias", tmp.dir("elsewhere"));
    std::os::unix::fs::symlink(&inner, &alias).unwrap();
    svc.add_project(&proj, None, true).unwrap();
    let admitted = svc.in_a_worktree(&alias).unwrap();
    assert_eq!(admitted.worktree.as_str(), proj);
    assert_eq!(admitted.dir.as_str(), inner);
    assert_eq!(svc.record_terminal(term(1, &alias)).unwrap().events.len(), 1);
    assert_eq!(svc.workspace().terminals[0].worktree.as_str(), proj);
}

/// M1.D7: `terminal.new` records belong to the deepest project worktree at or above their cwd; elsewhere their cwd
/// stands for the worktree. Either way the record is on disk when the call returns.
#[test]
fn recorded_terminals_join_the_worktree_they_started_in() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, ab, loose) = (tmp.dir("a"), tmp.dir("ab"), tmp.dir("loose"));
    svc.add_project(&a, None, true).unwrap();
    svc.add_project(&ab, None, true).unwrap();
    let inner = TempDir::child(&a, "src");
    let mut rec = term(1, &inner);
    rec.worktree = zookeepr_proto::model::EnvPath("ignored".into());
    let added = svc.record_terminal(rec).unwrap();
    assert!(matches!(&added.events[..], [ProjectEvent::Upsert { project }] if project.project.root.as_str() == a));
    assert!(svc.record_terminal(term(2, &ab)).unwrap().events.len() == 1);
    let unowned = svc.record_terminal(term(3, &loose)).unwrap();
    assert!(unowned.events.is_empty());
    let doc = json(&tmp.state());
    assert_eq!(ids_on_disk(&doc), ["t_00000001", "t_00000002", "t_00000003"]);
    let worktrees: Vec<&str> = doc["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["worktree"].as_str().unwrap())
        .collect();
    assert_eq!(worktrees, [a.as_str(), ab.as_str(), loose.as_str()]);
    assert_eq!(tab_order(&doc, 0), ["t_00000001"]);
    assert_eq!(tab_order(&doc, 1), ["t_00000002"]);
    assert_eq!(
        svc.record_terminal(term(3, &loose)).unwrap_err().code,
        ErrorCode::Conflict
    );
    assert_eq!(svc.record_terminal(term(1, &a)).unwrap_err().code, ErrorCode::Conflict);

    // Closing forgets the record durably, inside a project or not.
    assert!(svc.forget_terminal(&TermId::from_u32(3)).unwrap().events.is_empty());
    assert_eq!(svc.forget_terminal(&TermId::from_u32(1)).unwrap().events.len(), 1);
    let doc = json(&tmp.state());
    assert_eq!(ids_on_disk(&doc), ["t_00000002"]);
    assert!(tab_order(&doc, 0).is_empty());
    assert_eq!(
        svc.forget_terminal(&TermId::from_u32(3)).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// M1.D7: the last cwd and the user's title are cosmetic: debounced, written only when they change.
#[test]
fn terminal_cwd_and_title_are_debounced() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let loose = tmp.dir("loose");
    svc.record_terminal(term(1, &loose)).unwrap();
    let id = TermId::from_u32(1);
    assert!(svc.set_terminal_cwd(&id, "/srv").unwrap());
    assert!(svc.rename_terminal(&id, Some("logs")).unwrap());
    let doc = json(&tmp.state());
    assert_eq!(doc["terminals"][0]["last_cwd"], Value::Null, "not published yet");
    assert_eq!(doc["terminals"][0]["title_user"], Value::Null, "not published yet");
    assert!(svc.writer().wait_ms().is_some());
    svc.flush().unwrap();
    let doc = json(&tmp.state());
    assert_eq!(doc["terminals"][0]["last_cwd"], "/srv");
    assert_eq!(doc["terminals"][0]["title_user"], "logs");
    assert!(!svc.set_terminal_cwd(&id, "/srv").unwrap());
    assert!(!svc.rename_terminal(&id, Some("logs")).unwrap());
    assert_eq!(svc.writer().wait_ms(), None, "nothing changed, nothing pending");
    assert!(svc.rename_terminal(&id, None).unwrap());
    svc.flush().unwrap();
    assert_eq!(json(&tmp.state())["terminals"][0]["title_user"], Value::Null);
    let gone = TermId::from_u32(9);
    assert_eq!(
        svc.set_terminal_cwd(&gone, "/").unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
    assert_eq!(
        svc.rename_terminal(&gone, None).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// AC-PERSIST-28 (model part): `terminal.update {order}` moves a tab among its worktree's tabs only, clamped; a
/// project worktree's `tab_order` follows; the move is debounced.
#[test]
fn terminal_moves_stay_inside_their_worktree() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, loose) = (tmp.dir("a"), tmp.dir("loose"));
    svc.add_project(&a, None, true).unwrap();
    svc.record_terminal(term(1, &a)).unwrap();
    svc.record_terminal(term(3, &loose)).unwrap();
    svc.record_terminal(term(2, &a)).unwrap();
    svc.record_terminal(term(4, &loose)).unwrap();
    let ids = |svc: &Service<_>| -> Vec<u32> {
        let doc = serde_json::to_value(svc.workspace()).unwrap();
        ids_on_disk(&doc)
            .iter()
            .map(|id| u32::from_str_radix(&id[2..], 16).unwrap())
            .collect()
    };

    let moved = svc.move_terminal(&TermId::from_u32(2), 0).unwrap();
    assert!(moved.value);
    assert!(matches!(&moved.events[..], [ProjectEvent::Upsert { project }] if project.project.root.as_str() == a));
    assert_eq!(ids(&svc), [2, 3, 1, 4], "the worktree's slots are kept");
    assert_eq!(
        tab_order(&json(&tmp.state()), 0),
        ["t_00000001", "t_00000002"],
        "debounced"
    );
    svc.flush().unwrap();
    assert_eq!(tab_order(&json(&tmp.state()), 0), ["t_00000002", "t_00000001"]);

    let still = svc.move_terminal(&TermId::from_u32(2), 0).unwrap();
    assert!(!still.value && still.events.is_empty());
    assert_eq!(svc.writer().wait_ms(), None);
    assert!(svc.move_terminal(&TermId::from_u32(2), 99).unwrap().value);
    assert_eq!(ids(&svc), [1, 3, 2, 4], "clamped to the last slot");

    let unowned = svc.move_terminal(&TermId::from_u32(4), 0).unwrap();
    assert!(unowned.value && unowned.events.is_empty());
    assert_eq!(ids(&svc), [1, 4, 2, 3]);
    svc.flush().unwrap();
    assert_eq!(
        ids_on_disk(&json(&tmp.state())),
        ["t_00000001", "t_00000004", "t_00000002", "t_00000003"]
    );
    assert_eq!(
        svc.move_terminal(&TermId::from_u32(9), 0).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// AC-CLI-67: a tab goes behind the tabs of another worktree, on the disk at once, and nothing else of it changes.
#[test]
fn a_tab_moves_to_another_worktree() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, b) = (tmp.dir("a"), tmp.dir("b"));
    svc.add_project(&a, None, true).unwrap();
    svc.add_project(&b, None, true).unwrap();
    for (n, dir) in [(1, &a), (2, &a), (3, &b)] {
        svc.record_terminal(term(n, dir)).unwrap();
    }
    let to = EnvPath(b.clone());
    let moved = svc.move_to_worktree(&TermId::from_u32(1), &to).unwrap();
    assert_eq!(moved.events.len(), 2, "both projects");
    let doc = json(&tmp.state());
    assert_eq!(tab_order(&doc, 0), ["t_00000002"]);
    assert_eq!(tab_order(&doc, 1), ["t_00000003", "t_00000001"]);
    assert_eq!(ids_on_disk(&doc), ["t_00000002", "t_00000003", "t_00000001"]);
    let rec = &doc["terminals"][2];
    assert_eq!(
        (&rec["worktree"], &rec["start_cwd"]),
        (&Value::from(b), &Value::from(a))
    );

    assert!(
        svc.move_to_worktree(&TermId::from_u32(1), &to)
            .unwrap()
            .events
            .is_empty()
    );
    let nowhere = EnvPath(tmp.dir("nowhere"));
    assert_eq!(
        svc.move_to_worktree(&TermId::from_u32(1), &nowhere).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    assert_eq!(tab_order(&json(&tmp.state()), 1), ["t_00000003", "t_00000001"]);
}

/// AC-TABS-43: a pin moves the tab, and the project says so. AC-PERSIST-35: a tab that comes back is in the worktree it was
/// in, also when its shell stood in another folder.
#[test]
fn a_pinned_tab_moves_and_one_that_comes_back_is_where_it_was() {
    let tmp = TempDir::new();
    let mut svc = open(&tmp);
    let (a, b) = (tmp.dir("a"), tmp.dir("b"));
    for dir in [&a, &b] {
        svc.add_project(dir, None, true).unwrap();
    }
    for n in 1..=3 {
        svc.record_terminal(term(n, &a)).unwrap();
    }
    let pinned = svc
        .update_terminal(&TermId::from_u32(3), |rec| rec.pinned = true)
        .unwrap();
    assert!(matches!(&pinned.events[..], [ProjectEvent::Upsert { project }] if project.project.root.as_str() == a));
    assert_eq!(
        tab_order(&json(&tmp.state()), 0),
        ["t_00000003", "t_00000001", "t_00000002"]
    );
    let other = svc.update_terminal(&TermId::from_u32(3), |rec| rec.quiet = true);
    assert!(other.unwrap().events.is_empty());

    let mut back = term(4, &b);
    back.worktree = EnvPath(a.clone());
    back.pinned = true;
    svc.record_terminal(back).unwrap();
    assert_eq!(
        tab_order(&json(&tmp.state()), 0),
        ["t_00000003", "t_00000004", "t_00000001", "t_00000002"]
    );
}
