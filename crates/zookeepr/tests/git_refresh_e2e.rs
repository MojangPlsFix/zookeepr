//! The refresh triggers end to end (M2.G5; D36, R5) on the virtual clock with real git behind `git-shim`: an
//! OSC 133 D refreshes its worktree 300 ms later, a burst once (AC-GIT-14); focus refreshes the selected project
//! at most every 5 s; while unfocused nothing runs for 10 minutes and events only mark stale, refreshed in one
//! pass on the next focus; the 60 s fallback covers the selected project only (AC-GIT-15); every refresh and
//! listing runs read-only git (AC-GIT-18).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::path::{Path, PathBuf};
use std::time::Duration;

use git_fixture::{Repo, s, subcommand, touches};
use serde_json::{Value, json};
use zookeepr_proto::frame::{Frame, Kind};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Hold, Instance, PATIENCE, POLL, TestApp, wait_for};

/// How long a count must hold still to count as settled (polled every 10 ms).
const SETTLE: Duration = Duration::from_millis(300);

fn instance() -> Instance {
    // At `debug` the daemon logs every git it runs.
    git_fixture::serve(
        Instance::builder()
            .git_shim()
            .virtual_clock()
            .bootstrap_env("ZOOKEEPR_LOG", "debug"),
    )
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Refreshes (and listings) of the project at `root`: its `worktree list` invocations.
fn lists(inst: &Instance, root: &Path) -> usize {
    inst.git_shim_log()
        .iter()
        .filter(|l| subcommand(l) == "worktree" && touches(l, root))
        .count()
}

/// Waits until `count` reaches `n`, then checks it stays there.
#[track_caller]
fn settle(what: &str, n: usize, count: impl Fn() -> usize) {
    wait_for(what, PATIENCE, || (count() >= n).then_some(()));
    let mut held = Duration::ZERO;
    while held < SETTLE {
        assert_eq!(count(), n, "{what}");
        std::thread::sleep(POLL);
        held += POLL;
    }
}

/// AC-GIT-18: only read-only git ran.
#[track_caller]
fn assert_read_only(inst: &Instance) {
    for line in inst.git_shim_log() {
        let sub = subcommand(&line);
        let argv: Vec<&str> = line["argv"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let has = |all: &[&str]| all.iter().all(|word| argv.contains(word));
        let ok = match sub.as_str() {
            "--version" | "rev-parse" | "for-each-ref" | "status" => true,
            "worktree" => argv.iter().skip_while(|a| **a != "worktree").nth(1) == Some(&"list"),
            // The line count of the selected worktree.
            "ls-files" => has(&["--no-optional-locks", "core.fsmonitor=false"]),
            "diff-index" | "diff-files" => has(&[
                "--no-optional-locks",
                "core.fsmonitor=false",
                "--no-ext-diff",
                "--no-textconv",
            ]),
            _ => false,
        };
        assert!(ok, "a refresh or listing ran {argv:?}");
        assert!(!argv.contains(&"--left-right"), "{argv:?}");
    }
}

/// `app.view` of a visible window.
fn view(app: &mut TestApp, focused: bool, project: &Value) {
    app.ok(
        "app.view",
        json!({"visible": true, "focused": focused, "selected_project": project}),
    );
}

/// Text `emit` prints after the marks.
const PARSED: &str = "zk-marks-parsed";

/// Runs `zk-emit --text <escaped>` in `cwd` and waits until the daemon's VT shows the text after it: the marks
/// before it were parsed, and so handed to the triggers, by then. (A program's exit is no such point: ConPTY
/// reports it independently of the output still being drained.)
fn emit(inst: &Instance, app: &mut TestApp, cwd: &Path, escaped: &str) {
    let emit = s(&inst.helper("zk-emit"));
    let text = format!("{escaped}{PARSED}");
    let id = app.terminal(&[&emit, "--text", &text], Some(cwd));
    wait_for("the daemon to parse the marks", PATIENCE, || {
        app.read(&id, 5)["text"]
            .as_str()
            .is_some_and(|t| t.contains(PARSED))
            .then_some(())
    });
}

const D: &str = "\\e]133;D;0\\x07";

struct Setup {
    inst: Instance,
    repo: Repo,
    a: PathBuf,
    project: Value,
}

/// A git project with a linked worktree `a`, added and listed, its add-time refresh settled.
fn setup() -> Setup {
    let inst = instance();
    let repo = Repo::new(&inst.path("t"));
    let a = repo.root.parent().unwrap().join("app.worktrees").join("a");
    repo.linked(&a, "feat");
    let project = ok(&inst, &["project", "add", &s(&repo.root)]);
    settle("the add's listing and refresh", 2, || lists(&inst, &repo.root));
    Setup {
        inst,
        repo,
        a,
        project: project["id"].clone(),
    }
}

#[test]
fn osc133_d_refreshes_worktree() {
    // AC-GIT-14 (e2e).
    let Setup { inst, repo, a, project } = setup();
    let clock = inst.clock();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    view(&mut app, true, &project);
    settle("the focus refresh", 3, || lists(&inst, &repo.root));

    // One OSC 133 D in worktree A: one refresh, 300 ms later.
    emit(&inst, &mut app, &a, D);
    clock.advance(Duration::from_millis(299));
    settle("nothing before the debounce", 3, || lists(&inst, &repo.root));
    clock.advance(Duration::from_millis(1));
    settle("one refresh at t + 300 ms", 4, || lists(&inst, &repo.root));
    if cfg!(windows) {
        // Per worktree on Windows: G5 ran only in A for this refresh (its G5 ends after its G3 is logged).
        let statuses = wait_for("the refresh's G5", PATIENCE, || {
            let log = inst.git_shim_log();
            let last_list = log.iter().rposition(|l| subcommand(l) == "worktree")?;
            let statuses: Vec<Value> = log[last_list..]
                .iter()
                .filter(|l| subcommand(l) == "status")
                .cloned()
                .collect();
            (!statuses.is_empty()).then_some(statuses)
        });
        assert!(statuses.iter().all(|l| touches(l, &a)), "{statuses:?}");
    }

    // Five marks in one burst: one refresh.
    emit(&inst, &mut app, &a, &D.repeat(5));
    clock.advance(Duration::from_millis(300));
    settle("one refresh for the burst", 5, || lists(&inst, &repo.root));

    // OSC 7 inside A refreshes it; outside every worktree the project is listed again.
    #[cfg(unix)]
    {
        for (n, dir) in [(6, format!("{}/src", s(&a))), (7, "/".to_owned())] {
            emit(&inst, &mut app, &a, &format!("\\e]7;file://localhost{dir}\\x07"));
            // The cwd report is coalesced (≤ 4 Hz) on the same clock before the 300 ms debounce starts.
            clock.advance(Duration::from_millis(300));
            clock.advance(Duration::from_millis(300));
            settle(&format!("the OSC 7 refresh for {dir}"), n, || lists(&inst, &repo.root));
        }
    }
    let base = if cfg!(unix) { 7 } else { 5 };

    // Focus again 2 s after the last focus refresh: nothing; 5 s after it: a refresh.
    view(&mut app, false, &project);
    let gap = if cfg!(unix) { 200 } else { 1_400 };
    clock.advance(Duration::from_millis(gap));
    view(&mut app, true, &project);
    settle("no focus refresh within 5 s", base, || lists(&inst, &repo.root));
    view(&mut app, false, &project);
    clock.advance(Duration::from_millis(3_000));
    view(&mut app, true, &project);
    settle("a focus refresh 5 s after the first", base + 1, || {
        lists(&inst, &repo.root)
    });
    assert_read_only(&inst);
}

#[test]
fn unfocused_ten_minutes_no_git() {
    // AC-GIT-15 (e2e) and R5.
    let Setup { inst, repo, a, project } = setup();
    let other = Repo::at(&inst.path("q"), "q");
    ok(&inst, &["project", "add", &s(&other.root)]);
    settle("the other project's add", 2, || lists(&inst, &other.root));
    // A barrier: an explicit refresh returns only after any refresh in flight (the adds' status scans may
    // still run after their G3 was logged) and its own are applied, so no git runs from here on.
    ok(&inst, &["worktree", "list", "--refresh"]);
    let clock = inst.clock();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    view(&mut app, false, &project);
    let block = s(&inst.helper("zk-test-block"));
    app.terminal(&[&block], Some(&repo.root));
    let quiet = inst.git_shim_log().len();
    let log_from = inst.core_log().len();
    assert!(inst.core_log().contains("git run"), "the adds' git is in core.log");
    emit(&inst, &mut app, &a, D);
    for _ in 0..10 {
        clock.advance(Duration::from_secs(60));
    }
    settle("no git while unfocused", quiet, || inst.git_shim_log().len());
    let unfocused_log = inst.core_log().get(log_from..).expect("the log only grows").to_owned();
    assert!(
        !unfocused_log.contains("git "),
        "core.log has no git span:\n{unfocused_log}"
    );

    // The next focus refreshes the stale worktree and the selection in one pass.
    view(&mut app, true, &project);
    settle("one refresh on focus", 4, || lists(&inst, &repo.root));

    // The fallback: the selected project every 60 s while focused, never another one.
    for (minute, n) in [(1, 5), (2, 6)] {
        clock.advance(Duration::from_secs(60));
        settle(&format!("the fallback at {minute} min"), n, || lists(&inst, &repo.root));
    }
    assert_eq!(
        lists(&inst, &other.root),
        3,
        "the timer never refreshes another project"
    );

    // Unfocused again: the timer is cleared; an explicit request still runs.
    view(&mut app, false, &project);
    clock.advance(Duration::from_secs(600));
    settle("no timer while unfocused", 6, || lists(&inst, &repo.root));
    ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    assert_eq!(lists(&inst, &repo.root), 7);
    assert_read_only(&inst);
}

#[test]
fn app_eof_clears_the_timer() {
    // AC-GIT-15: app EOF.
    let Setup {
        inst, repo, project, ..
    } = setup();
    let clock = inst.clock();
    let mut app = TestApp::connect(&inst);
    view(&mut app, true, &project);
    settle("the focus refresh", 3, || lists(&inst, &repo.root));
    // A CLI connection keeps the daemon from its idle exit while the app leaves.
    let mut keeper = RawConn::connect_as(inst.socket(), "cli").unwrap();
    drop(app);
    wait_for("the app's EOF", PATIENCE, || {
        match keeper.call("status", json!({})).unwrap() {
            Reply::Ok(status) => status.get("app").is_none_or(Value::is_null).then_some(()),
            other => panic!("status: {other:?}"),
        }
    });
    clock.advance(Duration::from_secs(180));
    settle("no fallback after EOF", 3, || lists(&inst, &repo.root));
    assert_read_only(&inst);
}

#[test]
fn held_listing_never_stalls_the_link() {
    // A G3 held by the shim keeps its `worktree.list` waiting, while the same link's attach stream still
    // carries input and output: git runs off the connection's reader thread.
    let inst = git_fixture::serve(Instance::builder().git_shim().bootstrap_env("SHIM_GATE", "test/gate"));
    let repo = Repo::new(&inst.path("t"));
    ok(&inst, &["project", "add", &s(&repo.root)]);
    let mut app = TestApp::connect(&inst);
    let shell = app.shell("");
    let stream = app.attach(&shell, 80, 24, true);
    app.until_painted(stream);
    let mut hold = Hold::new(inst.home());
    let gate = inst.path("test").join("gate");
    std::fs::write(&gate, format!("{}\nworktree\n", hold.arg())).unwrap();
    let request = json!({"id": 9_000, "m": "worktree.list", "p": {"refresh": true}});
    app.send(&Frame::new(0, Kind::Msg, serde_json::to_vec(&request).unwrap()).unwrap());
    hold.wait_reached();
    std::fs::remove_file(&gate).unwrap();
    // A native program, so PowerShell sets the exit code too.
    let echo = app.run_in_shell(
        stream,
        if cfg!(windows) {
            "cmd /c echo flowing"
        } else {
            "echo flowing"
        },
    );
    assert_eq!((echo.exit, echo.stdout.trim()), (0, "flowing"));
    hold.release();
    let list = app.ok("worktree.list", json!({"project": "app"}));
    assert_eq!(list[0]["path"], s(&repo.root));
}

#[test]
fn refresh_runs_read_only_commands() {
    // AC-GIT-18: a dirty, locked, detached project refreshed by every path.
    let Setup { inst, repo, a, project } = setup();
    std::fs::write(a.join("f.txt"), "dirty\n").unwrap();
    std::fs::write(a.join("new.txt"), "new\n").unwrap();
    let b = repo.root.parent().unwrap().join("app.worktrees").join("b");
    repo.git(&repo.root, &["worktree", "add", "-q", "--detach", &s(&b)]);
    repo.git(&repo.root, &["worktree", "lock", "--reason", "usb", &s(&b)]);
    let clock = inst.clock();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    // The dirty worktree is the selected one, so its lines are counted too.
    ok(&inst, &["worktree", "list", "--refresh"]);
    let listed = ok(&inst, &["worktree", "list"]);
    let path = s(&a);
    let selected = listed.as_array().unwrap().iter().find(|w| w["path"] == path.as_str());
    app.ok(
        "app.view",
        json!({"visible": true, "focused": true, "selected_project": project,
            "selected_worktree": selected.unwrap()["id"]}),
    );
    wait_for("the line count", PATIENCE, || {
        let log = inst.git_shim_log();
        log.iter().any(|line| subcommand(line) == "diff-files").then_some(())
    });
    emit(&inst, &mut app, &a, D);
    clock.advance(Duration::from_secs(61));
    // The explicit refresh returns once its run (or the rerun it joined) is applied.
    ok(&inst, &["worktree", "list", "--refresh"]);
    ok(&inst, &["worktree", "list"]);
    // Triggers arriving while a refresh runs merge into its one rerun, so only the add's two listings and the
    // explicit request's are certain.
    let n = lists(&inst, &repo.root);
    assert!(n >= 3, "the add listed twice and the explicit request once: {n}");
    settle("the last refresh", n, || lists(&inst, &repo.root));
    assert_read_only(&inst);
}

/// AC-SSH-88: two computers on one core, each at its own project. Both stay fresh, whichever got the focus last.
#[test]
fn the_projects_of_two_apps_are_both_refreshed() {
    let Setup {
        inst, repo, project, ..
    } = setup();
    let other = Repo::new(&inst.path("u"));
    let added = ok(&inst, &["project", "add", &s(&other.root), "--name", "other"]);
    settle("the second add's", 2, || lists(&inst, &other.root));
    let counts = || (lists(&inst, &repo.root), lists(&inst, &other.root));
    let [mut desk, mut laptop] = [(); 2].map(|()| {
        let mut app = TestApp::connect(&inst);
        app.subscribe();
        app
    });
    view(&mut desk, true, &project);
    settle("the desk's focus", 3, || counts().0);
    view(&mut laptop, true, &added["id"]);
    settle("the laptop's focus", 3, || counts().1);
    inst.clock().advance(Duration::from_secs(60));
    settle("the desk's project by the timer", 4, || counts().0);
    settle("the laptop's project by the timer", 4, || counts().1);

    view(&mut laptop, false, &added["id"]);
    inst.clock().advance(Duration::from_secs(60));
    settle("the desk's goes on", 5, || counts().0);
    settle("nobody looks at the laptop's", 4, || counts().1);
}
