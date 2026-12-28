//! What is there right after a start with the sidebar left open on the changes (AC-FILES-40): the worktree the user left, from
//! the first frame, and what changed in it without a click, whatever core answers and however slow git is elsewhere.

use std::path::PathBuf;

use zookeepr_app::vm::files::state::Side;
use zookeepr_proto::model::{ProjectView, Worktree};

use super::live::git;
use crate::conn::{App, Home};
use crate::env_snapshot::{connect, native_key, open, seed};
use crate::harness::{Backend, zookeepr_bin};
use crate::panel::state_dir;

/// Repositories the core knows, each with a linked worktree, and the app's state as its last run left it.
struct Left {
    home: Home,
    state: PathBuf,
    /// The folder of the worktree he was at, and its id: `a`, linked to the first repository.
    dir: PathBuf,
    here: String,
}

fn left(name: &str, repositories: usize) -> Left {
    let home = Home::new();
    crate::harness::report::untimed(|| home.start_core());
    let folder = |n: usize| home.root.join("fakehome").join(format!("work{n}"));
    for n in 0..repositories {
        let dir = folder(n);
        std::fs::create_dir_all(&dir).expect("the folder");
        std::fs::write(dir.join("a.txt"), "one\n").expect("a file");
        git(&home, &dir, &["init", "-q", "-b", "main"]);
        git(&home, &dir, &["add", "."]);
        git(&home, &dir, &["commit", "-qm", "first"]);
        let linked = home.root.join("fakehome").join(format!("linked{n}"));
        let linked = linked.to_str().expect("UTF-8");
        git(
            &home,
            &dir,
            &["worktree", "add", "-q", "-b", &format!("side{n}"), linked],
        );
        home.cli(&["project", "add", dir.to_str().expect("UTF-8")], &[]);
    }
    let dir = home.root.join("fakehome").join("linked0");
    std::fs::write(dir.join("a.txt"), "two\n").expect("a change");

    let read = |args: &[&str]| home.cli(args, &[]);
    let projects: Vec<ProjectView> = serde_json::from_value(read(&["project", "list"])).expect("projects");
    let worktrees: Vec<Worktree> = serde_json::from_value(read(&["worktree", "list", "--refresh"])).expect("worktrees");
    let at = worktrees.iter().find(|w| w.branch.as_deref() == Some("side0"));
    let at = at.expect("the worktree");
    let (here, project) = (at.id.as_str().to_owned(), at.project.as_str().to_owned());
    let state = state_dir(name);
    seed(&state, native_key(), (projects, worktrees, Vec::new()));
    let ui = serde_json::json!({
        "version": 3,
        "files": { "visible": true, "side": "changes" },
        "selected_env": "native",
        "selection": { "native": { "project": project, "worktree": here } },
    });
    std::fs::write(state.join("ui.json"), ui.to_string()).expect("ui.json");
    Left { home, state, dir, here }
}

/// The app started on `left`, with `zookeepr` as the one that came with it.
fn start(left: &Left, zookeepr: PathBuf) -> App {
    let (mut driver, root) = open(Backend::NoGpu, &left.state, None);
    let mut spec = left.home.spec();
    if let Some(launch) = spec.launch.as_mut() {
        launch.zookeepr = Some(zookeepr);
    }
    connect(&mut driver, &root, vec![spec]);
    App {
        driver,
        root,
        cores: Vec::new(),
    }
}

/// The sidebar is there on the side he left, for the worktree he left.
fn sidebar_is_his(app: &mut App, left: &Left) {
    let (open, side, place, selected) = app.read(|r, cx| {
        let hub = r.files_hub().read(cx);
        (
            r.files_open(cx),
            hub.files().showing().list,
            hub.place().map(|place| place.worktree.clone()),
            r.selected_worktree(cx),
        )
    });
    assert_eq!((open, side), (true, Some(Side::Changes)));
    assert_eq!(
        (place.as_ref(), selected.as_ref()),
        (Some(&left.here), Some(&left.here))
    );
    assert!(app.driver.layout().has_id("files.head"));
}

fn changes_are_there(app: &mut App) -> bool {
    app.driver.layout().has_id("changes.row:unstaged/a.txt")
        && app.read(|r, cx| r.files_hub().read(cx).files().bases().is_some())
}

/// The worktree on `branch` as the panel has it.
#[cfg(unix)]
fn worktree(r: &zookeepr_app::ui::root::RootView, cx: &gpui::App, branch: &str) -> Option<Worktree> {
    let tree = r.projects().read(cx).tree();
    let of = |w: &&Worktree| w.branch.as_deref() == Some(branch);
    tree.worktrees().iter().find(of).cloned()
}

/// After an update: the core is the one from before it and stays, because a terminal runs in it. It takes nothing until it
/// said so, and what the sidebar asked before that was refused and not asked again.
#[test]
fn the_changes_come_by_themselves_from_a_core_of_another_build() {
    let left = left("files-start-older", 1);
    let dir = left.dir.to_str().expect("UTF-8");
    left.home.cli(&["terminal", "new", "--cwd", dir], &[]);
    // Another build is another file.
    let newer = left.home.root.join("zookeepr-newer");
    let mut program = std::fs::read(zookeepr_bin()).expect("the program");
    program.push(0);
    std::fs::write(&newer, program).expect("a copy");

    let mut app = start(&left, newer);
    sidebar_is_his(&mut app, &left);
    app.wait("the changes", |a| {
        let told = a.read(|r, cx| {
            let listed = r.files_hub().read(cx).files().listed();
            listed.and_then(|listed| listed.err().map(str::to_owned))
        });
        assert_eq!(told, None, "nothing failed");
        changes_are_there(a)
    });
    assert!(app.banner().is_some(), "the core is still the older one");

    // Its successor is of its build too, and asks for the same while the app connects again.
    let pid = app.read(|r, _| r.core_pid());
    left.home.restart_core();
    std::fs::write(left.dir.join("b.txt"), "new\n").expect("another change");
    app.wait("what changed meanwhile", |a| {
        a.read(|r, _| r.core_pid().is_some() && r.core_pid() != pid)
            && a.driver.layout().has_id("changes.row:unstaged/b.txt")
    });

    // From the tray.
    let (root, window) = (app.root.clone(), app.driver.window);
    let cx = &mut app.driver.cx;
    cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    // What is asked on the way out is answered before the change.
    app.wait("no question on its way", |a| {
        a.read(|r, cx| r.files_hub().read(cx).files().at_rest())
    });
    let cx = &mut app.driver.cx;
    std::fs::write(left.dir.join("c.txt"), "new\n").expect("another change");
    cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.attach_window(window, cx))
    })
    .expect("the window");
    sidebar_is_his(&mut app, &left);
    app.wait("what changed in the tray", |a| {
        a.driver.layout().has_id("changes.row:unstaged/c.txt")
    });
}

/// A new core that knows no branch yet, and a git that does not answer for any status but that of the worktree he looks at:
/// more slow repositories than git processes run at once.
#[cfg(unix)]
#[test]
fn a_slow_git_holds_back_nothing_of_the_worktree_he_looks_at() {
    use std::os::unix::fs::PermissionsExt as _;

    let left = left("files-start-slow", 3);
    left.home.cli(&["core", "stop"], &[]);
    // Meanwhile a branch got another name.
    let other = left.home.root.join("fakehome").join("linked2");
    git(&left.home, &other, &["branch", "-m", "renamed"]);
    let real = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .expect("git");
    let gate = left.home.root.join("gate");
    std::fs::write(&gate, "").expect("the gate");
    let bin = left.home.root.join("fakebin");
    std::fs::create_dir_all(&bin).expect("fakebin");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in\n*\" -C {} \"*) ;;\n*\" status \"*) while [ -e {} ]; do sleep 0.05; done ;;\nesac\nexec {} \"$@\"\n",
        left.dir.display(),
        gate.display(),
        real.display(),
    );
    std::fs::write(bin.join("git"), script).expect("git");
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).expect("chmod");

    // The core takes the git of his login shell, once that has answered: it finds the harness beside it then.
    left.home.harnesses(&["claude"]);
    crate::harness::report::untimed(|| {
        left.home.start_core();
        let found = || {
            let status = left.home.cli(&["core", "status"], &[]);
            status["harnesses"].as_array().is_some_and(|found| !found.is_empty())
        };
        let end = std::time::Instant::now() + zookeepr_testkit::PATIENCE;
        while !found() {
            assert!(std::time::Instant::now() < end, "the login shell did not answer");
            std::thread::sleep(zookeepr_testkit::POLL);
        }
    });

    let mut app = start(&left, zookeepr_bin());
    sidebar_is_his(&mut app, &left);
    assert!(app.driver.layout().has_id("changes.note"), "it says that it loads");
    app.wait("the changes, the branches and the numbers of his", |a| {
        let (stays, his, new) = a.read(|r, cx| {
            let of = |branch| worktree(r, cx, branch);
            (
                ["main", "side0", "side1"].iter().all(|branch| of(branch).is_some()),
                of("side0").is_some_and(|w| w.status.is_some_and(|status| status.unstaged == 1)),
                of("renamed").is_some(),
            )
        });
        assert!(stays, "a branch that was known is gone");
        his && new && changes_are_there(a)
    });
    assert!(
        app.read(|r, cx| worktree(r, cx, "side1").expect("it").status.is_none()),
        "git is still busy there"
    );

    std::fs::remove_file(&gate).expect("open the gate");
    app.wait("the others", |a| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            tree.worktrees().len() == 6 && tree.worktrees().iter().all(|w| w.status.is_some())
        })
    });
}
