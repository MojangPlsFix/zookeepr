//! Notes on the changes against a real daemon, a real repository and a fake agent: who may change which note, where
//! its lines are after the file moved on, what survives a restart and a removed worktree, and the message of the
//! user's drafts into the agent: not while it asks something, at the end of its turn when asked for that.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use git_fixture::{Repo, s};
use serde_json::{Value, json};
use zookeepr_proto::msg::{Event, EventBody, Reply};
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

/// The daemon's debug line once something waits for an agent's turn (`ipc::agent_verbs`).
const WATCHING: &str = "agent wait watching";

/// Runs `args` in `dir`, as the agent of `terminal` when given.
fn run(inst: &Instance, dir: &Path, terminal: Option<&str>, args: &[&str]) -> Result<Value, String> {
    let mut cli = inst.cli().cwd(dir).args(args.iter().copied());
    if let Some(terminal) = terminal {
        cli = cli.env("ZOOKEEPR_TERMINAL_ID", terminal);
    }
    let out = cli.run();
    let envelope = out
        .envelope
        .clone()
        .unwrap_or_else(|| panic!("{args:?}: no JSON: {}", out.stderr));
    if envelope["ok"] == true {
        Ok(envelope["result"].clone())
    } else {
        Err(envelope["error"]["code"].as_str().unwrap().to_owned())
    }
}

#[track_caller]
fn ok(inst: &Instance, dir: &Path, args: &[&str]) -> Value {
    run(inst, dir, None, args).unwrap_or_else(|code| panic!("{args:?}: {code}"))
}

/// `(id, text, state, at)` of every note.
fn notes(inst: &Instance, dir: &Path) -> Vec<(String, String, String, Value)> {
    let listed = ok(inst, dir, &["changes", "notes"]);
    let text = |note: &Value, key: &str| note[key].as_str().unwrap().to_owned();
    listed["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| {
            (
                text(note, "id"),
                text(note, "text"),
                text(note, "state"),
                note["at"].clone(),
            )
        })
        .collect()
}

fn drafts(inst: &Instance, dir: &Path) -> usize {
    notes(inst, dir).iter().filter(|note| note.2 == "draft").count()
}

struct Set {
    inst: Instance,
    repo: Repo,
    app: TestApp,
    worktree: String,
    agent: String,
    ctl: Ctl,
}

/// A repository with a changed file, an app, and a fake agent running in it.
fn set() -> Set {
    let inst = git_fixture::serve(
        Instance::builder()
            .git_shim()
            .fake_harnesses(&["claude"])
            .virtual_clock()
            .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::agent_verbs=debug"),
    );
    inst.fake().plan("[default]\nscript = \"ctl.zkfake\"\n");
    inst.fake().script("ctl.zkfake", "wait ctl\n");
    let repo = Repo::new(&inst.path("t").join("a"));
    ok(&inst, &repo.base, &["project", "add", &s(&repo.root)]);
    let mut app = TestApp::connect_answering(&inst);
    app.subscribe();
    let worktree = ok(&inst, &repo.root, &["worktree", "current"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(repo.root.join("f.txt"), "2\nalpha\nbeta\n").unwrap();
    let spawned = ok(
        &inst,
        &repo.root,
        &["agent", "spawn", "claude", "--cwd", &s(&repo.root)],
    );
    let agent = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == agent.as_str())
    });
    let ctl = inst.fake().ctl(launch["pid"].as_u64().unwrap());
    Set {
        inst,
        repo,
        app,
        worktree,
        agent,
        ctl,
    }
}

impl Set {
    fn state(&self, state: &str) {
        self.ctl.send(&format!("emit 7501 state={state} app=claude-code"));
        wait_for(&format!("the agent {state}"), PATIENCE, || {
            let agents = ok(&self.inst, &self.repo.root, &["agent", "list"]);
            (agents[0]["state"] == state).then_some(())
        });
    }

    /// Waits until the fake read `words` from its terminal.
    fn reads(&self, words: &str) {
        self.ctl.send(&format!("wait input {words}"));
        self.ctl.send("print read-it");
        wait_for(&format!("{words:?} read by the agent"), PATIENCE, || {
            let out = ok(&self.inst, &self.repo.root, &["agent", "output", &self.agent]);
            out["text"].as_str().unwrap().contains("read-it").then_some(())
        });
    }

    /// A note of the user's: the app's alone to write.
    fn users(&mut self, at: u32, last: u32, text: &str) -> Value {
        let params = json!({"worktree": self.worktree, "path": "f.txt", "group": "unstaged", "first": at, "last": last,
            "text": text});
        self.app.ok("changes.note_add", params)
    }

    fn send(&mut self, when: &str) -> Reply {
        let params = json!({"worktree": self.worktree, "terminal": self.agent, "when": when});
        self.app.call("changes.send_notes", params)
    }
}

#[track_caller]
fn code_of(reply: &Reply) -> String {
    match reply {
        Reply::Err(err) => serde_json::to_value(err.code).unwrap().as_str().unwrap().to_owned(),
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn notes_are_the_authors_follow_their_lines_and_stay() {
    let mut set = set();
    let users = set.users(2, 3, "why both?");
    let (inst, root) = (&set.inst, set.repo.root.as_path());
    let agent = Some(set.agent.as_str());
    assert_eq!(
        (&users["author"], &users["state"], &users["code"], &users["at"]),
        (
            &json!({"by": "user"}),
            &json!("draft"),
            &json!(["alpha", "beta"]),
            &json!([2, 3])
        ),
        "{users}"
    );
    let own = run(inst, root, agent, &["changes", "note", "f.txt:1", "bumped"]).unwrap();
    // The app knows of its own by the answer.
    let told =
        |event: &Event| matches!(&event.body, EventBody::Notes { worktree } if worktree.as_str() == set.worktree);
    set.app
        .until("the app told of the note", |app| app.events.iter().any(told));
    assert_eq!(
        own["author"],
        json!({"by": "agent", "terminal": set.agent, "harness": "claude"})
    );
    assert_eq!(own["state"], "sent");
    assert_eq!(
        run(inst, root, None, &["changes", "note", "f.txt:9", "x"]),
        Err("bad_request".into())
    );

    // The agent changes its own alone, and marks the user's done.
    let (mine, theirs) = (own["id"].as_str().unwrap(), users["id"].as_str().unwrap());
    for args in [
        ["changes", "note-edit", theirs, "other words"].as_slice(),
        &["changes", "note-remove", theirs],
    ] {
        assert_eq!(run(inst, root, agent, args), Err("conflict".into()), "{args:?}");
    }
    run(inst, root, agent, &["changes", "note-edit", mine, "bumped the number"]).unwrap();
    run(inst, root, agent, &["changes", "note-done", theirs]).unwrap();

    // The lines move; then one of them changes.
    fs::write(root.join("f.txt"), "new\n2\nalpha\nbeta\n").unwrap();
    let moved = notes(inst, root);
    assert_eq!(
        moved
            .iter()
            .map(|n| (n.1.as_str(), n.2.as_str(), n.3.clone()))
            .collect::<Vec<_>>(),
        [
            ("bumped the number", "sent", json!([2, 2])),
            ("why both?", "done", json!([3, 4]))
        ]
    );
    fs::write(root.join("f.txt"), "2\nalpha\ngamma\n").unwrap();
    assert_eq!(notes(inst, root)[1].3, Value::Null, "outdated");

    // They are there again after a restart, with the same ids.
    drop(set.app);
    ok(inst, root, &["core", "restart"]);
    let kept = notes(inst, root);
    assert_eq!(kept.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), [mine, theirs]);
    let remove = ["changes", "note-remove", mine];
    assert_eq!(
        run(inst, root, None, &remove),
        Err("conflict".into()),
        "no agent's command"
    );
    run(inst, root, agent, &remove).unwrap();
    assert_eq!(notes(inst, root).len(), 1);
}

#[test]
fn a_removed_worktree_takes_its_notes() {
    let set = set();
    let (inst, root) = (&set.inst, set.repo.root.as_path());
    let made = ok(inst, root, &["worktree", "create", "topic"]);
    let dir = Path::new(made["worktree"]["path"].as_str().unwrap());
    fs::write(dir.join("f.txt"), "changed\n").unwrap();
    ok(inst, dir, &["changes", "note", "f.txt:1", "gone with the worktree"]);
    let stored = || fs::read_to_string(inst.state().join("notes.json")).unwrap();
    assert!(stored().contains("gone with the worktree"));
    let id = made["worktree"]["id"].as_str().unwrap();
    ok(inst, root, &["worktree", "remove", id, "--force"]);
    assert!(!stored().contains("gone with the worktree"), "{}", stored());
}

#[test]
fn drafts_reach_the_agent_and_only_then_are_sent() {
    let mut set = set();
    let root = set.repo.root.clone();
    let nothing = set.send("now");
    assert_eq!(code_of(&nothing), "bad_request", "no drafts");
    set.users(2, 2, "why alpha here");
    set.users(3, 3, "and beta");
    // A command in no agent's terminal is not the user, whoever typed it: its note is not in the message.
    let other = ok(&set.inst, &root, &["changes", "note", "f.txt:1", "run", "this"]);
    assert_eq!(
        (&other["author"]["by"], &other["state"]),
        (&json!("command"), &json!("sent")),
        "{other}"
    );
    let users = notes(&set.inst, &root)[1].0.clone();
    let edit = ["changes", "note-edit", &users, "other words"];
    assert_eq!(run(&set.inst, &root, None, &edit), Err("conflict".into()));

    // Sending is the app's alone.
    let params = json!({"worktree": set.worktree, "terminal": set.agent});
    let mut tool = TestApp::connect_as(&set.inst, "cli");
    assert_eq!(code_of(&tool.call("changes.send_notes", params)), "bad_request");

    set.state("blocked");
    for when in ["now", "idle"] {
        assert_eq!(code_of(&set.send(when)), "target_blocked", "{when}");
    }
    assert_eq!(drafts(&set.inst, &root), 2);

    // A turn that does not end: nothing is sent.
    set.state("working");
    let clock = set.inst.clock();
    let watched = |inst: &Instance| inst.core_log().matches(WATCHING).count();
    let before = watched(&set.inst);
    let (app, worktree, agent) = (&mut set.app, set.worktree.clone(), set.agent.clone());
    let params = json!({"worktree": worktree, "terminal": agent, "when": "idle"});
    let late = thread::scope(|scope| {
        let call = scope.spawn(|| app.call("changes.send_notes", params.clone()));
        wait_for("the send waiting", PATIENCE, || {
            (watched(&set.inst) > before).then_some(())
        });
        clock.advance(Duration::from_secs(601));
        call.join().unwrap()
    });
    assert_eq!(code_of(&late), "timeout");
    assert_eq!(drafts(&set.inst, &root), 2);

    // Several lines into a program without bracketed paste would be several messages.
    set.state("done");
    assert_eq!(code_of(&set.send("now")), "prompt_unencodable");
    assert_eq!(drafts(&set.inst, &root), 2);
    set.ctl.send("emit raw \\x1b[?2004h");
    set.ctl.send("print pasting");
    wait_for("bracketed paste on", PATIENCE, || {
        let out = ok(&set.inst, &root, &["agent", "output", &set.agent]);
        out["text"].as_str().unwrap().contains("pasting").then_some(())
    });
    set.state("working");

    // At the end of the turn it goes in; asked for again meanwhile, it waits once.
    let mut again = TestApp::connect_answering(&set.inst);
    let before = watched(&set.inst);
    let (app, inst, ctl) = (&mut set.app, &set.inst, &set.ctl);
    let sent = thread::scope(|scope| {
        let call = scope.spawn(|| app.call("changes.send_notes", params.clone()));
        wait_for("the send waiting", PATIENCE, || (watched(inst) > before).then_some(()));
        assert!(!call.is_finished(), "sent into a turn");
        assert_eq!(code_of(&again.call("changes.send_notes", params.clone())), "conflict");
        ctl.send("emit 7501 state=done app=claude-code");
        call.join().unwrap()
    });
    let Reply::Ok(sent) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(sent["notes"].as_array().unwrap().len(), 2, "{sent}");
    set.reads("why alpha here");
    set.reads("and beta");
    assert!(notes(&set.inst, &root).iter().all(|n| n.2 == "sent"));

    // Never into a line the user is typing: it would be sent with the notes.
    set.users(1, 1, "and this");
    let stream = set.app.attach(&set.agent, 80, 24, false);
    set.app.until_painted(stream);
    set.app.input(stream, b"half");
    set.reads("half");
    let refused = set.send("now");
    assert_eq!(code_of(&refused), "busy");
    let Reply::Err(refused) = refused else { unreachable!() };
    assert_eq!(
        refused.message,
        "You have started typing in this agent. Send or clear that first."
    );
    assert_eq!(drafts(&set.inst, &root), 1);
    let said = set.app.call("terminal.line_empty", json!({"id": set.agent}));
    assert!(matches!(said, Reply::Ok(_)), "{said:?}");
    let Reply::Ok(_) = set.send("now") else {
        panic!("he said that his line is empty")
    };
    set.reads("and this");

    // Explain that waits is not sent a second time once it was sent at once.
    set.state("working");
    let explain = |when: &str| json!({"worktree": set.worktree, "terminal": set.agent, "when": when});
    let (waits, now) = (explain("idle"), explain("now"));
    let before = watched(&set.inst);
    // A Unix terminal shows what comes in. A Windows console takes the paste's escape as "erase the line" while the
    // program reads by lines, so there the fake reads it key by key and says so.
    let asked = |inst: &Instance| {
        let out = ok(inst, &root, &["agent", "output", &set.agent]);
        let shown = if cfg!(windows) {
            "asked-once"
        } else {
            "Explain your changes"
        };
        out["text"].as_str().unwrap().matches(shown).count()
    };
    let (app, inst, ctl) = (&mut set.app, &set.inst, &set.ctl);
    let late = thread::scope(|scope| {
        let call = scope.spawn(|| app.call("changes.explain", waits.clone()));
        wait_for("the request waiting", PATIENCE, || {
            (watched(inst) > before).then_some(())
        });
        assert_eq!(code_of(&again.call("changes.explain", waits.clone())), "conflict");
        if cfg!(windows) {
            ctl.send("wait input Explain your changes\nprint asked-once");
        }
        again.ok("changes.explain", now.clone());
        wait_for("the request", PATIENCE, || (asked(inst) > 0).then_some(()));
        ctl.send("emit 7501 state=done app=claude-code");
        call.join().unwrap()
    });
    assert!(matches!(late, Reply::Ok(_)), "{late:?}");
    assert_eq!(asked(inst), 1);

    // Explain: a request the agent can follow, through the same way.
    let params = json!({"worktree": set.worktree, "terminal": set.agent, "against": {"branch": "main"}});
    set.app.ok("changes.explain", params);
    set.reads("zookeepr changes show --against main");
}

/// What the app sends of `lines` as they read to the user.
fn quote(code: &[&str], before: &[&str], after: &[&str]) -> Value {
    json!({"code": code, "before": before, "after": after})
}

/// AC-FILES-22: the file changed between the user's look and his saving: the note is on the lines he saw, wherever they
/// are, and on none when they are gone, whatever stands at their numbers now.
#[test]
fn a_note_is_on_the_lines_its_writer_saw() {
    let mut set = set();
    let file = set.repo.root.join("f.txt");
    let add = |set: &mut Set, at: u32, group: &str, side: &str, quote: Value| {
        let params = json!({"worktree": set.worktree, "path": "f.txt", "group": group, "side": side, "first": at,
            "last": at, "text": "words", "quote": quote});
        set.app.ok("changes.note_add", params)
    };
    let new = |set: &mut Set, at: u32, quote: Value| add(set, at, "unstaged", "new", quote);
    // Of the file `2, alpha, beta`.
    let alpha = quote(&["alpha"], &["2"], &["beta"]);

    fs::write(&file, "one\ntwo\n2\nalpha\nbeta\n").unwrap();
    let moved = new(&mut set, 2, alpha.clone());
    assert_eq!(
        (&moved["at"], &moved["code"]),
        (&json!([4, 4]), &json!(["alpha"])),
        "{moved}"
    );
    fs::write(&file, "2\nbeta\ngamma\n").unwrap();
    let gone = new(&mut set, 2, alpha.clone());
    assert_eq!(
        (&gone["at"], &gone["code"]),
        (&Value::Null, &json!(["alpha"])),
        "{gone}"
    );
    fs::remove_file(&file).unwrap();
    let gone = new(&mut set, 2, alpha);
    assert_eq!(
        (&gone["at"], &gone["code"]),
        (&Value::Null, &json!(["alpha"])),
        "{gone}"
    );

    // One like it is left in another function: neither the saved one nor one that is saved now goes there.
    let returns =
        "fn one() {\n  let a = first();\n  return None;\n}\nfn two() {\n  let b = second();\n  return None;\n}\n";
    fs::write(&file, returns).unwrap();
    let own = quote(
        &["  return None;"],
        &["fn one() {", "  let a = first();"],
        &["}", "fn two() {"],
    );
    let before = new(&mut set, 3, own.clone());
    assert_eq!(before["at"], json!([3, 3]));
    fs::write(&file, &returns[returns.find("fn two").unwrap()..]).unwrap();
    let after = new(&mut set, 3, own);
    assert_eq!(
        (&after["at"], &after["before"]),
        (&Value::Null, &json!(["fn one() {", "  let a = first();"])),
        "what he saw is kept: {after}"
    );
    let listed = ok(&set.inst, &set.repo.root, &["changes", "notes"]);
    let of = |id: &Value| {
        listed["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == *id)
            .unwrap()["at"]
            .clone()
    };
    assert_eq!(of(&before["id"]), Value::Null);

    // A line like others is known by what stands beside it.
    let end = quote(&["}"], &["  second();"], &[]);
    fs::write(&file, "a {\n  one();\n}\nb {\n  second();\n}\n").unwrap();
    assert_eq!(new(&mut set, 3, end.clone())["at"], json!([6, 6]));
    fs::write(&file, "a {\n  one();\n}\nc {\n  three();\n}\n").unwrap();
    assert_eq!(new(&mut set, 6, end)["at"], Value::Null, "another at its number");

    // The committed side too, and a quote that is none of the lines it names.
    let mut once = quote(&["2"], &[], &[]);
    once["alone"] = json!(true);
    let old = add(&mut set, 5, "unstaged", "old", once);
    assert_eq!(old["at"], json!([1, 1]), "{old}");
    let params = json!({"worktree": set.worktree, "path": "f.txt", "group": "unstaged", "first": 1, "last": 1,
        "text": "words", "quote": {"code": ["a", "b"]}});
    assert_eq!(code_of(&set.app.call("changes.note_add", params)), "bad_request");
}

/// Staging and unstaging take a line from one state of the file to another: a note on it goes along.
#[test]
fn a_note_goes_with_a_line_that_is_staged_and_unstaged() {
    let mut set = set();
    let root = set.repo.root.clone();
    set.repo.git(&root, &["add", "f.txt"]);
    let quote = quote(&["alpha"], &["2"], &["beta"]);
    let params = json!({"worktree": set.worktree, "path": "f.txt", "group": "staged", "first": 2, "last": 2,
        "text": "staged", "quote": quote});
    assert_eq!(set.app.ok("changes.note_add", params.clone())["at"], json!([2, 2]));
    let place = |set: &Set| {
        let listed = ok(&set.inst, &root, &["changes", "notes"]);
        let note = &listed["notes"][0];
        (note["group"].clone(), note["at"].clone())
    };
    set.repo.git(&root, &["reset", "-q"]);
    assert_eq!(place(&set), (json!("unstaged"), json!([2, 2])));
    let late = set.app.ok("changes.note_add", params);
    assert_eq!(
        (&late["group"], &late["at"]),
        (&json!("unstaged"), &json!([2, 2])),
        "saved after it"
    );
    set.repo.git(&root, &["add", "f.txt"]);
    assert_eq!(place(&set), (json!("staged"), json!([2, 2])));
}

#[test]
fn a_waiting_send_takes_the_notes_of_the_click() {
    let mut set = set();
    set.ctl.send("emit raw \\x1b[?2004h");
    set.ctl.send("print pasting");
    wait_for("bracketed paste on", PATIENCE, || {
        let out = ok(&set.inst, &set.repo.root, &["agent", "output", &set.agent]);
        out["text"].as_str().unwrap().contains("pasting").then_some(())
    });
    let id = |note: &Value| note["id"].as_str().unwrap().to_owned();
    let kept = id(&set.users(1, 1, "first words"));
    let removed = id(&set.users(2, 2, "taken back"));
    let watched = |inst: &Instance| inst.core_log().matches(WATCHING).count();
    let params = json!({"worktree": set.worktree, "terminal": set.agent, "when": "idle"});

    // Waits for the end of the turn while he goes on: one reworded, one removed, three written.
    let mut other = TestApp::connect_answering(&set.inst);
    let waited = |set: &mut Set, meanwhile: &mut dyn FnMut(&mut Set, &mut TestApp), other: &mut TestApp| {
        set.state("working");
        let before = watched(&set.inst);
        let mut app = TestApp::connect_answering(&set.inst);
        let asked = params.clone();
        let call = thread::spawn(move || app.call("changes.send_notes", asked));
        wait_for("the send waiting", PATIENCE, || {
            (watched(&set.inst) > before).then_some(())
        });
        meanwhile(set, other);
        set.ctl.send("emit 7501 state=done app=claude-code");
        call.join().unwrap()
    };
    let sent = waited(
        &mut set,
        &mut |set, other| {
            let worktree = &set.worktree;
            let edit = json!({"worktree": worktree, "id": kept, "text": "better words"});
            other.ok("changes.note_edit", edit);
            other.ok("changes.note_remove", json!({"worktree": worktree, "id": removed}));
            for text in ["later one", "later two", "later three"] {
                set.users(3, 3, text);
            }
        },
        &mut other,
    );
    let Reply::Ok(sent) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(sent["notes"], json!([kept]));
    set.reads("better words");
    let out = ok(&set.inst, &set.repo.root, &["agent", "output", &set.agent]);
    assert!(!out["text"].as_str().unwrap().contains("later"), "{out}");
    assert_eq!(drafts(&set.inst, &set.repo.root), 3);

    // None of the click's is left: nothing goes, and he is told.
    let gone: Vec<String> = notes(&set.inst, &set.repo.root)
        .into_iter()
        .filter(|note| note.2 == "draft")
        .map(|note| note.0)
        .collect();
    let refused = waited(
        &mut set,
        &mut |set, other| {
            for id in &gone {
                other.ok("changes.note_remove", json!({"worktree": set.worktree, "id": id}));
            }
            set.users(1, 1, "written after");
        },
        &mut other,
    );
    assert_eq!(code_of(&refused), "bad_request");
    assert_eq!(drafts(&set.inst, &set.repo.root), 1);
}

/// A name that another file had before: the notes go with the one that was commented.
#[test]
fn notes_follow_the_last_file_of_a_name() {
    let mut set = set();
    let root = set.repo.root.clone();
    let text = |of: &str| -> String { (1..30).map(|n| format!("{of} {n}\n")).collect() };
    let commit = |set: &Set| {
        set.repo.git(&root, &["add", "-A"]);
        set.repo.git(&root, &["commit", "-qm", "next"]);
    };
    fs::write(root.join("f.txt"), text("old")).unwrap();
    commit(&set);
    set.repo.git(&root, &["mv", "f.txt", "legacy.txt"]);
    commit(&set);
    fs::write(root.join("f.txt"), text("new")).unwrap();
    commit(&set);
    fs::write(root.join("f.txt"), text("new").replace("new 5\n", "new five\n")).unwrap();
    set.users(5, 5, "about five");
    set.repo.git(&root, &["mv", "f.txt", "tools.txt"]);
    commit(&set);
    let note = &ok(&set.inst, &root, &["changes", "notes"])["notes"][0];
    assert_eq!((&note["path"], &note["at"]), (&json!("tools.txt"), &json!([5, 5])));
}

/// The notes of a renamed file are on it under its new name: in the index, and after the commit.
#[test]
fn notes_follow_a_renamed_file() {
    let mut set = set();
    let root = set.repo.root.clone();
    let long: String = (1..30).map(|n| format!("line {n}\n")).collect();
    fs::write(root.join("f.txt"), &long).unwrap();
    set.repo.git(&root, &["add", "f.txt"]);
    set.repo.git(&root, &["commit", "-qm", "long"]);
    fs::write(root.join("f.txt"), long.replace("line 5\n", "line five\n")).unwrap();
    set.users(5, 5, "about five");
    let place = |set: &Set| {
        let note = &ok(&set.inst, &root, &["changes", "notes"])["notes"][0];
        (note["path"].clone(), note["at"].clone())
    };
    set.repo.git(&root, &["mv", "f.txt", "g.txt"]);
    assert_eq!(place(&set), (json!("g.txt"), json!([5, 5])));
    set.repo.git(&root, &["commit", "-qam", "renamed"]);
    set.repo.git(&root, &["mv", "g.txt", "h.txt"]);
    assert_eq!(place(&set), (json!("h.txt"), json!([5, 5])));
}
