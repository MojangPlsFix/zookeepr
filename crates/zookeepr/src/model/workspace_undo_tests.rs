//! What was taken off the list comes back as it was.

use zookeepr_proto::workspace::Taken;

use super::*;
use crate::model::Choices;

/// AC-PROJ-42: a removed project is back where it stood with all the user gave it, its tabs noted in their order; once.
#[test]
fn a_removed_project_is_put_back_as_it_was() {
    let mut ws = posix();
    add(&mut ws, "/first");
    let repo = GitRoot {
        root: "/r".to_owned(),
        default_branch: None,
    };
    ws.add_git(&repo, None, counter(), no_links).unwrap();
    add(&mut ws, "/last");
    ws.sync_worktrees("r", &[listed("/r", "main"), listed("/w", "w")])
        .unwrap();
    ws.projects[1].alias = Some("Shop".to_owned());
    ws.projects[1].worktrees[1].alias = Some("Login".to_owned());
    for (id, worktree) in [(1, "/w"), (2, "/r"), (3, "/w"), (4, "/last")] {
        ws.add_terminal(term(id, worktree)).unwrap();
    }
    ws.move_tab(&TermId::from_u32(3), 0).unwrap();
    let mut before = ws.projects.clone();
    let id = before[1].id.as_str().to_owned();
    ws.remove("r", false).unwrap();
    assert!(ws.closed.is_empty(), "no closed tab as long as it is away");

    // An older closed tab makes no room for them, however few are kept.
    let few = ClosedLimits { tabs: 1, days: 7 };
    ws.add_terminal(term(9, "/first")).unwrap();
    ws.close_terminal(&TermId::from_u32(9), 400, few).unwrap();
    let (undone, events) = ws.undo_remove(&id, 500).unwrap();
    assert_eq!(undone.git_root.as_deref(), Some("/r"));
    let ids = |notes: &[ClosedRec]| notes.iter().map(|note| note.terminal.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&undone.tabs), [2, 3, 1].map(TermId::from_u32));
    assert_eq!(
        ids(&ws.closed),
        [9, 2, 3, 1].map(TermId::from_u32),
        "until they are open"
    );
    assert!(undone.tabs.iter().all(|note| note.closed_ms == 500));
    // One could not be opened, and another close had dropped it meanwhile.
    ws.closed.truncate(1);
    ws.settle_undone(undone.tabs[1..2].to_vec(), 500, ClosedLimits { tabs: 2, days: 7 });
    assert_eq!(ids(&ws.closed), [9, 3].map(TermId::from_u32));
    for worktree in &mut before[1].worktrees {
        worktree.tab_order.clear();
    }
    assert_eq!(ws.projects, before);
    let told = |event: &ProjectEvent| match event {
        ProjectEvent::Upsert { project } => project.project.id.as_str().to_owned(),
        ProjectEvent::UpsertWorktree { worktree } => worktree.path.0.clone(),
        other => panic!("{other:?}"),
    };
    let last = before[2].id.as_str().to_owned();
    assert_eq!(events.iter().map(told).collect::<Vec<_>>(), [&id, "/r", "/w", &last]);
    let again = ws.undo_remove(&id, 500).unwrap_err();
    assert_eq!(again.code, ErrorCode::ProjectNotFound);
}

#[test]
fn a_hidden_worktree_is_put_back_and_one_added_again_is_left_alone() {
    let mut ws = posix();
    let repo = GitRoot {
        root: "/r".to_owned(),
        default_branch: None,
    };
    ws.add_git(&repo, None, counter(), no_links).unwrap();
    ws.sync_worktrees("r", &[listed("/r", "main"), listed("/w", "w")])
        .unwrap();
    ws.add_terminal(term(1, "/w")).unwrap();
    let worktree = worktree_id(&EnvId::Native, &EnvPath("/w".into()));
    ws.set_worktree_hidden(worktree.as_str(), true).unwrap();
    let (undone, _) = ws.undo_remove(worktree.as_str(), 5).unwrap();
    assert_eq!((undone.git_root, undone.tabs.len()), (None, 1));
    assert_eq!(undone.tabs[0].terminal.id, TermId::from_u32(1));
    assert!(!ws.projects[0].worktrees[1].hidden);

    let id = ws.projects[0].id.as_str().to_owned();
    ws.remove("r", false).unwrap();
    add(&mut ws, "/r");
    let before = ws.clone();
    assert_eq!(ws.undo_remove(&id, 5).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(ws, before);
    // The last ten are kept.
    for n in 0..11 {
        add(&mut ws, &format!("/p{n}"));
    }
    let ids: Vec<String> = ws.projects[1..].iter().map(|p| p.id.as_str().to_owned()).collect();
    for id in &ids {
        ws.remove(id, false).unwrap();
    }
    assert_eq!(ws.undo_remove(&ids[0], 5).unwrap_err().code, ErrorCode::ProjectNotFound);
    assert!(ws.undo_remove(&ids[1], 5).is_ok());
}

/// AC-PROJ-42: its name went to another project meanwhile; two of one name could not be told apart.
#[test]
fn a_project_that_comes_back_has_a_name_of_its_own() {
    let mut ws = posix();
    add(&mut ws, "/first");
    let id = add(&mut ws, "/a/zoo").project.project.id;
    ws.remove(id.as_str(), false).unwrap();
    ws.add_folder("/b/zoo", None, || 7, no_links).unwrap();
    let (_, events) = ws.undo_remove(id.as_str(), 5).unwrap();
    assert_eq!(
        ws.projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["first", "zoo-2", "zoo"]
    );
    let told =
        |event: &ProjectEvent| matches!(event, ProjectEvent::Upsert { project } if project.project.name == "zoo-2");
    assert!(events.iter().any(told));
}

/// AC-PROJ-42: what is told of a removal, and its tabs among the closed ones until they are open again.
#[test]
fn a_removal_is_told_with_its_tabs() {
    let mut ws = posix();
    add(&mut ws, "/stays");
    let repo = GitRoot {
        root: "/r".to_owned(),
        default_branch: None,
    };
    ws.add_git(&repo, None, counter(), no_links).unwrap();
    ws.sync_worktrees("r", &[listed("/r", "main"), listed("/w/login", "login")])
        .unwrap();
    for (id, worktree) in [(1, "/stays"), (2, "/w/login"), (3, "/r")] {
        ws.add_terminal(term(id, worktree)).unwrap();
    }
    let limits = ClosedLimits { tabs: 1, days: 7 };
    ws.close_terminal(&TermId::from_u32(1), 100, limits).unwrap();
    let told = |ws: &Workspace| {
        let taken = ws.taken_off(Some(TermId::from_u32(2))).expect("a removal");
        (taken.what, taken.name, taken.tabs, taken.by)
    };
    let by = Some(TermId::from_u32(2));

    ws.create_group("r", "Later", Choices::default(), |_| true).unwrap();
    ws.remove_group("r", "Later").unwrap();
    assert_eq!(told(&ws), (Taken::Group, "Later".to_owned(), 0, by.clone()));
    let worktree = worktree_id(&EnvId::Native, &EnvPath("/w/login".into()));
    ws.set_worktree_hidden(worktree.as_str(), true).unwrap();
    ws.settle_removal(200, Vec::new());
    assert_eq!(told(&ws), (Taken::Worktree, "login".to_owned(), 1, by.clone()));
    assert!(!ws.listed().contains(&EnvPath("/w/login".into())));
    ws.projects[1].alias = Some("Shop / new".to_owned());
    ws.remove("r", false).unwrap();
    ws.settle_removal(300, Vec::new());
    assert_eq!(told(&ws), (Taken::Project, "Shop / new".to_owned(), 1, by));
    assert_eq!(ws.listed().len(), 1);

    // Beside the closed ones, of which one is kept, in the order they went.
    let notes = |ws: &Workspace| {
        let notes = ws.closed_notes(400, limits);
        notes
            .iter()
            .map(|note| (note.terminal.id.clone(), note.closed_ms))
            .collect::<Vec<_>>()
    };
    let [one, two, three] = [1, 2, 3].map(TermId::from_u32);
    assert_eq!(
        notes(&ws),
        [(one.clone(), 100), (two.clone(), 200), (three.clone(), 300)]
    );
    ws.forget_note(&two);
    ws.forget_note(&one);
    assert_eq!(notes(&ws), [(three, 300)]);
}
