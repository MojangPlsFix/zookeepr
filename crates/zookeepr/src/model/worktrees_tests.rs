use zookeepr_proto::model::{Creator, EnvId, TermKind, TermState, TerminalRec};

use super::*;

fn counter() -> impl FnMut() -> u32 {
    let mut n = 0;
    move || {
        n += 1;
        n
    }
}

fn no_links(_: &str) -> Option<String> {
    None
}

/// A workspace with the git project `app` at `/src/app`.
fn repo() -> Workspace {
    let mut ws = Workspace::new(EnvId::Native, false);
    let root = GitRoot {
        root: "/src/app".to_owned(),
        default_branch: Some("main".to_owned()),
    };
    ws.add_git(&root, None, counter(), no_links).unwrap();
    ws
}

fn on(path: &str, branch: &str) -> Listed {
    Listed {
        path: path.to_owned(),
        head: Head::Branch(branch.to_owned()),
        locked: None,
        prunable: None,
    }
}

fn paths(ws: &Workspace) -> Vec<String> {
    ws.worktrees(Some("app"))
        .unwrap()
        .into_iter()
        .map(|w| w.path.0)
        .collect()
}

fn id(path: &str) -> String {
    worktree_id(&EnvId::Native, &EnvPath(path.into())).as_str().to_owned()
}

fn term(n: u32, worktree: &str) -> TerminalRec {
    TerminalRec {
        input_left: None,
        id: TermId::from_u32(n),
        worktree: EnvPath(worktree.to_owned()),
        kind: TermKind::Shell,
        argv: Vec::new(),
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
        program: None,
        folders: Default::default(),
        style: Default::default(),
    }
}

/// The kinds of `events`, with the worktree path or project name they concern.
fn kinds(events: &[ProjectEvent]) -> Vec<String> {
    events
        .iter()
        .map(|e| match e {
            ProjectEvent::Upsert { project } => format!("project {}", project.project.name),
            ProjectEvent::Remove { id } => format!("-project {id}"),
            ProjectEvent::UpsertWorktree { worktree } => format!("worktree {}", worktree.path),
            ProjectEvent::RemoveWorktree { id } => format!("-worktree {id}"),
        })
        .collect()
}

#[test]
fn a_folder_worktree_has_no_git_facts_and_never_syncs() {
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.add_folder("/n/notes", None, counter(), no_links).unwrap();
    let wts = ws.worktrees(Some("notes")).unwrap();
    let v = serde_json::to_value(&wts).unwrap();
    assert_eq!(v[0]["main"], true);
    assert_eq!(v[0]["path"], "/n/notes");
    assert_eq!(v[0]["name"], "notes");
    assert!(v[0]["branch"].is_null() && v[0]["status"].is_null());
    let before = ws.clone();
    assert_eq!(
        ws.sync_worktrees("notes", &[on("/n/notes", "main")]).unwrap_err().code,
        ErrorCode::NotARepo
    );
    let status = Some(GitStatus::default());
    assert_eq!(
        ws.set_worktree_status(&id("/n/notes"), status).unwrap_err().code,
        ErrorCode::NotARepo
    );
    assert_eq!(ws, before);
}

#[test]
fn a_listing_appends_new_worktrees_after_the_main_checkout() {
    let mut ws = repo();
    // git lists the main checkout first; the model keys it by the root wherever it appears.
    let out = ws
        .sync_worktrees("app", &[on("/wt/b", "b"), on("/src/app/", "main"), on("/wt/a", "a")])
        .unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/wt/b", "/wt/a"]);
    assert!(out.terminals_closed.is_empty());
    assert_eq!(
        kinds(&out.events),
        ["project app", "worktree /src/app", "worktree /wt/b", "worktree /wt/a"]
    );
    let wts = ws.worktrees(Some("app")).unwrap();
    assert_eq!(wts.iter().map(|w| w.order).collect::<Vec<_>>(), [0, 1, 2]);
    assert_eq!(wts.iter().map(|w| w.main).collect::<Vec<_>>(), [true, false, false]);
    assert_eq!(wts[1].branch.as_deref(), Some("b"));
    assert_eq!(wts[1].name, "b");
    // The same listing again changes nothing.
    let again = ws
        .sync_worktrees("app", &[on("/src/app", "main"), on("/wt/a", "a"), on("/wt/b", "b")])
        .unwrap();
    assert!(again.events.is_empty());
    assert_eq!(paths(&ws), ["/src/app", "/wt/b", "/wt/a"]);
}

#[test]
fn user_order_survives_listings_and_vanished_worktrees_are_dropped() {
    let mut ws = repo();
    let all = [
        on("/src/app", "main"),
        on("/wt/a", "a"),
        on("/wt/b", "b"),
        on("/wt/c", "c"),
    ];
    ws.sync_worktrees("app", &all).unwrap();
    ws.update_worktree_order(&id("/wt/c"), 1).unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/wt/c", "/wt/a", "/wt/b"]);
    ws.add_terminal(term(1, "/wt/a")).unwrap();
    ws.add_terminal(term(2, "/wt/b")).unwrap();

    // `a` vanishes: the others keep their relative order, its terminal record goes.
    let out = ws
        .sync_worktrees("app", &[all[0].clone(), all[3].clone(), all[2].clone()])
        .unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/wt/c", "/wt/b"]);
    assert_eq!(out.terminals_closed, [TermId::from_u32(1)]);
    assert_eq!(ws.terminals.len(), 1);
    assert_eq!(
        kinds(&out.events),
        [
            format!("-worktree {}", id("/wt/a")),
            "project app".into(),
            "worktree /wt/b".into()
        ]
    );
    assert!(!ws.facts.contains_key(&EnvPath("/wt/a".into())));

    // One created outside zookeepr afterwards goes to the end.
    let out = ws
        .sync_worktrees(
            "app",
            &[all[0].clone(), on("/wt/new", "n"), all[2].clone(), all[3].clone()],
        )
        .unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/wt/c", "/wt/b", "/wt/new"]);
    assert_eq!(kinds(&out.events), ["project app", "worktree /wt/new"]);
}

#[test]
fn git_facts_never_reorder_and_only_changed_records_are_sent() {
    let mut ws = repo();
    ws.sync_worktrees("app", &[on("/src/app", "main"), on("/wt/a", "a"), on("/wt/b", "b")])
        .unwrap();
    let moved = Listed {
        path: "/wt/a".to_owned(),
        head: Head::Detached("abc123".to_owned()),
        locked: Some(String::new()),
        prunable: Some("gone".to_owned()),
    };
    let out = ws
        .sync_worktrees("app", &[on("/src/app", "main"), moved, on("/wt/b", "b")])
        .unwrap();
    assert_eq!(kinds(&out.events), ["worktree /wt/a"]);
    assert_eq!(paths(&ws), ["/src/app", "/wt/a", "/wt/b"]);
    let a = &ws.worktrees(Some("app")).unwrap()[1];
    assert_eq!(a.branch, None);
    assert_eq!(a.detached.as_deref(), Some("abc123"));
    assert_eq!(a.locked.as_deref(), Some(""));
    assert_eq!(a.prunable.as_deref(), Some("gone"));
    // Facts are runtime only: the persisted document is unchanged.
    let doc = ws.clone();
    let out = ws
        .sync_worktrees("app", &[on("/src/app", "main"), on("/wt/a", "a"), on("/wt/b", "b")])
        .unwrap();
    assert!(ws.same_document(&doc));
    assert_eq!(kinds(&out.events), ["worktree /wt/a"]);
    assert_eq!(ws.worktrees(Some("app")).unwrap()[1].locked, None);
}

#[test]
fn a_bad_listing_changes_nothing() {
    let mut ws = repo();
    ws.sync_worktrees("app", &[on("/src/app", "main"), on("/wt/a", "a")])
        .unwrap();
    ws.add_terminal(term(1, "/wt/a")).unwrap();
    let before = ws.clone();
    for (listing, code) in [
        (vec![on("/wt/a", "a")], ErrorCode::GitFailed),
        (vec![on("/src/app", "main"), on("rel/x", "x")], ErrorCode::GitFailed),
        (vec![], ErrorCode::GitFailed),
    ] {
        assert_eq!(ws.sync_worktrees("app", &listing).unwrap_err().code, code);
        assert_eq!(ws, before);
    }
    assert_eq!(
        ws.sync_worktrees("nope", &[on("/src/app", "main")]).unwrap_err().code,
        ErrorCode::ProjectNotFound
    );
}

#[test]
fn a_path_listed_twice_is_one_worktree() {
    let mut ws = repo();
    ws.sync_worktrees(
        "app",
        &[on("/src/app", "main"), on("/wt/a", "a"), on("/wt/a/", "other")],
    )
    .unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/wt/a"]);
    assert_eq!(ws.worktrees(Some("app")).unwrap()[1].branch.as_deref(), Some("a"));
}

#[test]
fn windows_listings_match_metadata_by_key_and_keep_the_stored_spelling() {
    let mut ws = Workspace::new(EnvId::Native, true);
    let root = GitRoot {
        root: "C:\\src\\app".to_owned(),
        default_branch: None,
    };
    ws.add_git(&root, None, counter(), no_links).unwrap();
    ws.sync_worktrees("app", &[on("c:/SRC/app", "main"), on("C:/src/app.worktrees/x", "x")])
        .unwrap();
    let wts = ws.worktrees(Some("app")).unwrap();
    assert_eq!(wts[0].path.as_str(), "C:\\src\\app");
    assert_eq!(wts[0].branch.as_deref(), Some("main"));
    assert_eq!(wts[1].path.as_str(), "C:\\src\\app.worktrees\\x");
    assert_eq!(wts[1].name, "x");
}

#[test]
fn reorder_keeps_the_main_checkout_first_and_clamps() {
    let mut ws = repo();
    ws.sync_worktrees(
        "app",
        &[on("/src/app", "main"), on("/a", "a"), on("/b", "b"), on("/c", "c")],
    )
    .unwrap();
    let main = id("/src/app");
    assert_eq!(
        ws.update_worktree_order(&main, 2).unwrap_err().code,
        ErrorCode::IsMainWorktree
    );
    assert_eq!(
        ws.update_worktree_order("w_00000000", 1).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    let events = ws.update_worktree_order(&id("/c"), 0).unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/c", "/a", "/b"]);
    assert_eq!(
        kinds(&events),
        ["project app", "worktree /c", "worktree /a", "worktree /b"]
    );
    let events = ws.update_worktree_order(&id("/c"), u32::MAX).unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/a", "/b", "/c"]);
    assert_eq!(kinds(&events).len(), 4);
    assert!(ws.update_worktree_order(&id("/c"), 3).unwrap().is_empty());
    let events = ws.update_worktree_order(&id("/a"), 2).unwrap();
    assert_eq!(paths(&ws), ["/src/app", "/b", "/a", "/c"]);
    assert_eq!(kinds(&events), ["project app", "worktree /b", "worktree /a"]);
    let orders: Vec<u32> = ws.worktrees(Some("app")).unwrap().iter().map(|w| w.order).collect();
    assert_eq!(orders, [0, 1, 2, 3]);
}

#[test]
fn status_is_sent_only_when_it_changes() {
    let mut ws = repo();
    let status = GitStatus {
        staged: 1,
        ..GitStatus::default()
    };
    let main = id("/src/app");
    let events = ws.set_worktree_status(&main, Some(status.clone())).unwrap();
    assert_eq!(kinds(&events), ["worktree /src/app"]);
    assert_eq!(ws.worktrees(Some("app")).unwrap()[0].status, Some(status.clone()));
    assert!(ws.set_worktree_status(&main, Some(status)).unwrap().is_empty());
    assert_eq!(ws.set_worktree_status(&main, None).unwrap().len(), 1);
    assert_eq!(ws.worktrees(Some("app")).unwrap()[0].status, None);
    assert_eq!(
        ws.set_worktree_status("w_1", None).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    // A later listing keeps the last status.
    let status = Some(GitStatus::default());
    ws.set_worktree_status(&main, status.clone()).unwrap();
    ws.sync_worktrees("app", &[on("/src/app", "main")]).unwrap();
    assert_eq!(ws.worktrees(Some("app")).unwrap()[0].status, status);
}

#[test]
fn worktree_id_from_env_and_path() {
    let path = EnvPath("/home/u/app".into());
    let native = worktree_id(&EnvId::Native, &path);
    let wsl = worktree_id(&EnvId::Wsl("Ubuntu".into()), &path);
    assert_ne!(native, wsl);
    for id in [&native, &wsl] {
        let hex = id.as_str().strip_prefix("w_").unwrap();
        assert!(hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }
    // Stable across re-lists, reorders and aliases.
    let mut ws = repo();
    ws.sync_worktrees("app", &[on("/src/app", "main"), on("/w", "w")])
        .unwrap();
    let first = ws.worktrees(Some("app")).unwrap()[1].id.clone();
    ws.projects[0].worktrees[1].alias = Some("Login".into());
    ws.sync_worktrees("app", &[on("/src/app", "main"), on("/w", "x")])
        .unwrap();
    let again = &ws.worktrees(Some("app")).unwrap()[1];
    assert_eq!(again.id, first);
    assert_eq!((again.name.as_str(), again.alias.as_deref()), ("Login", Some("Login")));
}

#[test]
fn every_projects_worktrees_list_in_project_order() {
    let mut ws = repo();
    ws.add_folder("/n", None, || 99, no_links).unwrap();
    ws.sync_worktrees("app", &[on("/src/app", "main"), on("/w", "w")])
        .unwrap();
    ws.projects[0].worktrees[1].group = Some("G".into());
    let all = ws.worktrees(None).unwrap();
    let got: Vec<(&str, &str)> = all.iter().map(|w| (w.project.as_str(), w.path.as_str())).collect();
    let (app, n) = (ws.projects[0].id.as_str(), ws.projects[1].id.as_str());
    assert_eq!(got, [(app, "/src/app"), (app, "/w"), (n, "/n")]);
    assert_eq!(all[1].group.as_deref(), Some("G"));
    assert_eq!(ws.resolve_worktree(&id("/n")).unwrap(), (1, 0));
    assert_eq!(ws.resolve_worktree(&id("/w")).unwrap(), (0, 1));
}

/// `app` with the linked worktree `feat-login` on `feat/login`, and terminal 7 in it.
fn with_login() -> Workspace {
    let mut ws = repo();
    let listed = [
        on("/src/app", "main"),
        on("/src/app.worktrees/feat-login", "feat/login"),
    ];
    ws.sync_worktrees("app", &listed).unwrap();
    ws.terminals.push(term(7, "/src/app.worktrees/feat-login"));
    ws
}

fn caller(terminal: Option<u32>, cwd: Option<&str>) -> Caller {
    Caller {
        terminal: terminal.map(TermId::from_u32),
        cwd: cwd.map(str::to_owned),
    }
}

#[test]
fn selectors_resolve_for_the_caller() {
    // AC-WTREE-28, AC-WTREE-29 (resolution): every form names the same worktree for rename, move and current.
    let ws = with_login();
    let login = id("/src/app.worktrees/feat-login");
    let pick = |sel: &str, c: &Caller| ws.select_worktree(sel, c).map(|w| w.id.as_str().to_owned());
    let none = Caller::default();
    for sel in [
        login.as_str(),
        "app/feat-login",
        "app/feat/login",
        "/src/app.worktrees/feat-login",
    ] {
        assert_eq!(pick(sel, &none).unwrap(), login, "{sel}");
    }
    assert_eq!(
        pick("app.worktrees/feat-login", &caller(None, Some("/src"))).unwrap(),
        login
    );
    assert_eq!(pick("current", &caller(Some(7), Some("/elsewhere"))).unwrap(), login);
    assert_eq!(
        pick("current", &caller(None, Some("/src/app.worktrees/feat-login/sub"))).unwrap(),
        login
    );
    assert_eq!(
        pick("current", &caller(Some(8), Some("/src/app/x"))).unwrap(),
        id("/src/app")
    );
    assert_eq!(
        pick("current", &caller(Some(8), Some("/tmp"))).unwrap_err().code,
        ErrorCode::NotInWorktree
    );
    assert_eq!(pick("current", &none).unwrap_err().code, ErrorCode::NotInWorktree);
    assert_eq!(pick("app/nope", &none).unwrap_err().code, ErrorCode::WorktreeNotFound);
}

#[test]
fn an_omitted_project_is_the_callers() {
    let ws = with_login();
    let app = ws.projects[0].id.as_str().to_owned();
    assert_eq!(ws.project_or_caller("other", &Caller::default()).unwrap(), "other");
    assert_eq!(ws.project_or_caller("", &caller(Some(7), None)).unwrap(), app);
    assert_eq!(
        ws.project_or_caller("", &caller(None, Some("/src/app/x"))).unwrap(),
        app
    );
    let nowhere = ws.project_or_caller("", &caller(None, Some("/tmp"))).unwrap_err();
    assert_eq!(nowhere.code, ErrorCode::ProjectNotFound);
    assert_eq!(nowhere.hint.as_deref(), Some("pass --project"));
}

#[test]
fn hiding_keeps_the_worktree_and_forgets_its_terminals() {
    let mut ws = with_login();
    let login = id("/src/app.worktrees/feat-login");
    ws.terminals.push(term(2, "/src/app"));
    let done = ws.set_worktree_hidden(&login, true).unwrap();
    assert_eq!(done.terminals_closed, [TermId::from_u32(7)]);
    assert_eq!(
        kinds(&done.events),
        ["project app", "worktree /src/app.worktrees/feat-login"]
    );
    assert_eq!(ws.terminals.len(), 1, "other worktrees' terminals stay");
    let listed = ws.worktrees(Some("app")).unwrap();
    assert_eq!(listed.len(), 2, "worktree list still shows it");
    assert!(listed[1].hidden && !listed[0].hidden);
    assert!(ws.projects[0].worktrees[1].hidden, "persisted in the metadata");
    // Again: nothing changes.
    assert_eq!(ws.set_worktree_hidden(&login, true).unwrap(), SyncOutcome::default());
    // A listing keeps it hidden.
    ws.sync_worktrees(
        "app",
        &[
            on("/src/app", "main"),
            on("/src/app.worktrees/feat-login", "feat/login"),
        ],
    )
    .unwrap();
    assert!(ws.worktrees(Some("app")).unwrap()[1].hidden);
    // Back: listed again, no terminal is touched.
    ws.terminals.push(term(3, "/src/app.worktrees/feat-login"));
    let back = ws.set_worktree_hidden(&login, false).unwrap();
    assert!(back.terminals_closed.is_empty());
    assert_eq!(back.events.len(), 2);
    assert_eq!(ws.terminals.len(), 2);
    assert!(!ws.worktrees(Some("app")).unwrap()[1].hidden);
}

#[test]
fn the_main_checkout_is_never_hidden() {
    let mut ws = with_login();
    let err = ws.set_worktree_hidden(&id("/src/app"), true).unwrap_err();
    assert_eq!(err.code, ErrorCode::IsMainWorktree);
    // Showing it is a no-op.
    assert_eq!(
        ws.set_worktree_hidden(&id("/src/app"), false).unwrap(),
        SyncOutcome::default()
    );
    assert_eq!(
        ws.set_worktree_hidden("w_00000000", true).unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
}
