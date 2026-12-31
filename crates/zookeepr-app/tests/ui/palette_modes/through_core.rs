//! The palette modes through the real root and a real core: every palette row runs, `Add project…` completes
//! through the core, jump/search/`New worktree…` end to end, and the WSL environments' rows.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext as _, Context, Window};
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::text_input::bind_keys;
use zookeepr_app::ui::{actions, file_manager};
use zookeepr_app::vm::palette::{Mode, Palette, Step};
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::msg::Settings;

use crate::conn::{App, Home};
use crate::harness::Backend;
use crate::harness::render::{Driver, new_context};
use crate::harness::scenario::Fixture;

// -----------------------------------------------------------------------------------------------------------
// Through the real root and a real core.

pub(crate) mod clone;
mod no_git;
mod wt_reuse;

fn with_root<R>(app: &mut App, f: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>) -> R) -> R {
    let root = app.root.clone();
    let window = app.driver.window;
    let out = app
        .driver
        .cx
        .update_window(window, |_, window, cx| root.update(cx, |r, cx| f(r, window, cx)))
        .unwrap_or_else(|e| panic!("root: {e:#}"));
    app.driver.capture();
    out
}

fn palette_of(app: &mut App) -> Option<Palette> {
    app.read(|r, cx| r.palette().map(|p| p.read(cx).palette().clone()))
}

fn listed(app: &mut App) -> Vec<String> {
    palette_of(app)
        .map(|p| p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect())
        .unwrap_or_default()
}

/// Closes whatever a row opened (a palette step, a dialog) so the next row starts from the terminal.
fn dismiss(app: &mut App) {
    app.driver.keys("escape escape");
}

/// Adds `dir` through the palette, until it is current with its checkout listed: the steps after it act on the current
/// worktree.
fn add_project(app: &mut App, dir: &std::path::Path) {
    let current = |a: &mut App| {
        a.read(|r, cx| {
            let project = r.projects().read(cx).tree().selected_project();
            project.map(|p| p.project.id.as_str().to_owned())
        })
    };
    let projects = |a: &mut App| {
        a.read(|r, cx| {
            let all = r.projects().read(cx).tree().projects().iter();
            all.map(|p| p.project.id.as_str().to_owned()).collect::<Vec<_>>()
        })
    };
    let before = projects(app);
    assert!(with_root(app, |r, w, cx| r.hand(cx).run_action("project.add", w, cx)));
    app.driver.type_text(&dir.to_string_lossy()).keys("enter");
    // The core's list may come before its answer, which brings the project to the front.
    app.wait("the project", |a| current(a).is_some_and(|id| !before.contains(&id)));
}

/// Main's rule for M2.U2: a palette lists an action exactly when the root runs it, so every listed row runs.
#[test]
fn every_palette_row_runs() {
    let mut home = Home::new();
    let dir = home.root.join("fakehome").join("app");
    std::fs::create_dir_all(&dir).expect("project dir");
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &dir);
    app.new_tab_and_run("echo ready", "ready");
    let opened: Rc<RefCell<Vec<(String, String)>>> = Rc::default();
    let record = opened.clone();
    let desktop = file_manager::Desktop {
        open: Box::new(move |start| {
            record.borrow_mut().push((start.program.clone(), start.args.join("\n")));
            Ok(())
        }),
        find: std::sync::Arc::new(|_| Ok(None)),
    };
    app.driver.cx.update(|cx| file_manager::install(cx, desktop));
    let folder = app.read(|r, cx| {
        let tree = r.projects().read(cx).tree();
        tree.selected().expect("the worktree").path.as_str().to_owned()
    });
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "palette.open",
        w,
        cx
    )));
    let rows = listed(&mut app);
    for id in ["worktree.create", "session.goto", "project.add", "tab.rename"] {
        assert!(rows.iter().any(|r| r == id), "{id} is handled and listed: {rows:?}");
    }
    assert!(
        rows.iter().any(|r| r.starts_with("wt:")),
        "the project's worktree is a jump row"
    );
    // Listed exactly when handled: an unhandled action has no row.
    for action in actions::ACTIONS.iter().filter(|a| a.id != actions::PALETTE_OPEN) {
        let handled = app.read(|r, cx| r.handles(action.id, cx));
        assert_eq!(rows.iter().any(|r| r == action.id), handled, "{}", action.id);
    }
    dismiss(&mut app);
    // What brings another tab to the front, or none, whenever the core answers, comes after the actions that need this one.
    let turn = |id: &str| {
        let fronts = ["tab.new", "tab.close", "tab.reopen"]
            .iter()
            .any(|of| id.starts_with(of));
        if fronts {
            1
        } else {
            2 * i32::from(!id.starts_with("tab."))
        }
    };
    let mut rows = rows;
    rows.sort_by_key(|id| turn(id));
    for id in &rows {
        assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
            "palette.open",
            w,
            cx
        )));
        assert!(
            with_root(&mut app, |r, w, cx| r.run_row(id, w, cx)),
            "row {id} has no handler"
        );
        dismiss(&mut app);
    }
    let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
    assert_eq!(
        *opened.borrow(),
        [(program.to_owned(), folder)],
        "the worktree's folder, once"
    );
}

/// AC-PAL-28: what was run from the palette stands on top of the next one, the last first, and Enter runs it again.
#[test]
fn ac_pal_28_the_palette_starts_with_what_was_used_last() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.driver.keys("ctrl-shift-p");
    assert!(!app.driver.text_dump().has("Last used"), "nothing was used yet");
    let first = listed(&mut app)[0].clone();
    app.driver.type_text("reset panel width").keys("enter ctrl-shift-p");
    app.driver.type_text("reset panel sections").keys("enter ctrl-shift-p");
    assert_eq!(
        listed(&mut app)[..3],
        ["panel.reset_sections", "panel.reset_width", first.as_str()]
    );
    assert!(app.driver.text_dump().has("Last used"));
    app.driver.keys("down enter ctrl-shift-p");
    assert_eq!(listed(&mut app)[..2], ["panel.reset_width", "panel.reset_sections"]);
}

/// AC-STATE-24 against a real core: the add-project step lists the folders `fs.complete` finds.
#[test]
fn ac_state_24_add_project_completes_through_the_core() {
    let mut home = Home::new();
    let src = home.root.join("fakehome").join("src");
    for dir in ["zookeepr", "zebra", "other"] {
        std::fs::create_dir_all(src.join(dir)).expect("dir");
    }
    std::fs::write(src.join("zoo.txt"), b"x").expect("file");
    let mut app = App::open(&home);
    app.connected(&mut home);
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "project.add",
        w,
        cx
    )));
    let src = src.to_string_lossy().into_owned();
    app.driver.type_text(&format!("{src}/z"));
    let want = [format!("path:{src}/zebra"), format!("path:{src}/zookeepr")];
    app.wait("the completions", |a| listed(a) == want);
    app.driver.keys("down down enter");
    assert_eq!(
        palette_of(&mut app).map(|p| p.query().to_owned()),
        Some(format!("{src}/zookeepr/"))
    );
    app.wait("the empty folder's completions", |a| listed(a).is_empty());
    app.driver.keys("enter");
    app.wait("the added project", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().projects().len()) == 1
    });
    assert!(palette_of(&mut app).is_none());
}

/// A plain name, `~/…` and an empty field in the add-project step against a real core: the core resolves them at
/// its home (the test's `fakehome`), lists home's folders for them, and adds the folder; a missing folder is
/// refused with its resolved path.
#[test]
fn ac_state_24_add_project_relative_and_home_paths() {
    let mut home = Home::new();
    let fake = home.root.join("fakehome");
    for dir in ["test", "src/app", "tools"] {
        std::fs::create_dir_all(fake.join(dir)).expect("dir");
    }
    let mut app = App::open(&home);
    app.connected(&mut home);
    let added = |a: &mut App| a.read(|r, cx| r.projects().read(cx).tree().projects().len());
    // An empty field lists home's folders.
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "project.add",
        w,
        cx
    )));
    app.wait("home's folders", |a| {
        let rows = listed(a);
        ["path:src", "path:test", "path:tools"]
            .iter()
            .all(|r| rows.iter().any(|x| x == r))
    });
    // A bare name completes in home, and Enter adds that folder.
    app.driver.type_text("te");
    app.wait("the name's completion", |a| listed(a) == ["path:test"]);
    app.driver.type_text("st").keys("enter");
    app.wait("the project", |a| added(a) == 1);
    assert!(palette_of(&mut app).is_none());
    let root = |a: &mut App| {
        a.read(|r, cx| {
            r.projects()
                .read(cx)
                .tree()
                .projects()
                .iter()
                .map(|p| p.project.root.to_string())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(root(&mut app), [fake.join("test").to_string_lossy().into_owned()]);
    // `~/…` completes spelled with the `~/`, and adds the folder under home.
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "project.add",
        w,
        cx
    )));
    app.driver.type_text("~/src/");
    app.wait("the folder under ~", |a| listed(a) == ["path:~/src/app"]);
    app.driver.type_text("app").keys("enter");
    app.wait("the second project", |a| added(a) == 2);
    // A folder that does not exist: the not-found refusal names the resolved path, never "absolute".
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "project.add",
        w,
        cx
    )));
    app.driver.type_text("nope").keys("enter");
    let missing = fake.join("nope").to_string_lossy().into_owned();
    app.wait("the refusal", |a| palette_of(a).is_some_and(|p| p.error().is_some()));
    let message = palette_of(&mut app)
        .and_then(|p| p.error().map(str::to_owned))
        .expect("the refusal's message");
    assert!(message.contains(&missing), "{message}");
    assert!(!message.contains("absolute"), "{message}");
    assert_eq!(added(&mut app), 2);
}

/// The jump rows and the search make a project current; `Ctrl+Shift+N` opens the new-worktree step for it.
#[test]
fn m2_u2_jump_search_and_new_worktree() {
    let mut home = Home::new();
    let fake = home.root.join("fakehome");
    let (alpha, beta) = (fake.join("alpha"), fake.join("beta"));
    std::fs::create_dir_all(&alpha).expect("alpha");
    std::fs::create_dir_all(&beta).expect("beta");
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &alpha);
    add_project(&mut app, &beta);
    let current = |a: &mut App| a.read(|r, cx| r.projects().read(cx).tree().selected().map(|w| w.name.clone()));
    assert_eq!(current(&mut app).as_deref(), Some("beta"));
    // The command palette's jump row.
    app.driver.keys("ctrl-shift-p").type_text("alpha");
    let rows = listed(&mut app);
    let jump = rows
        .iter()
        .position(|r| r.starts_with("wt:"))
        .expect("alpha's jump row");
    for _ in 0..jump {
        app.driver.keys("down");
    }
    app.driver.keys("enter");
    assert_eq!(current(&mut app).as_deref(), Some("alpha"));
    assert!(palette_of(&mut app).is_none());
    // The search: a folder project is one row.
    app.driver.keys("ctrl-shift-o").type_text("beta");
    assert_eq!(listed(&mut app).len(), 1, "{:?}", listed(&mut app));
    app.driver.keys("enter");
    assert_eq!(current(&mut app).as_deref(), Some("beta"));
    // AC-STATE-29: a folder has no branches, so the chord opens no step for it and says why.
    app.driver.keys("ctrl-shift-n");
    assert!(palette_of(&mut app).is_none());
    let why = app.read(|r, _| r.notice().map(|n| n.text.clone()));
    assert!(why.is_some_and(|why| why.contains("git init")));
}

/// FlowsU3's bug: a repository without `origin` creates from the base the core names (its local default), never
/// an assumed `origin/main`; an Enter before that answer is held and runs when it arrives.
#[test]
fn new_worktree_without_a_remote_uses_the_cores_base() {
    let mut home = Home::new();
    let repo = home.root.join("fakehome").join("solo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &repo);
    // Enter at once, before `worktree.branches` answers: the Create is held, then runs from the core's base.
    app.driver.keys("ctrl-shift-n");
    app.driver.type_text("solo-fix").keys("enter");
    app.wait("the held Create to run", |a| palette_of(a).is_none());
    app.wait("the new worktree", |a| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            tree.worktrees().iter().any(|w| w.branch.as_deref() == Some("solo-fix"))
        })
    });
}

/// A root connected to the home's real core as `native` and again as `wsl:Ubuntu` (the same core: completion and
/// add requests reach it under either id), plus `wsl:Arch`, which has no core and never connects.
fn open_envs(home: &Home) -> App {
    let backend = Backend::NoGpu;
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut root = None;
    let logical = (1000.0, 600.0);
    let window = Driver::open_view(&mut cx, logical, notifies.clone(), |window, cx| {
        let r = cx.new(|cx| RootView::new(UiState::default(), None, window, cx));
        root = Some(r.clone());
        r
    });
    let root = root.expect("root");
    let native = home.spec();
    let ubuntu = EnvSpec {
        id: "wsl:Ubuntu".into(),
        name: "Ubuntu".into(),
        launch: native.launch.clone(),
    };
    let arch = EnvSpec {
        id: "wsl:Arch".into(),
        name: "Arch".into(),
        launch: None,
    };
    cx.update_window(window, |_, window, cx| {
        root.update(cx, |root, cx| {
            root.connect(vec![native, ubuntu, arch], Settings::default(), window, cx)
        })
    })
    .expect("connect");
    let fixture = Fixture {
        id: "s-add-project-envs".into(),
        available: "M2".into(),
        base: None,
        scene: "app-root".into(),
        size: Some([logical.0, logical.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, logical, missing, notifies);
    let cores = vec![("native".into(), home.env()), ("wsl:Ubuntu".into(), home.env())];
    App { driver, root, cores }
}

/// The `\\wsl.localhost\<distro>\…` spelling of the Linux path `path`.
fn unc(distro: &str, path: &str) -> String {
    format!(r"\\wsl.localhost\{distro}{}", path.replace('/', r"\"))
}

/// Review P3-2: a WSL UNC prefix is completed by its distro's core with the Linux path, and the rows read in the
/// typed UNC spelling. The "distro" is this host's core under a Linux path, so the case is Linux-only; the routing
/// and the spelling are unit tests on every OS (`tests/unc_routing.rs`, `vm/palette/text.rs`).
#[cfg(target_os = "linux")]
#[test]
fn unc_prefixes_complete_in_their_distro() {
    let mut home = Home::new();
    let src = home.root.join("fakehome").join("src");
    for dir in ["zookeepr", "zebra"] {
        std::fs::create_dir_all(src.join(dir)).expect("dir");
    }
    let src = src.to_string_lossy().into_owned();
    let mut app = open_envs(&home);
    app.connected(&mut home);
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "project.add",
        w,
        cx
    )));
    let typed = unc("Ubuntu", &format!("{src}/z"));
    app.driver.type_text(&typed);
    let want = [
        format!("path:{}", unc("Ubuntu", &format!("{src}/zebra"))),
        format!("path:{}", unc("Ubuntu", &format!("{src}/zookeepr"))),
    ];
    // Until Ubuntu's link is up no request goes out: retyping the last letter asks again.
    app.wait("the distro's completions", |a| {
        let done = listed(a) == want;
        if !done {
            a.driver.keys("backspace").type_text("z");
        }
        done
    });
}

/// Review P2-2: a path whose environment is not connected is not dropped: the step reopens with the reason.
#[test]
fn add_project_to_an_unconnected_environment_says_so() {
    let mut home = Home::new();
    let mut app = open_envs(&home);
    app.connected(&mut home);
    assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
        "project.add",
        w,
        cx
    )));
    let path = unc("Arch", "/home/u/app");
    app.driver.type_text(&path).keys("enter");
    let p = palette_of(&mut app).expect("the step reopens");
    assert_eq!(p.mode(), &Mode::Text(Step::AddProject));
    assert_eq!((p.query(), p.error()), (path.as_str(), Some("Arch is not connected")));
    assert!(app.driver.capture().has_id("palette.error"));
}

/// Runs `git` in `dir` with a fixed identity; panics on failure.
fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=zk",
            "-c",
            "user.email=zk@localhost",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// M2.P9 in the new-worktree step: `worktree.branches` adds the project's other local and `origin` branches, with
/// their age, under `Local branches` and `Remote branches`.
#[test]
fn new_worktree_lists_the_cores_branches() {
    let mut home = Home::new();
    let repo = home.root.join("fakehome").join("app");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&repo, &["branch", "feat/login-sso"]);
    git(&repo, &["update-ref", "refs/remotes/origin/hotfix/login-fix", "HEAD"]);
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &repo);
    app.driver.keys("ctrl-shift-n");
    app.driver.type_text("login");
    let want = [
        "create:login",
        "create_from:login",
        "branch:feat/login-sso",
        "branch:origin/hotfix/login-fix",
    ];
    app.wait("the core's branches", |a| listed(a) == want);
    let p = palette_of(&mut app).expect("the step");
    let sso = p
        .items()
        .iter()
        .find(|i| i.id == "branch:feat/login-sso")
        .expect("local row");
    assert_eq!(sso.end.as_deref(), Some("now"), "a fresh tip, no counters");
    assert!(p.headings(), "Local and Remote branches");
}
