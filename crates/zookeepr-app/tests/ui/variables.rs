//! The environment variables of the settings page against a real core (AC-PAL-29, AC-CONFIG-24, AC-CONFIG-27).

use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::settings::sheet::Kind;
use zookeepr_app::vm::tree::RowKey;

use crate::conn::{App, Home};
use crate::harness::{config::MemConfig, report::untimed};
use crate::root_wiring::through_root::config;

fn open(app: &mut App) {
    app.driver
        .keys("ctrl-shift-p")
        .type_text("environment variables")
        .keys("enter");
    assert!(app.driver.layout().has_id("variables.list"));
}

/// The place the open page shows, and the chosen name.
fn shown(app: &mut App) -> (String, Option<String>) {
    app.driver.layout();
    app.read(|root, cx| {
        let view = root.settings().expect("the page").read(cx);
        let place = view.page().cell("settings.control:variables").expect("the place");
        let name = view
            .sheet(Kind::Variables)
            .fields()
            .map(|fields| fields.name.to_owned());
        (place.label.clone(), name)
    })
}

/// Adds `name` with `value` for the place shown.
fn add(app: &mut App, name: &str, value: &str) {
    app.driver.click("variables.add");
    app.driver.type_text(name).keys("enter").type_text(value).keys("enter");
}

#[test]
fn ac_pal_29_a_variable_is_set_for_a_project_and_new_terminals_have_it() {
    let file = MemConfig::new("# mine\n[variables]\nGREETING = \"hello\"\nMY_TOKEN = \"hunter2\"\n");
    let mut home = Home::new();
    let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
    untimed(|| app.connected(&mut home));
    app.in_project();
    open(&mut app);
    assert!(shown(&mut app).0.starts_with("Worktree "), "the current one");
    let dump = app.driver.text_dump();
    assert!(dump.has("GREETING") && dump.has("hello") && dump.has("all terminals"));
    assert!(dump.has("MY_TOKEN") && dump.has("hidden") && !dump.has("hunter2"));

    app.driver
        .click("settings.control:variables")
        .click("settings.option:1");
    assert!(shown(&mut app).0.starts_with("Project "));
    // Its own takes the place of the one of all terminals.
    add(&mut app, "GREETING", "goodbye");
    assert!(!app.driver.text_dump().has("hello"));
    let text = file.text();
    assert!(
        text.starts_with("# mine\n[variables]\nGREETING = \"hello\"") && text.contains("[project_variables."),
        "{text}"
    );
    app.driver.keys("escape");
    let (greeting, token) = (has("GREETING"), has("MY_TOKEN"));
    app.new_tab_and_run(&format!("echo \"[{greeting} {token}]\""), "[goodbye hunter2]");

    open(&mut app);
    app.driver
        .click("settings.control:variables")
        .click("settings.option:1");
    app.driver.click("variables.row:GREETING").click("variables.act");
    assert!(!file.text().contains("goodbye"));
    app.driver.keys("escape");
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

/// AC-PAL-29, AC-TREE-12: the menu of a project and of a worktree that are not current leads to their own variables. Nothing
/// else comes to the front.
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
    assert_eq!(
        crate::menus::titles(&mut app.driver)[..2],
        ["Edit…", "Environment variables…"]
    );
    crate::menus::choose(&mut app.driver, "variables.open");
    assert_eq!(
        shown(&mut app),
        ("Project shop".to_owned(), Some("GREETING".to_owned()))
    );
    assert_eq!(app.driver.layout().focus(), Some("variables.list"));
    assert_eq!(still(&mut app).as_ref(), Some(&current));
    add(&mut app, "GREETING", "shop");
    app.driver.keys("escape");

    // The worktree's by the keyboard, over the project's. The tree has the keys again afterwards.
    app.driver.keys("ctrl-shift-e end");
    assert_eq!(crate::pal::cursor(&mut app.driver), Some(login.clone()));
    app.driver.keys("shift-f10 down enter");
    assert_eq!(shown(&mut app).0, "Worktree shop › login");
    assert!(app.driver.text_dump().has("project shop"));
    add(&mut app, "GREETING", "login");
    // Over the open page the menu of another one leads there.
    app.driver.right_click(&row(&project));
    crate::menus::choose(&mut app.driver, "variables.open");
    assert_eq!(shown(&mut app).0, "Project shop");
    app.driver.keys("escape");
    assert_eq!(still(&mut app).as_ref(), Some(&current), "nothing came to the front");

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

/// AC-CONFIG-27: the worktree goes and the core starts anew while he types a variable of it: what he typed is that worktree's,
/// and what he goes on typing is nobody's.
#[test]
fn ac_config_27_a_worktree_that_goes_takes_nothing_along() {
    let start = format!("[variables]\nAPI = \"global\"\nHUGE = \"{}\"\n", "x".repeat(200_000));
    let file = MemConfig::new(&start);
    let mut home = Home::new();
    let shop = home.root.join("shop");
    std::fs::create_dir_all(&shop).expect("a folder");
    let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
    let trees = |app: &mut App| app.read(|r, cx| r.projects().read(cx).tree().worktrees().len());
    let mut first = 0;
    untimed(|| {
        first = app.connected(&mut home);
        app.in_project();
        git(&shop, &["init", "-q", "-b", "main"]);
        git(&shop, &["commit", "-q", "--allow-empty", "-m", "one"]);
        home.cli(&["project", "add", &shop.to_string_lossy()], &[]);
        home.cli(
            &["worktree", "create", "login", "--project", "shop", "--from", "main"],
            &[],
        );
        app.driver.keys("ctrl-shift-e");
        app.wait("the project and its two worktrees", |a| trees(a) == 3);
    });
    app.driver.keys("end shift-f10 down enter");
    assert_eq!(shown(&mut app).0, "Worktree shop › login");
    app.driver
        .click("variables.add")
        .type_text("OWN")
        .keys("enter")
        .type_text("sec");
    untimed(|| {
        home.restart_core();
        app.wait("the new core", |a| {
            a.phase() == Some(Phase::Connected) && a.read(|r, _| r.core_pid()).is_some_and(|p| p != first)
        });
        home.pids.extend(app.read(|r, _| r.core_pid()));
    });
    app.driver.type_text("ret");
    assert_eq!(shown(&mut app).1.as_deref(), Some("OWN"));
    untimed(|| {
        home.cli(&["worktree", "remove", "shop/login", "--force"], &[]);
        app.wait("the worktree gone", |a| trees(a) == 2);
    });
    app.driver.type_text("more").keys("delete");
    let text = file.text();
    assert_eq!(shown(&mut app).0, "All terminals");
    let rest = text.strip_prefix(&start).expect("nothing else changed");
    assert!(
        rest.contains("[worktree_variables.") && rest.ends_with("OWN = \"secret\"\n"),
        "{rest}"
    );
    app.driver.keys("escape");

    // Too long for a program to start with, written past the page: terminals open without it.
    let (api, long) = (has("API"), has("HUGE"));
    app.new_tab_and_run(&format!("echo \"[{api} {long}]\""), "[global ]");
}
