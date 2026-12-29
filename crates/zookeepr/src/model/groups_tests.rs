use zookeepr_proto::model::{EnvId, EnvPath, Icon, ProjectEvent, worktree_id};

use super::super::worktrees::{GitRoot, Head, Listed};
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

fn no_file(_: &str) -> bool {
    false
}

/// Git projects `app` (main `/src/app`, linked `/src/app.worktrees/a` and `/b`) and `lib` (main only).
fn ws() -> Workspace {
    let mut ws = Workspace::new(EnvId::Native, false);
    let mut ids = counter();
    for root in ["/src/app", "/src/lib"] {
        let repo = GitRoot {
            root: root.to_owned(),
            default_branch: None,
        };
        ws.add_git(&repo, None, &mut ids, no_links).unwrap();
    }
    let listed: Vec<Listed> = ["/src/app", "/src/app.worktrees/a", "/src/app.worktrees/b"]
        .iter()
        .map(|path| Listed {
            path: (*path).to_owned(),
            head: Head::Branch(format!("br-{}", path.len())),
            locked: None,
            prunable: None,
        })
        .collect();
    ws.sync_worktrees("app", &listed).unwrap();
    ws
}

fn wid(path: &str) -> String {
    worktree_id(&EnvId::Native, &EnvPath(path.into())).as_str().to_owned()
}

const A: &str = "/src/app.worktrees/a";
const B: &str = "/src/app.worktrees/b";

/// The kinds of `events`, with the project name or worktree path they concern.
fn kinds(events: &[ProjectEvent]) -> Vec<String> {
    events
        .iter()
        .map(|e| match e {
            ProjectEvent::Upsert { project } => format!("project {}", project.project.name),
            ProjectEvent::UpsertWorktree { worktree } => format!("worktree {}", worktree.path),
            other => format!("{other:?}"),
        })
        .collect()
}

fn choices<'a>(icon: Option<&'a str>, color: Option<&'a str>) -> Choices<'a> {
    Choices { icon, color }
}

fn nf(name: &str) -> Option<Icon> {
    Some(Icon::Nf(name.to_owned()))
}

fn groups_of(ws: &Workspace, project: &str) -> Vec<String> {
    ws.projects[ws.resolve(project).unwrap()]
        .groups
        .iter()
        .map(|g| g.name.clone())
        .collect()
}

fn group_of(ws: &Workspace, path: &str) -> Option<String> {
    ws.projects
        .iter()
        .flat_map(|p| &p.worktrees)
        .find(|w| w.path.as_str() == path)
        .and_then(|w| w.group.clone())
}

#[test]
fn project_alias_set_and_cleared_keeping_name_and_choices() {
    let mut ws = ws();
    let (view, events) = ws
        .rename_project("app", Some(" My app "), Choices::default(), no_file)
        .unwrap();
    assert_eq!(
        (view.project.alias.as_deref(), view.project.name.as_str()),
        (Some("My app"), "app")
    );
    assert_eq!(kinds(&events), ["project app"]);
    assert_eq!(ws.projects[0].alias.as_deref(), Some("My app"));

    ws.rename_project("app", None, choices(Some("md-owl"), Some("sage")), no_file)
        .unwrap();
    let p = &ws.projects[0];
    assert_eq!(
        (p.alias.as_deref(), &p.icon, p.color.as_deref()),
        (Some("My app"), &nf("md-owl"), Some("sage"))
    );

    // The same values again change nothing and emit nothing.
    let (_, events) = ws
        .rename_project("app", Some("My app"), choices(Some("md-owl"), None), no_file)
        .unwrap();
    assert!(events.is_empty());

    // Clearing the icon and colour keeps the alias; an empty name clears the alias.
    ws.rename_project("app", None, choices(Some("none"), Some("NONE")), no_file)
        .unwrap();
    let p = &ws.projects[0];
    assert_eq!((p.alias.as_deref(), &p.icon, &p.color), (Some("My app"), &None, &None));
    let (view, events) = ws.rename_project("app", Some(""), Choices::default(), no_file).unwrap();
    assert_eq!(view.project.alias, None);
    assert_eq!(kinds(&events), ["project app"]);
    assert_eq!(ws.projects[1].alias, None, "other projects are untouched");
}

#[test]
fn project_rename_codepoints_and_refusals() {
    let mut ws = ws();
    ws.rename_project("app", None, choices(Some("u+f03d2"), Some("#A1B2C3")), no_file)
        .unwrap();
    assert_eq!(
        (&ws.projects[0].icon, ws.projects[0].color.as_deref()),
        (&nf("U+F03D2"), Some("#a1b2c3"))
    );
    let before = ws.clone();
    let code = |ws: &mut Workspace, name: Option<&str>, c: Choices<'_>| {
        ws.rename_project("app", name, c, |_| true).unwrap_err().code
    };
    assert_eq!(code(&mut ws, None, Choices::default()), ErrorCode::BadRequest);
    for bad in ["   ", "a\nb", "a\u{7}b", "x\u{7f}"] {
        assert_eq!(
            code(&mut ws, Some(bad), Choices::default()),
            ErrorCode::InvalidName,
            "{bad:?}"
        );
    }
    for bad in ["U+110000", "U+D800", "md owl", "MD-OWL", "-owl", "zebra.gif"] {
        assert_eq!(
            code(&mut ws, None, choices(Some(bad), None)),
            ErrorCode::InvalidName,
            "{bad:?}"
        );
    }
    for bad in ["#abc", "red", "#12345g", "a1b2c3"] {
        assert_eq!(
            code(&mut ws, None, choices(None, Some(bad))),
            ErrorCode::InvalidName,
            "{bad:?}"
        );
    }
    // A valid alias with an invalid colour changes nothing.
    assert_eq!(
        code(&mut ws, Some("ok"), choices(None, Some("red"))),
        ErrorCode::InvalidName
    );
    assert!(ws.same_document(&before));
    assert_eq!(
        ws.rename_project("nope", Some("X"), Choices::default(), no_file)
            .unwrap_err()
            .code,
        ErrorCode::ProjectNotFound
    );
}

#[test]
fn image_icons_are_absolute_existing_files_stored_normalised() {
    let mut ws = ws();
    let asked = std::cell::RefCell::new(Vec::new());
    let exists = |path: &str| {
        asked.borrow_mut().push(path.to_owned());
        path == "/img/zebra.svg"
    };
    ws.rename_project("app", None, choices(Some("/img/./x/../zebra.svg"), None), exists)
        .unwrap();
    assert_eq!(ws.projects[0].icon, Some(Icon::Image(EnvPath("/img/zebra.svg".into()))));
    assert_eq!(asked.borrow().as_slice(), ["/img/zebra.svg"]);
    for bad in ["/img/missing.png", "img/zebra.svg"] {
        let err = ws
            .rename_project("app", None, choices(Some(bad), None), exists)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidName, "{bad}");
        assert!(
            err.message.contains("zebra.svg") || err.message.contains("missing.png"),
            "{err:?}"
        );
    }
    assert_eq!(ws.projects[0].icon, Some(Icon::Image(EnvPath("/img/zebra.svg".into()))));

    let mut win = Workspace::new(EnvId::Native, true);
    win.add_folder(r"C:\n", None, counter(), no_links).unwrap();
    win.rename_project("n", None, choices(Some("c:/i/Z.PNG"), None), |p| p == r"C:\i\Z.PNG")
        .unwrap();
    assert_eq!(win.projects[0].icon, Some(Icon::Image(EnvPath(r"C:\i\Z.PNG".into()))));
}

fn renamed(ws: &mut Workspace, id: &str, name: &str) -> Result<(Worktree, Vec<ProjectEvent>), ErrorBody> {
    ws.rename_worktree(id, Some(name), Choices::default(), no_file)
}

#[test]
fn worktree_alias_shows_as_its_name_and_keeps_the_branch() {
    let mut ws = ws();
    let (wt, events) = renamed(&mut ws, &wid(A), " Login rework ").unwrap();
    assert_eq!(
        (
            wt.name.as_str(),
            wt.alias.as_deref(),
            wt.branch.as_deref(),
            wt.path.as_str()
        ),
        ("Login rework", Some("Login rework"), Some("br-20"), A)
    );
    assert_eq!(kinds(&events), ["project app", &format!("worktree {A}")]);
    assert_eq!(ws.projects[0].worktrees[1].alias.as_deref(), Some("Login rework"));
    assert!(renamed(&mut ws, &wid(A), "Login rework").unwrap().1.is_empty());
    let (wt, events) = renamed(&mut ws, &wid(A), "").unwrap();
    assert_eq!((wt.name.as_str(), wt.alias), ("a", None));
    assert_eq!(events.len(), 2);
    assert_eq!(
        renamed(&mut ws, "w_00000000", "x").unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    assert_eq!(renamed(&mut ws, &wid(A), " ").unwrap_err().code, ErrorCode::InvalidName);
}

/// AC-PROJ-43: a worktree's icon and colour change as a project's do; what is left out stays, `none` clears, and what is
/// wrong changes nothing.
#[test]
fn a_worktree_takes_an_icon_and_a_colour() {
    let mut ws = ws();
    renamed(&mut ws, &wid(A), "Login").unwrap();
    let mut set = |icon, color| ws.rename_worktree(&wid(A), None, choices(icon, color), no_file);
    let (wt, events) = set(Some("md-owl"), Some("teal")).unwrap();
    assert_eq!(wt.name, "Login");
    let owl = Some(Icon::Nf("md-owl".into()));
    assert_eq!((&wt.style.icon, wt.style.color.as_deref()), (&owl, Some("teal")));
    assert_eq!(kinds(&events), ["project app", &format!("worktree {A}")]);
    assert!(set(Some("md-owl"), None).unwrap().1.is_empty(), "nothing changed");
    for (icon, color) in [
        (Some("MD-OWL"), Some("rose")),
        (Some("/gone.png"), None),
        (None, Some("pink")),
    ] {
        assert_eq!(set(icon, color).unwrap_err().code, ErrorCode::InvalidName);
    }
    assert_eq!(set(None, None).unwrap_err().code, ErrorCode::BadRequest);
    let (wt, _) = set(None, Some("none")).unwrap();
    assert_eq!((wt.style.icon, wt.style.color), (owl, None));
    let (wt, _) = set(Some("none"), None).unwrap();
    assert_eq!(wt.style, Style::default());
}

#[test]
fn worktree_move_in_and_out_of_its_projects_groups() {
    let mut ws = ws();
    ws.create_group("app", "Features", Choices::default(), no_file).unwrap();
    ws.create_group("lib", "Elsewhere", Choices::default(), no_file)
        .unwrap();
    let (wt, events) = ws.move_worktree(&wid(A), "Features").unwrap();
    assert_eq!(wt.group.as_deref(), Some("Features"));
    assert_eq!(kinds(&events), ["project app", &format!("worktree {A}")]);
    assert_eq!(group_of(&ws, A).as_deref(), Some("Features"));
    assert!(ws.move_worktree(&wid(A), "Features").unwrap().1.is_empty());

    for missing in ["Nope", "Elsewhere", "Features/Sub", "features"] {
        let err = ws.move_worktree(&wid(B), missing).unwrap_err();
        assert_eq!(err.code, ErrorCode::GroupNotFound, "{missing}");
        assert!(err.message.contains(missing) && err.message.contains("app"), "{err:?}");
    }
    assert_eq!(
        ws.move_worktree("w_00000000", "Features").unwrap_err().code,
        ErrorCode::WorktreeNotFound
    );
    let (wt, events) = ws.move_worktree(&wid(A), "None").unwrap();
    assert_eq!(wt.group, None);
    assert_eq!(events.len(), 2);
    assert_eq!(group_of(&ws, A), None);
}

#[test]
fn group_create_rules() {
    let mut ws = ws();
    let (group, events) = ws
        .create_group(
            "app",
            " Features ",
            choices(Some("cod-squirrel"), Some("sage")),
            no_file,
        )
        .unwrap();
    assert_eq!(
        (group.name.as_str(), &group.icon, group.color.as_deref()),
        ("Features", &nf("cod-squirrel"), Some("sage"))
    );
    assert_eq!(kinds(&events), ["project app"]);
    assert_eq!(ws.projects[0].groups, [group]);
    let plain = ws
        .create_group("app", "Fixes", choices(Some("none"), None), no_file)
        .unwrap()
        .0;
    assert_eq!((plain.icon, plain.color), (None, None));
    assert_eq!(groups_of(&ws, "app"), ["Features", "Fixes"]);

    let before = ws.clone();
    for bad in ["Features", "", "none", "NONE", "a\nb"] {
        let err = ws.create_group("app", bad, Choices::default(), no_file).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidName, "{bad:?}");
    }
    let err = ws
        .create_group("app", "Features", Choices::default(), no_file)
        .unwrap_err();
    assert!(
        err.message.contains("app") && err.message.contains("Features"),
        "{err:?}"
    );
    let err = ws
        .create_group("app", "New", choices(None, Some("red")), no_file)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidName);
    assert!(ws.same_document(&before));
    assert_eq!(
        ws.create_group("nope", "X", Choices::default(), no_file)
            .unwrap_err()
            .code,
        ErrorCode::ProjectNotFound
    );
    ws.create_group("lib", "Features", Choices::default(), no_file).unwrap();
    assert_eq!(groups_of(&ws, "lib"), ["Features"]);
}

#[test]
fn group_rename_moves_members_in_one_change() {
    let mut ws = ws();
    ws.create_group("app", "Features", choices(Some("md-owl"), Some("rose")), no_file)
        .unwrap();
    ws.create_group("app", "Fixes", Choices::default(), no_file).unwrap();
    ws.move_worktree(&wid(A), "Features").unwrap();
    ws.move_worktree(&wid(B), "Fixes").unwrap();

    let (group, events) = ws
        .rename_group("app", "Features", Some("Feats"), Choices::default(), no_file)
        .unwrap();
    assert_eq!(
        (group.name.as_str(), &group.icon, group.color.as_deref()),
        ("Feats", &nf("md-owl"), Some("rose"))
    );
    assert_eq!(kinds(&events), ["project app", &format!("worktree {A}")]);
    assert_eq!(
        (group_of(&ws, A).as_deref(), group_of(&ws, B).as_deref()),
        (Some("Feats"), Some("Fixes"))
    );
    assert_eq!(groups_of(&ws, "app"), ["Feats", "Fixes"]);

    // Colour only (or its own name) keeps the name and the members; only the project changes.
    let (group, events) = ws
        .rename_group("app", "Feats", Some("Feats"), choices(None, Some("teal")), no_file)
        .unwrap();
    assert_eq!((group.name.as_str(), group.color.as_deref()), ("Feats", Some("teal")));
    assert_eq!(kinds(&events), ["project app"]);
    let (group, events) = ws
        .rename_group("app", "Feats", None, choices(Some("none"), None), no_file)
        .unwrap();
    assert_eq!((group.icon, group.color.as_deref()), (None, Some("teal")));
    assert_eq!(kinds(&events), ["project app"]);
    assert!(
        ws.rename_group("app", "Feats", None, choices(None, Some("teal")), no_file)
            .unwrap()
            .1
            .is_empty()
    );

    let before = ws.clone();
    for bad in ["Fixes", "none", "", " "] {
        let err = ws
            .rename_group("app", "Feats", Some(bad), Choices::default(), no_file)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidName, "{bad:?}");
    }
    let err = ws
        .rename_group("app", "Feats", None, choices(Some("U+12"), None), no_file)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidName);
    assert!(ws.same_document(&before));
    assert_eq!(
        ws.rename_group("app", "Feats", None, Choices::default(), no_file)
            .unwrap_err()
            .code,
        ErrorCode::BadRequest
    );
    assert_eq!(
        ws.rename_group("app", "Nope", Some("X"), Choices::default(), no_file)
            .unwrap_err()
            .code,
        ErrorCode::GroupNotFound
    );
    assert_eq!(
        ws.rename_group("nope", "Feats", Some("X"), Choices::default(), no_file)
            .unwrap_err()
            .code,
        ErrorCode::ProjectNotFound
    );
}

#[test]
fn group_remove_unassigns_only_its_members() {
    let mut ws = ws();
    ws.create_group("app", "Features", Choices::default(), no_file).unwrap();
    ws.create_group("app", "Fixes", Choices::default(), no_file).unwrap();
    ws.move_worktree(&wid(A), "Features").unwrap();
    ws.move_worktree(&wid(B), "Fixes").unwrap();
    let events = ws.remove_group("app", "Features").unwrap();
    assert_eq!(kinds(&events), ["project app", &format!("worktree {A}")]);
    assert_eq!((group_of(&ws, A), group_of(&ws, B).as_deref()), (None, Some("Fixes")));
    assert_eq!(groups_of(&ws, "app"), ["Fixes"]);
    assert_eq!(ws.worktrees(Some("app")).unwrap().len(), 3, "members stay listed");
    let events = ws.remove_group("app", "Fixes").unwrap();
    assert_eq!(kinds(&events), ["project app", &format!("worktree {B}")]);
    assert_eq!(
        ws.remove_group("app", "Nope").unwrap_err().code,
        ErrorCode::GroupNotFound
    );
    assert_eq!(
        ws.remove_group("nope", "Fixes").unwrap_err().code,
        ErrorCode::ProjectNotFound
    );
}

/// AC-PROJ-42: a removed group comes back where it stood, with its look and those of its worktrees that went nowhere else.
#[test]
fn a_removed_group_is_put_back() {
    let mut ws = ws();
    ws.create_group("app", "Features", choices(Some("cod-squirrel"), Some("sage")), no_file)
        .unwrap();
    ws.create_group("app", "Fixes", Choices::default(), no_file).unwrap();
    ws.move_worktree(&wid(A), "Features").unwrap();
    ws.move_worktree(&wid(B), "Features").unwrap();
    let before = ws.projects.clone();
    let id = format!("{}/Features", before[0].id.as_str());
    ws.remove_group("app", "Features").unwrap();
    let limits = zookeepr_proto::closed::ClosedLimits::default();
    let (_, events) = ws.undo_remove(&id, 1, limits).unwrap();
    assert_eq!(ws.projects, before);
    assert_eq!(
        kinds(&events),
        ["project app", &format!("worktree {A}"), &format!("worktree {B}")]
    );

    ws.remove_group("app", "Features").unwrap();
    ws.move_worktree(&wid(B), "Fixes").unwrap();
    ws.undo_remove(&id, 1, limits).unwrap();
    assert_eq!(group_of(&ws, A).as_deref(), Some("Features"));
    assert_eq!(group_of(&ws, B).as_deref(), Some("Fixes"), "he put it elsewhere since");

    // One of that name was made since: both cannot be.
    ws.remove_group("app", "Features").unwrap();
    ws.create_group("app", "Features", Choices::default(), no_file).unwrap();
    assert_eq!(ws.undo_remove(&id, 1, limits).unwrap_err().code, ErrorCode::InvalidName);
}

#[test]
fn a_refresh_never_groups_anything() {
    let mut ws = ws();
    let listed: Vec<Listed> = ["/src/app", A, B, "/elsewhere/c"]
        .iter()
        .map(|path| Listed {
            path: (*path).to_owned(),
            head: Head::Branch("feat/x".to_owned()),
            locked: None,
            prunable: None,
        })
        .collect();
    ws.sync_worktrees("app", &listed).unwrap();
    assert!(ws.projects[0].groups.is_empty());
    assert!(ws.worktrees(None).unwrap().iter().all(|w| w.group.is_none()));
}
