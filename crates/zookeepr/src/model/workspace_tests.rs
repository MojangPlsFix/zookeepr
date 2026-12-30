use zookeepr_proto::ids::WorktreeId;
use zookeepr_proto::model::{Creator, TermKind, TermState};

use super::*;
use crate::model::{Head, Listed, Undone};

/// A filesystem without symlinks: nothing has a known physical spelling.
fn no_links(_: &str) -> Option<String> {
    None
}

fn counter() -> impl FnMut() -> u32 {
    let mut n = 0;
    move || {
        n += 1;
        n
    }
}

fn posix() -> Workspace {
    Workspace::new(EnvId::Native, false)
}

fn windows() -> Workspace {
    Workspace::new(EnvId::Native, true)
}

fn add(ws: &mut Workspace, path: &str) -> AddOutcome {
    ws.add_folder(path, None, counter_from(ws), no_links).expect("add")
}

/// Ids that cannot collide with the ones already in `ws`.
fn counter_from(ws: &Workspace) -> impl FnMut() -> u32 + use<> {
    let mut n = 1000 + u32::try_from(ws.projects.len()).unwrap();
    move || {
        n += 1;
        n
    }
}

fn term(id: u32, worktree: &str) -> TerminalRec {
    TerminalRec {
        line_unfinished: None,
        id: TermId::from_u32(id),
        worktree: EnvPath(worktree.to_owned()),
        kind: TermKind::Shell,
        argv: vec!["sh".to_owned()],
        start_cwd: EnvPath(worktree.to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state: TermState::Running,
        status: Default::default(),
        created_by: Creator::App,
        pid_start: None,
        retry: None,
        session_ambiguous: false,
        quiet: false,
        unread_hold: false,
        typed_agent: None,
        pinned: false,
        pinned_here: false,
        style: Default::default(),
    }
}

fn names(ws: &Workspace) -> Vec<&str> {
    ws.projects.iter().map(|p| p.name.as_str()).collect()
}

fn orders(ws: &Workspace) -> Vec<u32> {
    ws.projects.iter().map(|p| p.order).collect()
}

#[test]
fn add_returns_folder_project_with_one_worktree() {
    let mut ws = posix();
    let out = ws.add_folder("/tmp/notes/", None, counter(), no_links).unwrap();
    assert!(out.created);
    let p = &out.project.project;
    assert_eq!(out.project.env, EnvId::Native);
    assert_eq!(p.id, ProjectId::from_u32(1));
    assert_eq!(p.name, "notes");
    assert_eq!(p.root.as_str(), "/tmp/notes");
    assert_eq!(p.kind, ProjectKind::Folder);
    assert_eq!(p.order, 0);
    assert_eq!(p.worktrees.len(), 1);
    assert_eq!(p.worktrees[0].path, p.root);
    assert!(p.worktrees[0].tab_order.is_empty());
    assert_eq!(p.default_branch, None);
    let main = ws.worktrees(Some("notes")).unwrap().remove(0);
    assert_eq!(
        out.events,
        vec![
            ProjectEvent::Upsert {
                project: Box::new(out.project.clone())
            },
            ProjectEvent::UpsertWorktree {
                worktree: Box::new(main)
            }
        ]
    );
    assert_eq!(ws.list(), vec![out.project]);
}

#[test]
fn git_project_starts_with_its_main_checkout() {
    let mut ws = posix();
    let repo = GitRoot {
        root: "/src/app/".to_owned(),
        default_branch: Some("main".to_owned()),
    };
    let out = ws.add_git(&repo, None, counter(), no_links).unwrap();
    let p = &out.project.project;
    assert!(out.created);
    assert_eq!(
        (p.kind, p.name.as_str(), p.root.as_str(), p.default_branch.as_deref()),
        (ProjectKind::Git, "app", "/src/app", Some("main"))
    );
    assert_eq!(p.worktrees.len(), 1);
    assert_eq!(p.worktrees[0].path, p.root);
    assert_eq!(out.events.len(), 2);
    let again = ws.add_git(&repo, Some("x"), counter(), no_links).unwrap();
    assert!(!again.created && again.events.is_empty());
    assert_eq!(again.project, out.project);
    let bad = GitRoot {
        root: "rel".to_owned(),
        default_branch: None,
    };
    assert_eq!(
        ws.add_git(&bad, None, counter(), no_links).unwrap_err().code,
        ErrorCode::BadRequest
    );
    assert_eq!(ws.projects.len(), 1);
}

/// `/link` is a symlink to `/src/app`; `/gone` cannot be resolved.
fn links(path: &str) -> Option<String> {
    match path {
        "/link" | "/src/app" => Some("/src/app".to_owned()),
        "/gone" => None,
        other => Some(other.to_owned()),
    }
}

#[test]
fn the_same_physical_place_is_the_same_project() {
    let mut ws = posix();
    let first = ws.add_folder("/src/app", None, counter(), links).unwrap();
    let via_link = ws.add_folder("/link", Some("other"), counter_from(&ws), links).unwrap();
    assert!(!via_link.created);
    assert!(via_link.events.is_empty());
    assert_eq!(via_link.project, first.project);
    assert_eq!(via_link.project.project.root.as_str(), "/src/app");
    // Unresolvable places only match by spelling.
    assert!(ws.add_folder("/gone", None, counter_from(&ws), links).unwrap().created);
    assert!(ws.add_folder("/other", None, counter_from(&ws), links).unwrap().created);
    assert_eq!(ws.projects.len(), 3);
}

#[test]
fn a_linked_worktree_place_belongs_to_its_project() {
    let mut ws = posix();
    let repo = GitRoot {
        root: "/src/app".to_owned(),
        default_branch: None,
    };
    let app = ws.add_git(&repo, None, counter(), no_links).unwrap().project.project.id;
    ws.sync_worktrees("app", &[listed("/src/app", "main"), listed("/wt/feat", "feat")])
        .unwrap();
    let out = ws.add_folder("/wt/feat", None, counter_from(&ws), no_links).unwrap();
    assert!(!out.created);
    assert_eq!(out.project.project.id, app);
    // Physically: a link to the linked worktree.
    let to_feat = |p: &str| Some(if p == "/l" { "/wt/feat" } else { p }.to_owned());
    let out = ws.add_folder("/l", None, counter_from(&ws), to_feat).unwrap();
    assert!(!out.created);
    assert_eq!(out.project.project.id, app);
}

fn listed(path: &str, branch: &str) -> Listed {
    Listed {
        path: path.to_owned(),
        head: Head::Branch(branch.to_owned()),
        locked: None,
        prunable: None,
    }
}

#[test]
fn add_is_idempotent_on_root_without_events() {
    let mut ws = posix();
    let first = add(&mut ws, "/a/notes");
    let again = ws
        .add_folder("/a//notes/./", Some("other"), counter(), no_links)
        .unwrap();
    assert!(!again.created);
    assert!(again.events.is_empty());
    assert_eq!(again.project, first.project);
    assert_eq!(ws.projects.len(), 1);
    assert_eq!(ws.projects[0].name, "notes");
}

#[test]
fn posix_dedupe_is_case_sensitive() {
    let mut ws = posix();
    add(&mut ws, "/a/App");
    let other = add(&mut ws, "/a/app");
    assert!(other.created);
    assert_eq!(ws.projects.len(), 2);
}

#[test]
fn windows_dedupe_ignores_case_and_separators_and_keeps_first_spelling() {
    let mut ws = windows();
    let first = add(&mut ws, "C:\\src\\app");
    let again = add(&mut ws, "c:/SRC/App\\");
    assert!(!again.created);
    assert_eq!(again.project.project.id, first.project.project.id);
    assert_eq!(again.project.project.root.as_str(), "C:\\src\\app");
    assert_eq!(ws.projects.len(), 1);
}

#[test]
fn dedupe_is_per_environment() {
    let mut native = posix();
    let mut wsl = Workspace::new(EnvId::Wsl("U".into()), true);
    add(&mut native, "/a/x");
    let out = add(&mut wsl, "/a/x");
    assert_eq!(out.project.env, EnvId::Wsl("U".into()));
    assert_eq!(out.project.project.root.as_str(), "/a/x");
}

#[test]
fn wsl_refuses_windows_paths() {
    let mut wsl = Workspace::new(EnvId::Wsl("U".into()), true);
    for bad in ["C:\\a", "\\\\wsl$\\U\\home", "rel/path", ""] {
        let err = wsl.add_folder(bad, None, counter(), no_links).unwrap_err();
        assert_eq!(err.code, ErrorCode::BadRequest, "{bad:?}");
    }
    assert!(wsl.projects.is_empty());
}

#[test]
fn relative_path_is_bad_request_with_hint() {
    let err = posix().add_folder("notes", None, counter(), no_links).unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    assert!(err.hint.unwrap().contains("native"));
}

#[test]
fn names_are_unique_and_not_reused() {
    let mut ws = posix();
    for dir in ["a", "b", "c"] {
        add(&mut ws, &format!("/{dir}/app"));
    }
    assert_eq!(names(&ws), ["app", "app-2", "app-3"]);
    ws.remove("app", false).unwrap();
    assert_eq!(names(&ws), ["app-2", "app-3"]);
    add(&mut ws, "/d/app");
    assert_eq!(names(&ws), ["app-2", "app-3", "app-4"]);
}

#[test]
fn explicit_name_is_validated_trimmed_and_uniquified() {
    let mut ws = posix();
    let out = ws.add_folder("/a/x", Some("  mine "), counter(), no_links).unwrap();
    assert_eq!(out.project.project.name, "mine");
    let clash = ws
        .add_folder("/b/y", Some("mine"), counter_from(&ws.clone()), no_links)
        .unwrap();
    assert_eq!(clash.project.project.name, "mine-2");
    for bad in ["", "  ", "a\nb"] {
        let err = ws.add_folder("/c/z", Some(bad), counter(), no_links).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidName);
    }
    assert_eq!(ws.projects.len(), 2);
}

#[test]
fn root_directory_gets_a_name() {
    let mut ws = posix();
    assert_eq!(add(&mut ws, "/").project.project.name, "root");
}

#[test]
fn id_collisions_draw_again() {
    let mut ws = posix();
    add(&mut ws, "/a"); // takes id 1001
    let mut bits = [1001u32, 1001, 77].into_iter();
    let out = ws.add_folder("/b", None, || bits.next().unwrap(), no_links).unwrap();
    assert_eq!(out.project.project.id, ProjectId::from_u32(77));
}

#[test]
fn order_follows_insertion() {
    let mut ws = posix();
    for dir in ["a", "b", "c"] {
        add(&mut ws, &format!("/{dir}"));
    }
    assert_eq!(orders(&ws), [0, 1, 2]);
    assert_eq!(
        ws.list().iter().map(|v| v.project.name.as_str()).collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
}

#[test]
fn resolve_by_id_or_name() {
    let mut ws = posix();
    add(&mut ws, "/a");
    let b = add(&mut ws, "/b");
    assert_eq!(ws.resolve("b").unwrap(), 1);
    assert_eq!(ws.resolve(b.project.project.id.as_str()).unwrap(), 1);
    assert_eq!(ws.resolve("a").unwrap(), 0);
    assert_eq!(ws.resolve("nope").unwrap_err().code, ErrorCode::ProjectNotFound);
    // AC-CLI-13: an alias names a project too; a reference naming several is ambiguous, ids in the hint.
    let c = add(&mut ws, "/c");
    ws.projects[2].alias = Some("Core".into());
    assert_eq!(ws.resolve("Core").unwrap(), 2);
    assert_eq!(ws.resolve("c").unwrap(), 2);
    ws.projects[1].alias = Some("a".into());
    let amb = ws.resolve("a").unwrap_err();
    assert_eq!(amb.code, ErrorCode::Ambiguous);
    let ids = [ws.projects[0].id.as_str(), b.project.project.id.as_str()];
    assert_eq!(amb.hint.as_deref(), Some(ids.join(", ").as_str()));
    assert_eq!(ws.resolve(c.project.project.id.as_str()).unwrap(), 2);
}

#[test]
fn remove_emits_remove_then_renumbers_followers() {
    let mut ws = posix();
    let a = add(&mut ws, "/a").project.project.id;
    add(&mut ws, "/b");
    add(&mut ws, "/c");
    let out = ws.remove("a", false).unwrap();
    assert!(out.terminals_closed.is_empty());
    assert_eq!(out.events.len(), 4);
    assert_eq!(
        out.events[0],
        ProjectEvent::RemoveWorktree {
            id: worktree_id(&EnvId::Native, &EnvPath("/a".into()))
        }
    );
    assert_eq!(out.events[1], ProjectEvent::Remove { id: a });
    for (event, (name, order)) in out.events[2..].iter().zip([("b", 0), ("c", 1)]) {
        let ProjectEvent::Upsert { project } = event else {
            panic!("{event:?}")
        };
        assert_eq!((project.project.name.as_str(), project.project.order), (name, order));
    }
    assert_eq!(orders(&ws), [0, 1]);
}

#[test]
fn remove_last_project_emits_only_remove() {
    let mut ws = posix();
    add(&mut ws, "/a");
    add(&mut ws, "/b");
    let out = ws.remove("b", false).unwrap();
    assert_eq!(out.events.len(), 2);
    assert!(matches!(out.events[1], ProjectEvent::Remove { .. }));
}

#[test]
fn remove_forgets_every_worktree_and_its_facts() {
    let mut ws = posix();
    let repo = GitRoot {
        root: "/r".to_owned(),
        default_branch: None,
    };
    ws.add_git(&repo, None, counter(), no_links).unwrap();
    add(&mut ws, "/keep");
    ws.sync_worktrees("r", &[listed("/r", "main"), listed("/w", "w")])
        .unwrap();
    ws.add_terminal(term(1, "/w")).unwrap();
    let out = ws.remove("r", false).unwrap();
    let id = |p: &str| worktree_id(&EnvId::Native, &EnvPath(p.into()));
    assert_eq!(
        out.events[..2],
        [
            ProjectEvent::RemoveWorktree { id: id("/r") },
            ProjectEvent::RemoveWorktree { id: id("/w") }
        ]
    );
    assert_eq!(out.terminals_closed, [TermId::from_u32(1)]);
    assert!(ws.facts.is_empty());
}

#[test]
fn remove_unknown_changes_nothing() {
    let mut ws = posix();
    add(&mut ws, "/a");
    let before = ws.clone();
    assert_eq!(ws.remove("zzz", false).unwrap_err().code, ErrorCode::ProjectNotFound);
    assert_eq!(ws, before);
}

/// AC-PROJ-10: an agent working or waiting in any of the project's worktrees refuses its removal, unless forced.
#[test]
fn remove_is_refused_while_an_agent_in_any_worktree_is_busy() {
    let mut ws = posix();
    let repo = GitRoot {
        root: "/r".to_owned(),
        default_branch: None,
    };
    ws.add_git(&repo, None, counter(), no_links).unwrap();
    ws.sync_worktrees("r", &[listed("/r", "main"), listed("/w", "w")])
        .unwrap();
    ws.add_terminal(term(1, "/r")).unwrap();
    let mut busy = term(2, "/w");
    busy.status.word = Some(zookeepr_proto::model::Word::Blocked);
    ws.add_terminal(busy).unwrap();
    let before = ws.clone();
    assert_eq!(ws.remove("r", false).unwrap_err().code, ErrorCode::Busy);
    assert_eq!(ws, before);
    let out = ws.remove("r", true).unwrap();
    assert_eq!(out.terminals_closed, [TermId::from_u32(1), TermId::from_u32(2)]);
}

#[test]
fn remove_closes_only_its_own_terminals() {
    let mut ws = posix();
    add(&mut ws, "/a");
    add(&mut ws, "/b");
    ws.add_terminal(term(1, "/a")).unwrap();
    ws.add_terminal(term(2, "/b")).unwrap();
    ws.add_terminal(term(3, "/a")).unwrap();
    let out = ws.remove("a", false).unwrap();
    assert_eq!(out.terminals_closed, vec![TermId::from_u32(1), TermId::from_u32(3)]);
    assert_eq!(ws.terminals.len(), 1);
    assert_eq!(ws.terminals[0].id, TermId::from_u32(2));
}

const LIMITS: ClosedLimits = ClosedLimits { tabs: 9, days: 7 };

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

    let (undone, events) = ws.undo_remove(&id, 500, LIMITS).unwrap();
    assert_eq!(undone.git_root.as_deref(), Some("/r"));
    assert_eq!(undone.tabs, [2, 3, 1].map(TermId::from_u32));
    assert_eq!(
        ws.closed.iter().map(|note| note.closed_ms).collect::<Vec<_>>(),
        [500; 3]
    );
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
    let again = ws.undo_remove(&id, 500, LIMITS).unwrap_err();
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
    let (undone, _) = ws.undo_remove(worktree.as_str(), 5, LIMITS).unwrap();
    assert_eq!(
        undone,
        Undone {
            git_root: None,
            tabs: vec![TermId::from_u32(1)]
        }
    );
    assert!(!ws.projects[0].worktrees[1].hidden);

    let id = ws.projects[0].id.as_str().to_owned();
    ws.remove("r", false).unwrap();
    add(&mut ws, "/r");
    let before = ws.clone();
    assert_eq!(ws.undo_remove(&id, 5, LIMITS).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(ws, before);
    // The last ten are kept.
    for n in 0..11 {
        add(&mut ws, &format!("/p{n}"));
    }
    let ids: Vec<String> = ws.projects[1..].iter().map(|p| p.id.as_str().to_owned()).collect();
    for id in &ids {
        ws.remove(id, false).unwrap();
    }
    assert_eq!(
        ws.undo_remove(&ids[0], 5, LIMITS).unwrap_err().code,
        ErrorCode::ProjectNotFound
    );
    assert!(ws.undo_remove(&ids[1], 5, LIMITS).is_ok());
}

#[test]
fn update_moves_and_renumbers() {
    let mut ws = posix();
    for dir in ["a", "b", "c", "d"] {
        add(&mut ws, &format!("/{dir}"));
    }
    let events = ws.update_order("d", 1).unwrap();
    assert_eq!(names(&ws), ["a", "d", "b", "c"]);
    assert_eq!(orders(&ws), [0, 1, 2, 3]);
    let changed: Vec<&str> = events
        .iter()
        .map(|e| match e {
            ProjectEvent::Upsert { project } => project.project.name.as_str(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(changed, ["d", "b", "c"]);
}

#[test]
fn update_forward_clamps_and_noop_is_silent() {
    let mut ws = posix();
    for dir in ["a", "b", "c"] {
        add(&mut ws, &format!("/{dir}"));
    }
    ws.update_order("a", 99).unwrap();
    assert_eq!(names(&ws), ["b", "c", "a"]);
    assert_eq!(orders(&ws), [0, 1, 2]);
    assert!(ws.update_order("a", 2).unwrap().is_empty());
    assert!(ws.update_order("b", 0).unwrap().is_empty());
    assert_eq!(ws.update_order("x", 0).unwrap_err().code, ErrorCode::ProjectNotFound);
    ws.update_order("a", 0).unwrap();
    assert_eq!(names(&ws), ["a", "b", "c"]);
    ws.update_order("b", u32::MAX).unwrap();
    assert_eq!(names(&ws), ["a", "c", "b"]);
}

#[test]
fn implicit_worktree_is_main_with_stable_id() {
    let mut ws = posix();
    let p = add(&mut ws, "/a/notes").project.project;
    let wts = ws.worktrees(Some("notes")).unwrap();
    assert_eq!(wts.len(), 1);
    assert!(wts[0].main);
    assert_eq!(wts[0].project, p.id);
    assert_eq!(wts[0].path, p.root);
    assert_eq!(wts[0].id, worktree_id(&EnvId::Native, &p.root));
    assert_eq!(ws.resolve_worktree(wts[0].id.as_str()).unwrap(), (0, 0));
    assert_eq!(
        ws.resolve_worktree(WorktreeId::from_u32(1).as_str()).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    assert_eq!(ws.worktrees(Some("zz")).unwrap_err().code, ErrorCode::ProjectNotFound);
}

#[test]
fn terminals_append_to_tab_order_and_emit_owner_upsert() {
    let mut ws = posix();
    add(&mut ws, "/a");
    let events = ws.add_terminal(term(1, "/a")).unwrap();
    ws.add_terminal(term(2, "/a")).unwrap();
    let ProjectEvent::Upsert { project } = &events[0] else {
        panic!()
    };
    assert_eq!(project.project.worktrees[0].tab_order, vec![TermId::from_u32(1)]);
    assert_eq!(
        ws.projects[0].worktrees[0].tab_order,
        vec![TermId::from_u32(1), TermId::from_u32(2)]
    );
    assert_eq!(ws.terminals.len(), 2);
}

#[test]
fn terminal_needs_a_worktree_and_a_fresh_id() {
    let mut ws = posix();
    add(&mut ws, "/a");
    assert_eq!(
        ws.add_terminal(term(1, "/zzz")).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    ws.add_terminal(term(1, "/a")).unwrap();
    assert_eq!(ws.add_terminal(term(1, "/a")).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(ws.terminals.len(), 1);
    assert_eq!(ws.projects[0].worktrees[0].tab_order.len(), 1);
}

#[test]
fn closing_a_tab_keeps_the_rest_of_the_order() {
    let mut ws = posix();
    add(&mut ws, "/a");
    for n in 1..=3 {
        ws.add_terminal(term(n, "/a")).unwrap();
    }
    let events = ws.remove_terminal(&TermId::from_u32(2)).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        ws.projects[0].worktrees[0].tab_order,
        vec![TermId::from_u32(1), TermId::from_u32(3)]
    );
    assert_eq!(ws.terminals.len(), 2);
    assert_eq!(
        ws.remove_terminal(&TermId::from_u32(2)).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

#[test]
fn move_tab_reorders_clamps_and_noop_is_silent() {
    let mut ws = posix();
    add(&mut ws, "/a");
    for n in 1..=3 {
        ws.add_terminal(term(n, "/a")).unwrap();
    }
    let order = |ws: &Workspace| -> Vec<TermId> { ws.projects[0].worktrees[0].tab_order.clone() };
    let t = TermId::from_u32;
    assert_eq!(ws.move_tab(&t(3), 0).unwrap().len(), 1);
    assert_eq!(order(&ws), [t(3), t(1), t(2)]);
    assert!(ws.move_tab(&t(3), 0).unwrap().is_empty());
    ws.move_tab(&t(3), 99).unwrap();
    assert_eq!(order(&ws), [t(1), t(2), t(3)]);
    assert!(ws.move_tab(&t(3), 99).unwrap().is_empty());
    ws.move_tab(&t(1), 1).unwrap();
    assert_eq!(order(&ws), [t(2), t(1), t(3)]);
    assert_eq!(ws.move_tab(&t(9), 0).unwrap_err().code, ErrorCode::TerminalNotFound);
}

/// AC-TABS-43: the pinned ones stand first however a tab comes, moves or returns, in the list and in the project alike.
#[test]
fn pinned_tabs_stand_first_whatever_comes_or_moves() {
    let mut ws = posix();
    add(&mut ws, "/a");
    add(&mut ws, "/b");
    let t = TermId::from_u32;
    let order = |ws: &Workspace, p: usize| -> Vec<TermId> {
        let meta = &ws.projects[p].worktrees[0];
        let list = ws.terminals.iter().filter(|rec| rec.worktree == meta.path);
        assert_eq!(meta.tab_order, list.map(|rec| rec.id.clone()).collect::<Vec<_>>());
        meta.tab_order.clone()
    };
    let new = |id: u32, worktree: &str, pinned: bool| TerminalRec {
        pinned,
        ..term(id, worktree)
    };
    for (id, pinned) in [(1, false), (2, false), (3, true), (4, false), (5, true)] {
        ws.add_terminal(new(id, "/a", pinned)).unwrap();
    }
    ws.add_terminal(new(6, "/b", false)).unwrap();
    assert_eq!(order(&ws, 0), [3, 5, 1, 2, 4].map(t), "a new one, or one opened again");
    // To a place on the other side it goes as far as it may.
    ws.move_tab(&t(4), 0).unwrap();
    assert_eq!(order(&ws, 0), [3, 5, 4, 1, 2].map(t));
    ws.move_tab(&t(3), 9).unwrap();
    assert_eq!(order(&ws, 0), [5, 3, 4, 1, 2].map(t));
    assert!(ws.move_tab(&t(3), 4).unwrap().is_empty(), "it is there");
    // To another worktree, pinned or not.
    for (id, there) in [(5, [5, 6].as_slice()), (3, &[5, 3, 6]), (4, &[5, 3, 6, 4])] {
        ws.move_to_worktree(&t(id), &EnvPath("/b".to_owned())).unwrap();
        assert_eq!(order(&ws, 1), there.iter().map(|id| t(*id)).collect::<Vec<_>>());
    }
    assert_eq!(order(&ws, 0), [1, 2].map(t));
}

#[test]
fn tabs_follow_tab_order_then_unordered_records() {
    let mut ws = posix();
    add(&mut ws, "/a");
    add(&mut ws, "/b");
    for (n, wt) in [(1, "/a"), (2, "/a"), (3, "/b"), (4, "/a")] {
        ws.add_terminal(term(n, wt)).unwrap();
    }
    let t = TermId::from_u32;
    ws.move_tab(&t(4), 0).unwrap();
    let ids = |ws: &Workspace, p: &str| -> Vec<TermId> { ws.tabs(p).unwrap().iter().map(|r| r.id.clone()).collect() };
    assert_eq!(ids(&ws, "a"), [t(4), t(1), t(2)]);
    assert_eq!(ids(&ws, "b"), [t(3)]);
    // A record missing from the order (hand-edited file) still shows, after the ordered ones.
    ws.projects[0].worktrees[0].tab_order.retain(|id| *id != t(1));
    assert_eq!(ids(&ws, "a"), [t(4), t(2), t(1)]);
    assert_eq!(ws.tabs("zz").unwrap_err().code, ErrorCode::ProjectNotFound);
}

#[test]
fn document_shape_matches_plan() {
    let mut ws = Workspace::new(EnvId::Wsl("Ubuntu".into()), false);
    add(&mut ws, "/home/u/notes");
    ws.add_terminal(term(0x7a01c3e2, "/home/u/notes")).unwrap();
    let json = serde_json::to_value(&ws).unwrap();
    assert_eq!(json["version"], 3);
    assert_eq!(json["env"], "wsl:Ubuntu");
    assert!(json.get("windows_host").is_none());
    let p = &json["projects"][0];
    assert_eq!(p["kind"], "folder");
    assert_eq!(p["root"], "/home/u/notes");
    assert_eq!(p["order"], 0);
    assert_eq!(p["worktrees"][0]["tab_order"][0], "t_7a01c3e2");
    assert_eq!(json["terminals"][0]["worktree"], "/home/u/notes");
    let back: Workspace = serde_json::from_value(json).unwrap();
    assert_eq!(back.projects, ws.projects);
    assert_eq!(back.terminals, ws.terminals);
}

#[test]
fn adopt_rebinds_environment_and_syntax() {
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.version = 0;
    ws.adopt(EnvId::Wsl("U".into()), true);
    assert_eq!(ws.env, EnvId::Wsl("U".into()));
    assert_eq!(ws.version, VERSION);
    // Native-Windows would accept `C:\x`; the adopted WSL env must not.
    assert!(ws.normalize_path("C:\\x").is_err());
    let mut native = Workspace::new(EnvId::Wsl("U".into()), false);
    native.adopt(EnvId::Native, true);
    assert_eq!(native.normalize_path("c:/x").unwrap().as_str(), "C:\\x");
}

#[test]
fn typed_paths_resolve_against_the_home_folder() {
    let mut ws = posix();
    assert!(ws.home().is_empty(), "unknown until set");
    assert!(
        ws.resolve_path("app", no_links)
            .unwrap_err()
            .message
            .contains("home folder")
    );
    assert_eq!(ws.resolve_path("/srv/app/", no_links).unwrap().as_str(), "/srv/app");
    ws.set_home("/home/u/");
    assert_eq!(ws.home(), "/home/u", "cleaned");
    for (typed, want) in [
        ("app", "/home/u/app"),
        ("~/a/../b", "/home/u/b"),
        ("~", "/home/u"),
        ("", "/home/u"),
    ] {
        assert_eq!(ws.resolve_path(typed, no_links).unwrap().as_str(), want, "{typed:?}");
    }
    let err = ws.resolve_path("C:\\app", no_links).unwrap_err();
    assert_eq!(err.code, ErrorCode::BadRequest);
    assert!(err.message.contains("Windows path"), "{}", err.message);
    // A home that is no absolute path is no home.
    ws.set_home("relative/home");
    assert!(ws.home().is_empty());
    ws.set_home("C:\\Users\\u");
    assert!(ws.home().is_empty(), "a Windows path is no Linux home");

    let mut win = windows();
    win.set_home("c:/Users/u");
    assert_eq!(win.home(), "C:\\Users\\u");
    for (typed, want) in [
        ("src/app", "C:\\Users\\u\\src\\app"),
        ("~\\x", "C:\\Users\\u\\x"),
        ("d:/x", "D:\\x"),
        ("", "C:\\Users\\u"),
    ] {
        assert_eq!(win.resolve_path(typed, no_links).unwrap().as_str(), want, "{typed:?}");
    }
    assert!(win.resolve_path("\\x", no_links).is_err());
}

/// A filesystem where `/p/link` is a symlink to `/q/real` and `/p/in` one to `/p/app/sub`.
fn fs_links(path: &str) -> Option<String> {
    match path {
        "/p/link" => Some("/q/real".to_owned()),
        "/p/in" => Some("/p/app/sub".to_owned()),
        "/p" | "/q" | "/q/real" | "/p/app" | "/p/app/sub" => Some(path.to_owned()),
        _ => None,
    }
}

#[test]
fn dotdot_after_a_symlink_names_the_parent_of_its_target() {
    let mut ws = posix();
    ws.set_home("/home/u");
    for (typed, want) in [
        ("/p/link/..", "/q"),
        ("/p/link/../x", "/q/x"),
        ("/p/link/../link/..", "/q"),
        ("/p/a/../b", "/p/b"),
        ("/p/link", "/p/link"),
        ("/p/gone/../x", "/p/x"),
    ] {
        assert_eq!(ws.resolve_path(typed, fs_links).unwrap().as_str(), want, "{typed:?}");
    }
}

#[test]
fn a_worktree_holds_a_directory_by_its_real_location() {
    let mut ws = posix();
    add(&mut ws, "/p/app");
    assert!(ws.in_a_worktree("/p/app/sub", fs_links).is_some());
    assert!(
        ws.in_a_worktree("/p/in", fs_links).is_some(),
        "a link inside the project that stays inside"
    );
    assert!(
        ws.in_a_worktree("/p/link", fs_links).is_none(),
        "a link out of the project"
    );
    assert!(
        ws.in_a_worktree("/p/app/new", no_links).is_some(),
        "an unresolvable directory is judged by its spelling"
    );
    assert!(ws.in_a_worktree("/p/application", no_links).is_none());
}

/// `link/..` is the parent of the link's target, as the PTY's chdir finds it: outside the project here.
#[test]
fn admission_resolves_dotdot_after_a_link_physically() {
    let mut ws = posix();
    add(&mut ws, "/p");
    let links = |path: &str| match path {
        "/p/link/.." => Some("/outside".to_owned()),
        "/p" => Some("/p".to_owned()),
        _ => None,
    };
    assert_eq!(ws.in_a_worktree("/p/link/..", links), None);
}

/// A directory reached through an alias from outside is owned by the worktree it really lies in, and starts at
/// its real location.
#[test]
fn admission_names_the_worktree_an_alias_reaches() {
    let mut ws = posix();
    add(&mut ws, "/p/app");
    add(&mut ws, "/p/app/inner");
    let links = |path: &str| match path {
        "/alias" => Some("/p/app/inner/src".to_owned()),
        "/p/app" | "/p/app/inner" => Some(path.to_owned()),
        _ => None,
    };
    let admitted = ws.in_a_worktree("/alias", links).unwrap();
    assert_eq!(admitted.worktree.as_str(), "/p/app/inner");
    assert_eq!(admitted.dir.as_str(), "/p/app/inner/src");
}

#[test]
fn a_backslash_is_no_separator_in_a_linux_environment() {
    let mut ws = posix();
    add(&mut ws, "/src/repo");
    assert!(ws.in_a_worktree("/src/repo\\other", no_links).is_none());
    assert!(ws.in_a_worktree("/src/repo/other", no_links).is_some());
}

#[test]
fn windows_directories_hold_regardless_of_spelling_case() {
    let mut ws = windows();
    add(&mut ws, "C:\\Src\\Repo");
    assert!(ws.in_a_worktree("c:/src/REPO/sub", no_links).is_some());
    assert!(ws.in_a_worktree("C:\\SRC\\repo", no_links).is_some());
    assert!(ws.in_a_worktree("C:\\src\\repo2", no_links).is_none());
}

/// What git says of a folder that waits: the project, what is missing, or that nothing is missing and it is a plain folder.
#[test]
fn a_waiting_folder_is_what_git_says() {
    let said_of = |waits_for, said| {
        let mut ws = posix();
        ws.add_waiting_folder("/src/app", waits_for, None, counter(), no_links)
            .unwrap();
        let told = !ws.settle_folder("/src/app", &said).is_empty();
        (told, ws.projects[0].kind, ws.projects[0].waits_for)
    };
    let found = |root: &str| {
        Ok(GitRoot {
            root: root.to_owned(),
            default_branch: None,
        })
    };
    let (git, folder) = (ProjectKind::Git, ProjectKind::Folder);
    let (no_git, no_repository) = (Some(WaitsFor::Git), Some(WaitsFor::Repository));
    for (waits_for, said, want) in [
        (no_git, found("/src/app"), (true, git, None)),
        (no_git, found("/src/other"), (true, folder, None)),
        (no_repository, found("/src/other"), (true, folder, None)),
        (no_git, Err(None), (true, folder, None)),
        (no_repository, Err(None), (false, folder, no_repository)),
        (no_git, Err(no_git), (false, folder, no_git)),
        (no_repository, Err(no_git), (true, folder, no_git)),
    ] {
        assert_eq!(said_of(waits_for, said.clone()), want, "{waits_for:?} {said:?}");
    }
}
