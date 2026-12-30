//! `Edit variables…` against a real core (AC-PAL-29, AC-CONFIG-24).

use zookeepr_app::vm::tree::RowKey;

use crate::conn::{App, Home};
use crate::harness::{config::MemConfig, report::untimed};
use crate::narrow::resize_to;
use crate::root_wiring::through_root::config;

/// Chooses the row `id` of the open palette.
fn choose(app: &mut App, id: &str) {
    app.driver.click(&format!("palette.row:{id}"));
}

fn open(app: &mut App) {
    app.driver.keys("ctrl-shift-p").type_text("variables").keys("enter");
    assert!(app.driver.layout().has_id("palette.query.input"));
}

#[test]
fn ac_pal_29_a_variable_is_set_for_a_project_and_new_terminals_have_it() {
    let file = MemConfig::new("# mine\n[variables]\nGREETING = \"hello\"\nMY_TOKEN = \"hunter2\"\n");
    let mut home = Home::new();
    let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
    untimed(|| app.connected(&mut home));
    app.in_project();
    let shown = |app: &mut App, text: &str| app.driver.text_dump().has(text);

    // What is in force, and whose it is; a secret is not shown.
    open(&mut app);
    assert!(shown(&mut app, "GREETING") && shown(&mut app, "hello") && shown(&mut app, "all terminals"));
    assert!(shown(&mut app, "MY_TOKEN") && shown(&mut app, "hidden") && !shown(&mut app, "hunter2"));

    // In the narrowest window the note on where values are kept still says all of it, above the rows.
    let wide = app.driver.layout().window_rect();
    resize_to(&mut app.driver, (460.0, 360.0));
    let layout = app.driver.layout();
    layout.assert_inside("palette.note", "window");
    let (note, row) = (
        layout.bounds_of("palette.note"),
        layout.bounds_of("palette.row:var:everywhere:GREETING"),
    );
    assert!(note.y + note.h <= row.y + layout.layout_tolerance(), "{note:?} {row:?}");
    resize_to(&mut app.driver, (wide.w, wide.h));

    // One that is zookeepr's own is refused where it is typed.
    choose(&mut app, "varadd:project:");
    app.driver.type_text("TERM=x").keys("enter");
    let dump = app.driver.text_dump();
    assert!(dump.has("TERM is set by zookeepr itself."), "{:?}", dump.strings());
    app.driver.keys("ctrl-a").type_text("GREETING=goodbye").keys("enter");
    assert!(!app.driver.layout().has_id("palette.query.input"));
    let text = file.text();
    assert!(
        text.starts_with("# mine\n[variables]\nGREETING = \"hello\"") && text.contains("[project_variables."),
        "{text}"
    );
    let (greeting, token) = (has("GREETING"), has("MY_TOKEN"));
    app.new_tab_and_run(&format!("echo \"[{greeting} {token}]\""), "[goodbye hunter2]");

    open(&mut app);
    assert!(shown(&mut app, "all terminals, overridden"));
    choose(&mut app, "var:project:GREETING");
    choose(&mut app, "varremove:project:GREETING");
    assert!(!file.text().contains("goodbye"));
    app.new_tab_and_run(&format!("echo \"[{greeting}]\""), "[hello]");
}

/// `git` with an identity of its own in `dir`.
fn git(dir: &std::path::Path, args: &[&str]) {
    let who = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "-c",
        "commit.gpgsign=false",
    ];
    let mut command = std::process::Command::new("git");
    let out = command.arg("-C").arg(dir).args(who).args(args).output().expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The name of the variable `name` in the shell of the tests.
fn has(name: &str) -> String {
    if cfg!(windows) {
        format!("$env:{name}")
    } else {
        format!("${name}")
    }
}

/// The palette's placeholder and its marked row.
fn listed(app: &mut App) -> (String, String) {
    app.driver.layout();
    app.read(|root, cx| {
        let palette = root.palette().expect("the list").read(cx).palette();
        let marked = palette.selected().expect("a row").title.to_string();
        (palette.mode().placeholder().into_owned(), marked)
    })
}

/// AC-PAL-29, AC-TREE-12: the menu of a project and of a worktree that are not current leads to their own variables. Nothing
/// else comes to the front, and he is back in the same list after each change.
#[test]
fn ac_pal_29_the_menu_of_a_row_leads_to_its_variables() {
    let file = MemConfig::new("[variables]\nGREETING = \"hello\"\n");
    let mut home = Home::new();
    let shop = home.root.join("shop");
    std::fs::create_dir_all(&shop).expect("a folder");
    let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
    untimed(|| {
        app.connected(&mut home);
        app.in_project();
        git(&shop, &["init", "-q", "-b", "main"]);
        git(&shop, &["commit", "-q", "--allow-empty", "-m", "one"]);
        home.cli(&["project", "add", &shop.to_string_lossy()], &[]);
        home.cli(
            &["worktree", "create", "login", "--project", "shop", "--from", "main"],
            &[],
        );
        app.driver.keys("ctrl-shift-e");
        app.wait("the project and its two worktrees", |a| {
            a.read(|r, cx| r.projects().read(cx).tree().worktrees().len() == 3)
        });
    });
    let (current, project, login) = app.read(|root, cx| {
        let tree = root.projects().read(cx).tree();
        let current = tree.selected_id().expect("current").to_owned();
        let project = tree.projects().iter().find(|p| p.project.name == "shop").expect("shop");
        let login = tree.worktrees().iter().find(|w| w.branch.as_deref() == Some("login"));
        let login = RowKey::Worktree(login.expect("login").id.as_str().to_owned());
        (current, RowKey::Project(project.project.id.as_str().to_owned()), login)
    });
    let row = |key: &RowKey| format!("panel.tree.row:{}", key.ui_key());
    let still = |app: &mut App| app.read(|r, cx| r.projects().read(cx).tree().selected_id().map(str::to_owned));

    // A folder without git has them too.
    let folder = app.read(|root, cx| {
        let tree = root.projects().read(cx).tree();
        let worktree = tree.selected().expect("current");
        [
            RowKey::Project(worktree.project.as_str().to_owned()),
            RowKey::Worktree(worktree.id.as_str().to_owned()),
        ]
    });
    for key in &folder {
        app.driver.right_click(&row(key));
        assert_eq!(crate::menus::ids(&mut app.driver)[1], "variables.open", "{key:?}");
        app.driver.keys("escape");
    }

    app.driver.right_click(&row(&project));
    assert_eq!(crate::menus::titles(&mut app.driver)[..2], ["Edit…", "Variables…"]);
    crate::menus::choose(&mut app.driver, "variables.open");
    let of_shop = || {
        (
            "Variables of project shop".to_owned(),
            "Add for project shop…".to_owned(),
        )
    };
    assert_eq!(listed(&mut app), of_shop());
    assert!(!app.driver.layout().has_id("palette.row:varadd:worktree:"));
    assert_eq!(still(&mut app).as_ref(), Some(&current));
    app.driver.keys("enter").type_text("GREETING=shop").keys("enter");
    assert_eq!(listed(&mut app), of_shop(), "back in the list");
    assert!(app.driver.layout().has_id("palette.row:var:project:GREETING"));
    app.driver.keys("escape");

    // The worktree's by the keyboard, over the project's. The tree has the keys again afterwards.
    app.driver.keys("ctrl-shift-e end");
    assert_eq!(crate::pal::cursor(&mut app.driver), Some(login.clone()));
    app.driver.keys("shift-f10");
    assert_eq!(crate::menus::titles(&mut app.driver)[..2], ["Edit…", "Variables…"]);
    app.driver.keys("down enter");
    let of_login = || {
        (
            "Variables of worktree login".to_owned(),
            "Add for worktree login…".to_owned(),
        )
    };
    assert_eq!(listed(&mut app), of_login());
    app.driver.keys("enter").type_text("GREETING=login").keys("enter");
    app.driver.type_text("add for wor");
    app.driver.keys("enter").type_text("EXTRA=1").keys("enter");
    assert_eq!(listed(&mut app), of_login());
    choose(&mut app, "var:worktree:EXTRA");
    choose(&mut app, "varset:worktree:EXTRA");
    app.driver.keys("ctrl-a").type_text("EXTRA=2").keys("enter");
    assert_eq!(listed(&mut app), of_login());
    assert!(file.text().contains("EXTRA = \"2\""), "{}", file.text());
    choose(&mut app, "var:worktree:EXTRA");
    assert_eq!(listed(&mut app).0, of_login().0);
    choose(&mut app, "varremove:worktree:EXTRA");
    assert_eq!(listed(&mut app), of_login());
    assert!(!file.text().contains("EXTRA"));
    app.driver.keys("escape");
    assert!(crate::pal::tree_focused(&mut app.driver));
    assert_eq!(still(&mut app).as_ref(), Some(&current), "nothing came to the front");

    // The palette's own is about the current worktree, and closes after a change.
    open(&mut app);
    assert_eq!(listed(&mut app).0, "Variables of new terminals and agents");
    assert!(!app.driver.text_dump().has("project shop"));
    app.driver.keys("escape");

    let greeting = has("GREETING");
    app.new_tab_and_run(&format!("echo \"[{greeting}]\""), "[hello]");
    let main = app.read(|root, cx| {
        let tree = root.projects().read(cx).tree();
        let main = tree.worktrees().iter().find(|w| w.branch.as_deref() == Some("main"));
        RowKey::Worktree(main.expect("main").id.as_str().to_owned())
    });
    for (at, said) in [(main, "[shop]"), (login, "[login]")] {
        app.driver.click(&row(&at));
        app.new_tab_and_run(&format!("echo \"[{greeting}]\""), said);
    }
}
