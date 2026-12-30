//! `project.clone` (user, 2026-12-28; AC-PROJ-37 to 41) against git's own server on this machine, with a stand-in `ssh`: where
//! a clone goes, the sign-in over SSH, and that a cancel, a failure, a stop or a killed core leaves nothing behind.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use git_fixture::{git, s};
use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::git_server::{GitServer, Mood};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

/// A name as people give them.
const NAME: &str = "Prüf stand";

/// An instance and a server with the repositories [`NAME`], `o/zoo` (big enough to have a middle) and `empty`.
struct Setup {
    inst: Instance,
    server: GitServer,
}

fn setup() -> Setup {
    with(Instance::builder())
}

fn with(builder: zookeepr_testkit::InstanceBuilder) -> Setup {
    // On Windows a core of a test has no git without it.
    let inst = builder.git_shim().build();
    let srv = inst.path("srv");
    let seed = inst.path("seed");
    fs::create_dir_all(srv.join("o")).unwrap();
    fs::create_dir_all(&seed).unwrap();
    fs::write(
        inst.path("gitconfig"),
        "[user]\n\tname = zk\n\temail = zk@example.invalid\n[init]\n\tdefaultBranch = main\n",
    )
    .unwrap();
    let base = inst.home().root().to_owned();
    git(&base, &seed, &["init", "-q"]);
    fs::write(seed.join("read me.txt"), "hello\n").unwrap();
    // Nothing that packs small, so that half a pack is a lot.
    let mut n = 1u64;
    let noise: Vec<u8> = std::iter::repeat_with(|| {
        n = n
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        n.to_le_bytes()
    })
    .take(1 << 17)
    .flatten()
    .collect();
    fs::write(seed.join("noise.bin"), noise).unwrap();
    git(&base, &seed, &["add", "."]);
    git(&base, &seed, &["commit", "-q", "-m", "one"]);
    for name in ["o/zoo.git", "p/zoo.git", &format!("{NAME}.git")] {
        git(&base, &base, &["clone", "-q", "--bare", "seed", &s(&srv.join(name))]);
    }
    git(&base, &base, &["init", "-q", "--bare", &s(&srv.join("empty.git"))]);
    let server = GitServer::start(&srv);
    inst.start_daemon_direct();
    Setup { inst, server }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("{}: {err}", dir.display()))
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

impl Setup {
    fn work(&self) -> PathBuf {
        self.inst.path("work")
    }

    fn cli(&self, args: &[&str]) -> zookeepr_testkit::CliOutput {
        self.inst.cli().args(args.iter().copied()).run()
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> Value {
        self.cli(args).assert_ok().clone()
    }

    fn journal(&self) -> Value {
        let text = fs::read(self.inst.state().join("clones.json")).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    /// Nothing of a clone is left, on the disk or in the note of it.
    #[track_caller]
    fn assert_clean(&self, dir: &Path, left: &[&str]) {
        assert_eq!(names(dir), left);
        assert_eq!(self.journal().get("clones"), None, "{}", self.journal());
    }

    /// Starts a clone of `o/zoo` to `<work>/zoo` over `app` and waits until half of it came; its op.
    fn halfway(&self, app: &mut TestApp) -> String {
        fs::create_dir_all(self.work()).unwrap();
        self.server.mood(Mood::StopsHalfway);
        let ask = json!({"address": self.server.url("o/zoo.git"), "path": s(&self.work().join("zoo"))});
        let Reply::Op(op) = app.call("project.clone", ask) else {
            panic!("a long operation");
        };
        app.until("half of it", |app| {
            clones(app).is_some_and(|clones| clones[0]["step"] == "receiving")
        });
        op.as_str().to_owned()
    }

    /// The end of operation `op`.
    fn end(&self, app: &mut TestApp, op: &str) -> Value {
        wait_for("the clone's end", PATIENCE, || {
            let poll = app.ok("op.result", json!({"op": op}));
            (poll["state"] == "done").then(|| poll["result"].clone())
        })
    }
}

/// What the last `core` event says of the clones.
fn clones(app: &TestApp) -> Option<Value> {
    let events = app
        .events
        .iter()
        .rev()
        .map(|event| serde_json::to_value(event).unwrap());
    let core = events.into_iter().find(|event| event["ev"] == "core")?;
    core.get("clones").cloned()
}

/// Whether the process the journal names runs.
fn git_runs(process: &Value) -> bool {
    let pid = u32::try_from(process["pid"].as_u64().unwrap()).unwrap();
    zookeepr_testkit::procs::alive(pid, process["start"].as_u64().unwrap())
}

#[test]
fn a_repository_goes_into_the_folder_that_is_chosen() {
    let t = setup();
    let mut app = TestApp::connect(&t.inst);
    let mut plan = |path: &str, chosen: &str| {
        let plan = app.ok(
            "project.clone_plan",
            json!({"address": t.server.url(path), "path": chosen}),
        );
        (plan["path"].as_str().unwrap().to_owned(), plan["exists"] == true)
    };
    let home = t.inst.path("home");
    let work = t.work();
    fs::create_dir_all(work.join("empty")).unwrap();
    let there = |path: &Path, exists: bool| (s(path), exists);
    let named = format!("{NAME}.git");
    assert_eq!(plan(&named, "~"), there(&home.join(NAME), false));
    assert_eq!(plan(&named, &s(&work)), there(&work.join(NAME), false));
    assert_eq!(plan(&named, &format!("{}/", s(&work))), there(&work.join(NAME), false));
    assert_eq!(
        plan(&named, &s(&work.join("empty"))),
        there(&work.join("empty").join(NAME), false),
        "an empty folder is one like any other"
    );
    assert_eq!(
        plan(&named, &s(&work.join("new/deep"))),
        there(&work.join("new").join("deep"), false)
    );

    let zoo = work.join("zoo");
    let done = t.ok(&["project", "clone", &t.server.url("o/zoo.git"), &s(&zoo)]);
    assert_eq!(
        (&done["root"], &done["kind"], &done["cloned"], &done["default_branch"]),
        (&json!(s(&zoo)), &json!("git"), &json!(true), &json!("main"))
    );
    t.assert_clean(&work, &["empty", "zoo"]);
    assert_eq!(names(&zoo), [".git", "noise.bin", "read me.txt"]);
    // It is there now, whether the folder around it is chosen or it; another one of that name gets the next.
    for chosen in [&work, &zoo] {
        assert_eq!(plan("o/zoo", &s(chosen)), there(&zoo, true));
    }
    assert_eq!(plan("p/zoo.git", &s(&work)), there(&work.join("zoo-2"), false));
}

/// As `git clone` does it: into the folder the command is run in.
#[test]
fn a_command_without_a_folder_clones_into_its_own() {
    let t = setup();
    fs::create_dir_all(t.work()).unwrap();
    let clone = |path: &str| {
        let address = t.server.url(path);
        t.inst.cli().cwd(t.work()).args(["project", "clone", &address]).run()
    };
    let done = clone(&format!("{NAME}.git")).assert_ok().clone();
    assert_eq!(
        (&done["root"], &done["name"]),
        (&json!(s(&t.work().join(NAME))), &json!(NAME))
    );
    let again = clone(&format!("{NAME}.git")).assert_ok().clone();
    assert_eq!((&again["id"], &again["cloned"]), (&done["id"], &json!(false)));
    clone("o/zoo.git").assert_ok();
    let refused = clone("p/zoo.git").assert_err("path_exists").clone();
    assert!(refused["hint"].as_str().unwrap().contains("zoo-2"), "{refused}");
    // An empty repository is a project too.
    assert_eq!(clone("empty.git").assert_ok()["kind"], "git");
    t.assert_clean(&t.work(), &[NAME, "empty", "zoo"]);
}

#[test]
fn a_folder_that_was_there_is_filled_or_left_alone() {
    let t = setup();
    let (mine, empty) = (t.work().join("mine"), t.work().join("empty"));
    for dir in [&mine, &empty] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(mine.join("file"), "mine").unwrap();
    let clone = |path: &str, to: &Path| t.cli(&["project", "clone", &t.server.url(path), &s(to)]);
    let refused = clone("o/zoo.git", &mine).assert_err("path_exists").clone();
    assert!(refused["hint"].as_str().unwrap().contains("mine-2"), "{refused}");
    assert_eq!(names(&mine), ["file"]);

    clone("o/nothing.git", &empty).assert_err("git_failed");
    t.assert_clean(&empty, &[]);
    clone("o/nothing.git", &t.work().join("new/deep/zoo")).assert_err("git_failed");
    t.assert_clean(&t.work(), &["empty", "mine"]);
    clone("o/zoo.git", &empty).assert_ok();
    t.assert_clean(&empty, &[".git", "noise.bin", "read me.txt"]);
}

#[test]
fn what_is_no_address_of_a_repository_is_refused_and_a_secret_is_nowhere() {
    let t = setup();
    let secret = "hunter2hunter2";
    for address in [
        "ext::sh -c id",
        &format!("file://{}", s(&t.inst.path("srv/o/zoo.git"))),
        "o/zoo",
        "https://github.com",
        &format!("http://ada:{secret}@127.0.0.1/zoo.git"),
    ] {
        let out = t.cli(&["project", "clone", address, &s(&t.work().join("zoo"))]);
        let err = out.assert_err("bad_request").to_string();
        assert!(!err.contains(secret), "{err}");
    }
    assert!(!t.work().exists());
    assert!(!t.inst.core_log().contains(secret));
    // After a redirect only what the address itself may use.
    t.server
        .mood(Mood::Redirects(format!("file://{}", s(&t.inst.path("srv")))));
    t.cli(&[
        "project",
        "clone",
        &t.server.url("o/zoo.git"),
        &s(&t.work().join("zoo")),
    ])
    .assert_err("git_failed");
    let other = GitServer::start(&t.inst.path("srv"));
    t.server
        .mood(Mood::Redirects(other.url("").trim_end_matches('/').to_owned()));
    t.ok(&[
        "project",
        "clone",
        &t.server.url("o/zoo.git"),
        &s(&t.work().join("zoo")),
    ]);
}

/// AC-PROJ-37, AC-PROJ-38: a bare repository's files, checked out as the `.git` of the folder that was chosen, would be the
/// configuration git reads there, and that runs commands.
#[test]
fn no_checkout_becomes_a_git_directory() {
    let t = setup();
    fs::create_dir_all(t.work()).unwrap();
    fs::create_dir_all(t.inst.path("app/.git")).unwrap();
    let before = t.server.requests().len();
    let mut app = TestApp::connect(&t.inst);
    for name in [
        "o/.git%20",
        "o/%2egit%2e",
        "o/.GIT",
        "o/git~1",
        "o/.git::$INDEX_ALLOCATION",
    ] {
        let address = t.server.url(name);
        t.cli(&["project", "clone", &address, &s(&t.work().join("zoo"))])
            .assert_err("bad_request");
        for method in ["project.clone_plan", "project.clone"] {
            let ask = json!({"address": address, "path": s(&t.work()), "into": true});
            let refused = match app.call(method, ask) {
                Reply::Err(err) => serde_json::to_value(err).unwrap(),
                Reply::Op(op) => t.end(&mut app, op.as_str())["err"].clone(),
                other => panic!("{other:?}"),
            };
            assert_eq!(refused["code"], "bad_request", "{method} {name}: {refused}");
        }
    }
    // Nor does the folder he chooses make it one.
    for folder in [
        t.work().join(".git"),
        t.inst.path("app/.git"),
        t.inst.path("app/.git/zoo"),
    ] {
        let refused = t.cli(&["project", "clone", &t.server.url("o/zoo.git"), &s(&folder)]);
        let why = refused.assert_err("bad_request")["message"].to_string();
        assert!(why.contains("Git directory"), "{why}");
    }
    let ask = json!({"address": t.server.url("o/zoo.git"), "path": s(&t.inst.path("app/.git"))});
    let Reply::Err(refused) = app.call("project.clone_plan", ask) else {
        panic!("it is planned")
    };
    assert_eq!(refused.detail.as_deref(), Some("folder"), "that step opens again");
    assert_eq!(t.server.requests().len(), before, "nothing was asked for");
    t.assert_clean(&t.work(), &[]);
    assert_eq!(names(&t.inst.path("app/.git")), Vec::<String>::new());
}

/// No name of a repository meets what zookeepr itself puts beside its checkout.
#[test]
fn a_repository_may_be_called_anything_else() {
    let t = setup();
    let base = t.inst.home().root().to_owned();
    for name in ["probe", "checkout"] {
        let bare = s(&t.inst.path("srv").join(format!("{name}.git")));
        git(&base, &base, &["clone", "-q", "--bare", "seed", &bare]);
        let to = t.work().join(name);
        t.ok(&["project", "clone", &t.server.url(&format!("{name}.git")), &s(&to)]);
        assert_eq!(names(&to), [".git", "noise.bin", "read me.txt"]);
    }
    t.assert_clean(&t.work(), &["checkout", "probe"]);
}

/// A submodule's address is the repository's word, not the user's; nothing of it is fetched, whatever his git does else.
#[test]
fn submodules_are_not_fetched() {
    let t = setup();
    let (base, seed) = (t.inst.home().root().to_owned(), t.inst.path("seed"));
    let sub = t.server.url("p/zoo.git");
    git(&base, &seed, &["submodule", "add", "-q", &sub, "sub"]);
    git(&base, &seed, &["commit", "-q", "-m", "sub"]);
    git(&base, &seed, &["push", "-q", &s(&t.inst.path("srv/o/zoo.git")), "main"]);
    fs::write(t.inst.path("home/.gitconfig"), "[submodule]\n\trecurse = true\n").unwrap();
    let before = t.server.requests().len();
    let to = t.work().join("zoo");
    t.ok(&["project", "clone", &t.server.url("o/zoo.git"), &s(&to)]);
    assert_eq!(names(&to.join("sub")), Vec::<String>::new());
    let seen = t.server.requests().split_off(before);
    assert!(
        !seen.is_empty() && seen.iter().all(|line| !line.contains("/p/zoo")),
        "{seen:?}"
    );
}

#[test]
fn a_clone_is_cancelled_with_everything_it_began() {
    let t = setup();
    let mut app = TestApp::connect(&t.inst);
    app.subscribe();
    let op = t.halfway(&mut app);
    let told = clones(&app).unwrap()[0].clone();
    assert_eq!((&told["op"], &told["name"]), (&json!(op), &json!("zoo")));
    assert_eq!(names(&t.work()).len(), 1, "only the working folder");
    assert!(!t.work().join("zoo").exists());
    let process = t.journal()["clones"][0]["process"].clone();
    // Everything else goes on.
    app.ok("project.list", json!({}));

    assert_eq!(app.ok("project.clone_cancel", json!({"op": op}))["cancelled"], true);
    let end = t.end(&mut app, &op);
    assert_eq!(end["err"]["detail"], "cancelled", "{end}");
    t.assert_clean(&t.work(), &[]);
    if cfg!(target_os = "linux") {
        assert!(!git_runs(&process));
    }
    app.until("the end is told", |app| clones(app).is_none());
    assert_eq!(app.ok("project.clone_cancel", json!({"op": op}))["cancelled"], false);
    assert_eq!(app.ok("project.list", json!({})), json!([]));
}

#[test]
fn one_target_has_one_clone() {
    let t = setup();
    let mut app = TestApp::connect(&t.inst);
    app.subscribe();
    let op = t.halfway(&mut app);
    let to = s(&t.work().join("zoo"));
    t.cli(&["project", "clone", &t.server.url("p/zoo.git"), &to])
        .assert_err("conflict");
    let plan = app.ok(
        "project.clone_plan",
        json!({"address": t.server.url("p/zoo.git"), "path": to}),
    );
    assert_eq!(plan["path"], json!(format!("{to}-2")));
    // The same request again waits for the clone that runs.
    let asked = json!({"address": t.server.url("o/zoo.git"), "path": to});
    let Reply::Op(second) = app.call("project.clone", asked) else {
        panic!("a long operation")
    };
    app.ok("project.list", json!({}));
    t.server.mood(Mood::Serves);
    let (first, second) = (t.end(&mut app, &op), t.end(&mut app, second.as_str()));
    assert_eq!(first["ok"]["root"], json!(to), "{first}");
    assert_eq!(first["ok"]["id"], second["ok"]["id"], "{second}");
    t.assert_clean(&t.work(), &["zoo"]);
}

#[test]
fn a_restart_ends_a_clone_and_a_silent_one_waits_for_it() {
    let t = setup();
    let mut app = TestApp::connect(&t.inst);
    app.subscribe();
    let op = t.halfway(&mut app);
    t.cli(&["core", "restart", "--if-idle"]).assert_err("busy");
    let mut daemon = t.inst.daemon();
    let process = t.journal()["clones"][0]["process"].clone();
    t.ok(&["core", "restart"]);
    daemon.wait_exit(PATIENCE);
    t.assert_clean(&t.work(), &[]);
    if cfg!(target_os = "linux") {
        assert!(!git_runs(&process));
    }
    drop(op);
}

/// `kill -9`: git runs on without its core, and the next one ends it and deletes what it wrote.
#[cfg(target_os = "linux")]
#[test]
fn the_next_core_cleans_up_after_one_that_was_killed() {
    let t = setup();
    let mut app = TestApp::connect(&t.inst);
    app.subscribe();
    t.halfway(&mut app);
    let process = t.journal()["clones"][0]["process"].clone();
    t.inst.daemon().kill9();
    drop(app);
    assert!(git_runs(&process), "it outlives its core");
    assert_eq!(names(&t.work()).len(), 1);
    t.inst.start_daemon_direct();
    wait_for("nothing is left", PATIENCE, || {
        (names(&t.work()).is_empty() && t.journal().get("clones").is_none()).then_some(())
    });
    assert!(!git_runs(&process));
}

/// Only the core's clock moves: a server may think for long before it answers, less once it began.
#[test]
fn a_silent_server_ends_the_clone_after_minutes() {
    let t = with(Instance::builder().virtual_clock());
    let mut app = TestApp::connect(&t.inst);
    app.subscribe();
    let minutes = |n: u64| t.inst.clock().advance(Duration::from_secs(n * 60));
    let op = t.halfway(&mut app);
    minutes(4);
    assert_eq!(app.ok("op.result", json!({"op": op}))["state"], "pending");
    minutes(2);
    let end = t.end(&mut app, &op);
    assert_eq!(end["err"]["code"], "timeout", "{end}");
    assert!(end["err"]["message"].as_str().unwrap().contains("127.0.0.1"), "{end}");
    t.assert_clean(&t.work(), &[]);

    t.server.mood(Mood::Silent);
    let before = t.server.requests().len();
    let ask = json!({"address": t.server.url("o/zoo.git"), "path": s(&t.work().join("zoo"))});
    let Reply::Op(op) = app.call("project.clone", ask) else {
        panic!("a long operation")
    };
    wait_for("the request", PATIENCE, || {
        (t.server.requests().len() > before).then_some(())
    });
    minutes(14);
    assert_eq!(app.ok("op.result", json!({"op": op.as_str()}))["state"], "pending");
    minutes(2);
    assert_eq!(t.end(&mut app, op.as_str())["err"]["code"], "timeout");
}

/// The window was closed: the next one is told what runs.
#[test]
fn a_window_that_comes_later_is_told() {
    let t = setup();
    let mut app = TestApp::connect(&t.inst);
    app.subscribe();
    let op = t.halfway(&mut app);
    drop(app);
    let mut app = TestApp::connect(&t.inst);
    let snapshot = app.subscribe();
    assert_eq!(snapshot["core"]["clones"][0]["op"], json!(op), "{snapshot}");
    assert_eq!(snapshot["core"]["clones"][0]["step"], "receiving");
    t.server.mood(Mood::Serves);
    let end = t.end(&mut app, &op);
    assert_eq!(end["ok"]["root"], json!(s(&t.work().join("zoo"))), "{end}");
}

#[test]
fn a_failure_waits_for_the_next_window_once() {
    let t = setup();
    fs::create_dir_all(t.work()).unwrap();
    t.server.mood(Mood::Silent);
    let mut app = TestApp::connect(&t.inst);
    let ask = json!({"address": t.server.url("o/nothing.git"), "path": s(&t.work().join("zoo"))});
    let Reply::Op(op) = app.call("project.clone", ask) else {
        panic!("a long operation")
    };
    drop(app);
    wait_for("no window", PATIENCE, || {
        (t.ok(&["status"])["core"]["app_attached"] == false).then_some(())
    });
    t.server.mood(Mood::Serves);
    wait_for("its end", PATIENCE, || {
        let ops = t.ok(&["status"])["ops"].clone();
        let ended = ops
            .as_array()?
            .iter()
            .any(|row| row["op"] == op.as_str() && row["state"] == "done");
        ended.then_some(())
    });
    let told = |inst: &Instance| TestApp::connect(inst).subscribe()["core"].get("clones").cloned();
    let failed = told(&t.inst).expect("the failure")[0].clone();
    assert_eq!(
        (&failed["op"], &failed["error"]["code"]),
        (&json!(op.as_str()), &json!("git_failed"))
    );
    assert!(
        failed["address"].as_str().unwrap().ends_with("/o/nothing.git"),
        "{failed}"
    );
    assert_eq!(told(&t.inst), None);
}

#[test]
fn without_git_the_sentence_says_so() {
    let inst = git_fixture::serve(Instance::builder().without_git());
    let to = inst.path("work/zoo");
    let out = inst
        .cli()
        .args(["project", "clone", "https://h.invalid/zoo.git", &s(&to)])
        .run();
    let err = out.assert_err("git_missing").clone();
    assert!(
        err["message"].as_str().unwrap().contains("Git is not installed"),
        "{err}"
    );
    assert!(!inst.path("work").exists());
}

/// Over SSH, by a stand-in for the program: it writes down how it was called, and serves the folder `srv` or refuses.
#[cfg(target_os = "linux")]
mod ssh {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// Puts `ssh` on the core's `PATH` as `name`; it `says` something and fails, or serves.
    fn stand_in(t: &Setup, name: &str, says: Option<&str>) {
        let root = s(t.inst.home().root());
        let act = match says {
            Some(says) => format!("printf '%s\\n' '{says}' >&2; exit 255"),
            None => format!("cd '{root}/srv' && eval \"exec $last\""),
        };
        let script = format!(
            "#!/bin/sh\nfor last; do :; done\necho \"$0 $*\" >> '{root}/ssh.log'\ncase \"$*\" in *-G*) exit 0;; esac\n{act}\n"
        );
        let file = t.inst.path("fakebin").join(name);
        fs::write(&file, script).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn called(t: &Setup) -> String {
        fs::read_to_string(t.inst.path("ssh.log")).unwrap_or_default()
    }

    fn origin(t: &Setup, checkout: &Path) -> String {
        git(t.inst.home().root(), checkout, &["remote", "get-url", "origin"])
            .trim()
            .to_owned()
    }

    #[test]
    fn a_private_repository_is_cloned_over_ssh_by_itself() {
        let t = setup();
        stand_in(&t, "ssh", None);
        t.server.mood(Mood::WantsSignIn);
        let to = t.work().join("zoo");
        let done = t.ok(&["project", "clone", &t.server.url("o/zoo.git"), &s(&to)]);
        assert_eq!(done["cloned"], true);
        assert_eq!(origin(&t, &to), "git@127.0.0.1:o/zoo.git", "the address that worked");
        let called = called(&t);
        assert!(
            called.contains("-o BatchMode=yes") && called.contains("git@127.0.0.1"),
            "{called}"
        );
        assert!(!called.contains("StrictHostKeyChecking"), "{called}");
        t.assert_clean(&t.work(), &["zoo"]);
    }

    #[test]
    fn when_both_ways_fail_one_sentence_says_so() {
        let t = setup();
        t.server.mood(Mood::WantsSignIn);
        for (says, part) in [
            ("git@127.0.0.1: Permission denied (publickey).", "sign in to 127.0.0.1"),
            ("Host key verification failed.", "SSH key is not known"),
            ("ERROR: Repository not found.", "has no repository"),
        ] {
            stand_in(&t, "ssh", Some(says));
            let to = s(&t.work().join("zoo"));
            let out = t.cli(&["project", "clone", &t.server.url("o/zoo.git"), &to]);
            let code = if says.contains("not found") {
                "git_failed"
            } else {
                "needs_user"
            };
            let message = out.assert_err(code)["message"].as_str().unwrap().to_owned();
            assert!(message.contains(part), "{message}");
            assert!(!message.contains(says) && !message.contains("fatal"), "{message}");
            assert!(t.inst.core_log().contains(says), "git's own words are in the log");
            assert!(!t.work().exists());
        }
    }

    /// His keys may differ by folder: the program he chose for this one runs, as it is.
    #[test]
    fn the_users_own_ssh_is_respected() {
        let t = setup();
        stand_in(&t, "ssh", Some("Permission denied (publickey)."));
        stand_in(&t, "ssh-of-work", None);
        let ssh = s(&t.inst.path("fakebin/ssh-of-work"));
        let config = format!("[includeIf \"gitdir:{}/\"]\n\tpath = work.inc\n", s(&t.work()));
        fs::write(t.inst.path("home/.gitconfig"), config).unwrap();
        fs::write(t.inst.path("home/work.inc"), format!("[core]\n\tsshCommand = {ssh}\n")).unwrap();
        t.ok(&["project", "clone", "git@h.invalid:o/zoo.git", &s(&t.work().join("zoo"))]);
        let calls = called(&t);
        assert!(calls.contains("ssh-of-work") && !calls.contains("BatchMode"), "{calls}");
        t.cli(&[
            "project",
            "clone",
            "git@h.invalid:o/zoo.git",
            &s(&t.inst.path("other/zoo")),
        ])
        .assert_err("needs_user");
    }
}
