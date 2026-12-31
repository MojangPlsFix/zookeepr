//! A harness updated together with its sessions (User decisions 2026-12-22, "Update before the restore"): real cores with
//! fake harnesses, publishers and updaters. The lost sessions of an outdated harness wait for the user's word and its
//! update, the open ones end and come back, and every way out, a core killed in each state included, brings each session
//! back exactly once and never beside a running updater. Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

#[path = "session_update/empty.rs"]
mod empty;
#[path = "session_update/unasked.rs"]
mod unasked;

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::usage::{http_requests, http_script};
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp, procs, wait_for};

const KEY: &str = "zk-test-harness";
const NAME: &str = "Test Harness";
const LATEST: &str = "https://zk-test-harness.invalid/latest";
const PI: &str = "https://pi.dev/api/latest-version";
/// An updater that waits for the test, then installs 1.2.0.
const WAITS: &str = "wait ctl\nversion 1.2.0\n";

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// A core with an outdated [`KEY`] (1.1.0, and 1.2.0 is published) whose updater runs `updater`, and a current Pi, both
/// read once.
fn rig(updater: &str, set: impl Fn(InstanceBuilder) -> InstanceBuilder) -> Instance {
    let inst = set(Instance::builder().fake_harnesses(&[KEY, "pi"])).build();
    inst.fake().plan(&format!(
        "[[launch]]\nharness = \"{KEY}\"\nargv = [\"update\"]\nscript = \"up.zkfake\"\n[default]\nscript = \"agent.zkfake\"\n\
         [{KEY}]\nversion = \"1.1.0\"\n"
    ));
    inst.fake().script("up.zkfake", updater);
    let agent = format!("emit 7501 state=idle app={KEY}\nprint ready\nwait ctl\n");
    inst.fake().script("agent.zkfake", &agent);
    let published = json!({LATEST: [{"body": "1.2.0\n"}], PI: [{"body": "{\"version\":\"1.1.0\"}"}]});
    http_script(&inst, &json!({ "published": published }));
    inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    ok(&inst, &["agent", "update"]);
    inst
}

fn plain(updater: &str) -> Instance {
    rig(updater, |builder| builder)
}

/// Starts an agent of `harness`; its terminal and session.
#[track_caller]
fn spawn(inst: &Instance, harness: &str) -> (String, String) {
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    let spawned = ok(inst, &["agent", "spawn", harness, "--cwd", &cwd]);
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    (text(&spawned["terminal"]["id"]), text(&spawned["session_id"]))
}

/// The sessions `harness` was started with so far, sorted.
fn started(inst: &Instance, harness: &str) -> Vec<String> {
    let launches = inst.fake().launches();
    let agents = launches
        .iter()
        .filter(|launch| launch["name"] == harness && launch["session"].is_string());
    let mut ids: Vec<String> = agents
        .map(|launch| launch["session"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

/// `ids`, each `times`, as [`started`] tells them.
fn times(ids: &[&String], times: usize) -> Vec<String> {
    let mut all: Vec<String> = ids.iter().flat_map(|id| vec![(*id).clone(); times]).collect();
    all.sort();
    all
}

fn updaters(inst: &Instance) -> Vec<Value> {
    let launches = inst.fake().launches();
    launches
        .into_iter()
        .filter(|launch| launch["argv"] == json!(["update"]))
        .collect()
}

/// What `agent.versions` tells of [`KEY`].
#[track_caller]
fn row(inst: &Instance) -> Value {
    let all = ok(inst, &["agent", "update"]);
    let mut rows = all["harnesses"].as_array().unwrap().iter();
    rows.find(|row| row["harness"] == KEY).expect("its row").clone()
}

/// The updater `n`, once it runs.
fn updater(inst: &Instance, n: usize) -> Value {
    wait_for("the updater", PATIENCE, || updaters(inst).get(n).cloned())
}

fn go_on(inst: &Instance, updater: &Value) {
    inst.fake().ctl(updater["pid"].as_u64().unwrap()).next();
}

fn alive(launch: &Value) -> bool {
    let pid = u32::try_from(launch["pid"].as_u64().unwrap()).unwrap();
    procs::alive(pid, launch["start_time"].as_u64().unwrap())
}

/// The app, with the setting at `word` (none: an app that cannot ask).
fn app(inst: &Instance, word: Option<&str>) -> TestApp {
    let mut app = TestApp::connect(inst);
    let agents = word.map_or_else(|| json!({}), |word| json!({"update_before_resume": word}));
    app.ok("core.settings", json!({ "agents": agents }));
    app
}

/// What the `core` banner says of updates with sessions.
fn told(app: &mut TestApp) -> Vec<Value> {
    let snapshot = app.ok("events.subscribe", json!({}));
    snapshot["core"]["updates"].as_array().cloned().unwrap_or_default()
}

/// The one told, once it is in `phase`.
#[track_caller]
fn phase(app: &mut TestApp, phase: &str) -> Value {
    wait_for(phase, PATIENCE, || {
        let told = told(app);
        (told.len() == 1 && told[0]["phase"] == phase).then(|| told[0].clone())
    })
}

/// The user's press on what is told now: an answer to the question, else the start or the end of an update of open
/// sessions.
fn answer(app: &mut TestApp, update: bool) {
    let told = told(app);
    let round = told.iter().find(|round| round["harness"] == KEY);
    let phase = round.and_then(|round| round["phase"].as_str());
    let op = match (phase, update) {
        (Some("asking"), true) => "update",
        (Some("asking"), false) => "resume",
        (_, true) => "start",
        (Some("failed"), false) => "read",
        (_, false) => "cancel",
    };
    say(app, KEY, op, &round.map_or(json!(0), |round| round["round"].clone()));
}

fn say(app: &mut TestApp, harness: &str, op: &str, round: &Value) {
    let of = json!({"harness": harness, "round": round});
    app.ok("agent.session_update", json!({"op": op, "harnesses": [of]}));
}

/// The core dies with its terminals, as in a reboot, and the next one starts.
fn reboot(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    next_core(inst);
}

/// The next core after a kill; however many a test needs, none is a crash loop's.
fn next_core(inst: &Instance) {
    let record = inst.state().join("core.json");
    let mut core: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    core["unclean_starts_ms"] = json!([]);
    std::fs::write(&record, core.to_string()).unwrap();
    inst.start_daemon_direct();
}

/// The core alone dies: what its holders and updaters run goes on.
fn crash(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    next_core(inst);
}

#[track_caller]
fn wait_started(inst: &Instance, harness: &str, want: &[String]) {
    wait_for("its sessions", PATIENCE, || {
        (started(inst, harness) == want).then_some(())
    });
}

fn states(inst: &Instance) -> Vec<Value> {
    let workspace = inst.workspace_json().unwrap();
    let terminals = workspace["terminals"].as_array().unwrap();
    terminals
        .iter()
        .map(|terminal| terminal["state"]["type"].clone())
        .collect()
}

/// Two lost sessions of the outdated harness on the next core, with the app that asks attached.
fn asking(updater: &str, set: impl Fn(InstanceBuilder) -> InstanceBuilder) -> (Instance, TestApp, Vec<String>) {
    let inst = rig(updater, set);
    drop(app(&inst, Some("ask")));
    let sessions: Vec<String> = (0..2).map(|_| spawn(&inst, KEY).1).collect();
    wait_started(&inst, KEY, &times(&[&sessions[0], &sessions[1]], 1));
    reboot(&inst);
    let mut app = app(&inst, Some("ask"));
    phase(&mut app, "asking");
    (inst, app, sessions)
}

/// Every session has come back once, and stays the only one.
#[track_caller]
fn all_back_once(inst: &Instance, sessions: &[String]) {
    let want = times(&sessions.iter().collect::<Vec<_>>(), 2);
    wait_started(inst, KEY, &want);
    wait_for("the terminals", PATIENCE, || {
        states(inst).iter().all(|state| state == "running").then_some(())
    });
    assert_eq!(started(inst, KEY), want);
}

/// Shells and other agents are there at once and nobody is asked for a version; the outdated harness waits for the
/// answer, then for its update.
#[test]
fn an_outdated_harness_waits_for_the_answer_and_its_update() {
    let inst = plain(WAITS);
    drop(app(&inst, Some("ask")));
    let (one, first) = spawn(&inst, KEY);
    let (_, second) = spawn(&inst, KEY);
    let (_, other) = spawn(&inst, "pi");
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    ok(&inst, &["terminal", "new", "--cwd", &cwd]);
    let ours = [&first, &second];
    wait_started(&inst, KEY, &times(&ours, 1));
    wait_started(&inst, "pi", &times(&[&other], 1));
    let asked = http_requests(&inst).len();
    reboot(&inst);

    wait_started(&inst, "pi", &times(&[&other], 2));
    wait_for("the shell", PATIENCE, || (states(&inst)[3] == "running").then_some(()));
    let mut app = app(&inst, Some("ask"));
    let mut question = phase(&mut app, "asking");
    assert!(question.as_object_mut().unwrap().remove("round").is_some());
    assert_eq!(
        question,
        json!({"harness": KEY, "name": NAME, "phase": "asking", "from": "1.1.0", "to": "1.2.0", "sessions": 2})
    );
    assert_eq!(
        (&states(&inst)[..2], started(&inst, KEY)),
        (&[json!("pending"), json!("pending")][..], times(&ours, 1))
    );
    assert_eq!(http_requests(&inst).len(), asked, "the start asked for a version");

    answer(&mut app, true);
    let running = updater(&inst, 0);
    assert_eq!(phase(&mut app, "updating")["sessions"], 2);
    // Too late to say no, and nothing starts it by hand.
    answer(&mut app, false);
    inst.cli().args(["agent", "resume", &one]).run().assert_err("busy");
    assert_eq!(started(&inst, KEY), times(&ours, 1), "started beside its updater");
    go_on(&inst, &running);
    wait_started(&inst, KEY, &times(&ours, 2));
    assert!(told(&mut app).is_empty());
    assert_eq!(updaters(&inst).len(), 1);
    assert_eq!(row(&inst)["installed"], "1.2.0");
}

#[test]
fn a_declined_update_resumes_at_once() {
    let (inst, mut app, sessions) = asking(WAITS, |builder| builder);
    answer(&mut app, false);
    all_back_once(&inst, &sessions);
    assert!(told(&mut app).is_empty() && updaters(&inst).is_empty());
}

/// A failure resumes on the installed version and stays told until it was read.
#[test]
fn a_failed_or_hanging_update_resumes_with_the_reason() {
    for (script, limit, code) in [
        ("print no space\nexit 3\n", "60000", "update_failed"),
        ("wait ctl\n", "1500", "timeout"),
    ] {
        let (inst, mut app, sessions) = asking(script, |builder| {
            builder.bootstrap_env("ZOOKEEPR_TEST_UPDATE_TIMEOUT_MS", limit)
        });
        answer(&mut app, true);
        let ran = updater(&inst, 0);
        let failed = phase(&mut app, "failed");
        assert_eq!(failed["error"]["code"], code, "{failed}");
        assert!(!alive(&ran), "it resumed beside the updater");
        all_back_once(&inst, &sessions);
        answer(&mut app, false);
        assert!(told(&mut app).is_empty(), "read");
        assert_eq!(updaters(&inst).len(), 1);
    }
}

/// Nobody to ask: no app comes, or it closes while it asks.
#[test]
fn without_an_app_the_sessions_come_back_by_themselves() {
    let wait = Duration::from_secs(15);
    let (inst, app, sessions) = asking(WAITS, InstanceBuilder::virtual_clock);
    inst.clock().advance(wait * 3);
    assert_eq!(
        states(&inst),
        ["pending", "pending"],
        "an attached app has the time it needs"
    );
    drop(app);
    wait_for("the app gone", PATIENCE, || {
        (inst.daemon().core_status()["app_attached"] == false).then_some(())
    });
    let back = || {
        wait_for("the sessions back", PATIENCE, || {
            inst.clock().advance(Duration::from_secs(1));
            (started(&inst, KEY).len() == 2 * sessions.len()).then_some(())
        });
    };
    inst.clock().advance(wait - Duration::from_secs(1));
    assert_eq!(states(&inst), ["pending", "pending"], "it may come back");
    back();
    assert_eq!(started(&inst, KEY), times(&[&sessions[0], &sessions[1]], 2));

    // The same once more, with no app at all.
    reboot(&inst);
    inst.clock().advance(wait - Duration::from_secs(1));
    assert_eq!(states(&inst), ["pending", "pending"]);
    wait_for("the sessions back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (started(&inst, KEY).len() == 3 * sessions.len()).then_some(())
    });
    assert!(updaters(&inst).is_empty());
}

/// The setting answers without the user; an app of a build that cannot ask is not waited for.
#[test]
fn the_setting_decides_without_a_question() {
    for word in [Some("always"), Some("never"), None] {
        let inst = plain("version 1.2.0\n");
        drop(app(&inst, word));
        let session = spawn(&inst, KEY).1;
        wait_started(&inst, KEY, std::slice::from_ref(&session));
        reboot(&inst);
        wait_started(&inst, KEY, &times(&[&session], 2));
        assert_eq!(updaters(&inst).len(), usize::from(word == Some("always")), "{word:?}");
    }
    // The question was asked, then an older app took the place of the one that asks.
    let (inst, asks, sessions) = asking(WAITS, |builder| builder);
    drop(asks);
    let mut older = app(&inst, None);
    all_back_once(&inst, &sessions);
    assert!(told(&mut older).is_empty());
}

/// `agent resume` of one starts that one; of all, everything, without an update.
#[test]
fn a_session_resumed_by_hand_waits_for_no_answer() {
    let (inst, mut app, sessions) = asking(WAITS, |builder| builder);
    ok(&inst, &["agent", "resume", "--all"]);
    all_back_once(&inst, &sessions);
    assert!(told(&mut app).is_empty() && updaters(&inst).is_empty());
}

/// A core killed while it asks: the next one asks again, and nothing was lost or doubled.
#[test]
fn a_core_killed_while_it_asks_asks_again() {
    let (inst, asks, sessions) = asking("version 1.2.0\n", |builder| builder);
    drop(asks);
    crash(&inst);
    let mut app = app(&inst, Some("ask"));
    assert_eq!(phase(&mut app, "asking")["sessions"], 2);
    assert_eq!(started(&inst, KEY), times(&[&sessions[0], &sessions[1]], 1));
    answer(&mut app, true);
    all_back_once(&inst, &sessions);
}

/// A core killed while it updates. Its updater may live on (on Windows it ends with the core): nothing of the harness
/// starts before that one's end, whoever asks, and what it did is read before the next core asks.
#[test]
fn a_core_killed_while_it_updates_resumes_nothing_beside_the_updater() {
    let (inst, mut asks, sessions) = asking(WAITS, |builder| builder);
    answer(&mut asks, true);
    let left = updater(&inst, 0);
    drop(asks);
    crash(&inst);
    let mut app = app(&inst, Some("ask"));
    if cfg!(windows) {
        assert!(!alive(&left));
        phase(&mut app, "asking");
        answer(&mut app, false);
        return all_back_once(&inst, &sessions);
    }
    assert!(alive(&left));
    assert_eq!(phase(&mut app, "updating")["sessions"], 2);
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    inst.cli()
        .args(["agent", "spawn", KEY, "--cwd", &cwd])
        .run()
        .assert_err("busy");
    inst.cli().args(["agent", "update", KEY]).run().assert_err("busy");
    assert_eq!(row(&inst)["updating"], true);
    answer(&mut app, false);
    ok(&inst, &["agent", "resume", "--all"]);
    assert_eq!(
        started(&inst, KEY),
        times(&[&sessions[0], &sessions[1]], 1),
        "started beside the updater"
    );
    go_on(&inst, &left);
    // It installed the new version: there is nothing left to ask.
    all_back_once(&inst, &sessions);
    assert!(!alive(&left) && told(&mut app).is_empty());
    assert_eq!(updaters(&inst).len(), 1);
}

/// An updater left behind that hangs is stopped when its time is up.
#[cfg(unix)]
#[test]
fn an_updater_left_behind_that_hangs_is_stopped() {
    let (inst, mut asks, sessions) = asking("wait ctl\n", InstanceBuilder::virtual_clock);
    answer(&mut asks, true);
    let left = updater(&inst, 0);
    drop(asks);
    crash(&inst);
    let mut app = app(&inst, Some("ask"));
    phase(&mut app, "updating");
    inst.clock().advance(Duration::from_secs(10 * 60));
    // It changed nothing, and it was what the user had said yes to: nobody asks again.
    wait_for("the sessions back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (started(&inst, KEY) == times(&[&sessions[0], &sessions[1]], 2)).then_some(())
    });
    assert!(!alive(&left) && told(&mut app).is_empty());
}

/// AC-AGENT-55: a result nobody has seen is still there when its session comes back from the update.
#[test]
fn an_unseen_result_outlives_the_update_of_its_agent() {
    let inst = plain("version 1.2.0\n");
    let mut app = app(&inst, Some("ask"));
    let agents = [spawn(&inst, KEY)];
    idle(&inst, &agents);
    report(&inst, &agents[0].0, "working");
    report(&inst, &agents[0].0, "done");
    answer(&mut app, true);
    wait_started(&inst, KEY, &times(&[&agents[0].1], 2));
    // The word is the program's own: it said `idle` again.
    let back = wait_for("the agent back", PATIENCE, || {
        let row = ok(&inst, &["agent", "list"])[0].clone();
        (row["word"] == "idle").then_some(row)
    });
    assert_eq!(
        (&back["state"], &back["seen"]),
        (&json!("done"), &json!(false)),
        "{back}"
    );
}

/// Idle sessions end, their harness is updated and each comes back in its tab.
#[test]
fn open_sessions_end_and_come_back_in_their_tabs() {
    let inst = plain(WAITS);
    let mut app = app(&inst, Some("ask"));
    let agents: Vec<(String, String)> = (0..2).map(|_| spawn(&inst, KEY)).collect();
    let (_, other) = spawn(&inst, "pi");
    let ours = [&agents[0].1, &agents[1].1];
    idle(&inst, &agents);
    let row = row(&inst);
    assert!(
        row["running"]
            .as_array()
            .unwrap()
            .iter()
            .all(|at| at["returns"] == true && at["busy"].is_null()),
        "{row}"
    );

    let first = inst.fake().launches();
    answer(&mut app, true);
    let running = updater(&inst, 0);
    let ended = first
        .iter()
        .filter(|launch| launch["name"] == KEY && launch["mode"] == "open");
    assert!(
        ended.clone().count() == 2 && ended.clone().all(|launch| !alive(launch)),
        "updated beside a session"
    );
    assert_eq!(phase(&mut app, "updating")["sessions"], 2);
    assert_eq!(states(&inst), ["pending", "pending", "running"]);
    go_on(&inst, &running);
    wait_started(&inst, KEY, &times(&ours, 2));
    let back = inst.fake().launches();
    for (terminal, session) in &agents {
        let tabs = back.iter().filter(|launch| launch["session"] == session.as_str());
        assert!(
            tabs.into_iter()
                .all(|launch| launch["env"]["ZOOKEEPR_TERMINAL_ID"] == terminal.as_str())
        );
    }
    assert_eq!(started(&inst, "pi"), [other], "another harness's session ended");
    wait_for("nothing left to tell", PATIENCE, || {
        told(&mut app).is_empty().then_some(())
    });
}

/// Waits until every agent runs and has told that it is idle: one that comes back is listed with its last run's word until
/// its new one runs.
fn idle(inst: &Instance, agents: &[(String, String)]) {
    wait_for("idle agents", PATIENCE, || {
        let list = ok(inst, &["agent", "list"]);
        let rows = list.as_array().unwrap();
        let idle = |id: &str| {
            rows.iter()
                .any(|row| row["terminal"] == id && row["state"] == "idle" && row["running"] == true)
        };
        agents.iter().all(|(id, _)| idle(id)).then_some(())
    });
}

/// Tells the agent in `terminal` to report `state`, and waits until the core knows.
fn report(inst: &Instance, terminal: &str, state: &str) {
    let launches = inst.fake().launches();
    let mine = launches
        .iter()
        .rfind(|launch| launch["env"]["ZOOKEEPR_TERMINAL_ID"] == terminal);
    let ctl = inst.fake().ctl(mine.unwrap()["pid"].as_u64().unwrap());
    ctl.send(&format!("emit 7501 state={state} app={KEY}"));
    wait_for(state, PATIENCE, || {
        let list = ok(inst, &["agent", "list"]);
        let row = list
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["terminal"] == terminal)
            .cloned()?;
        (row["word"] == state || row["state"] == state).then_some(())
    });
}

/// The round that waits, once it has looked at the agents and names whom it waits for.
fn waits_for_someone(app: &mut TestApp) -> Value {
    wait_for("whom it waits for", PATIENCE, || {
        let waits = phase(app, "waiting");
        waits["waiting_for"].is_array().then_some(waits)
    })
}

/// A working or blocked agent is never ended: the update waits, says for whom, can be cancelled, and begins once all have
/// been idle for a while.
#[test]
fn a_working_agent_is_waited_for_and_the_wait_can_be_cancelled() {
    let inst = rig("version 1.2.0\n", InstanceBuilder::virtual_clock);
    let mut app = app(&inst, Some("ask"));
    let agents: Vec<(String, String)> = (0..2).map(|_| spawn(&inst, KEY)).collect();
    let ours = [&agents[0].1, &agents[1].1];
    idle(&inst, &agents);
    let busy = &agents[1].0;
    for state in ["working", "blocked"] {
        report(&inst, busy, state);
        answer(&mut app, true);
        let waits = waits_for_someone(&mut app);
        let named: Vec<&Value> = waits["waiting_for"]
            .as_array()
            .unwrap()
            .iter()
            .map(|at| &at["terminal"])
            .collect();
        assert_eq!(named, [busy.as_str()]);
        inst.clock().advance(Duration::from_secs(60));
        answer(&mut app, false);
        assert!(told(&mut app).is_empty());
        report(&inst, busy, "idle");
        inst.clock().advance(Duration::from_secs(60));
    }
    assert_eq!(
        (updaters(&inst).len(), started(&inst, KEY)),
        (0, times(&ours, 1)),
        "cancelled"
    );

    report(&inst, busy, "working");
    answer(&mut app, true);
    waits_for_someone(&mut app);
    report(&inst, busy, "idle");
    wait_for("nobody left to wait for", PATIENCE, || {
        phase(&mut app, "waiting")["waiting_for"].is_null().then_some(())
    });
    assert_eq!(states(&inst), ["running", "running"], "it may go on by itself");
    inst.clock().advance(Duration::from_secs(5));
    wait_for("both back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (started(&inst, KEY) == times(&ours, 2)).then_some(())
    });
    assert_eq!(updaters(&inst).len(), 1);
}

/// An agent that ended its turn a moment ago may go on by itself: Update waits for it as after a wait.
#[test]
fn an_agent_that_was_just_done_is_not_ended_yet() {
    let inst = rig("version 1.2.0\n", InstanceBuilder::virtual_clock);
    let mut app = app(&inst, Some("ask"));
    let agent = spawn(&inst, KEY);
    idle(&inst, std::slice::from_ref(&agent));
    inst.clock().advance(Duration::from_secs(60));
    report(&inst, &agent.0, "working");
    report(&inst, &agent.0, "idle");
    answer(&mut app, true);
    inst.clock().advance(Duration::from_secs(4));
    assert!(phase(&mut app, "waiting")["waiting_for"].is_null());
    assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running")], 0));
    // It does go on, and rests again.
    report(&inst, &agent.0, "working");
    waits_for_someone(&mut app);
    inst.clock().advance(Duration::from_secs(4));
    report(&inst, &agent.0, "idle");
    inst.clock().advance(Duration::from_secs(4));
    assert_eq!(states(&inst), ["running"], "not five seconds since");
    wait_for("the session back", PATIENCE, || {
        inst.clock().advance(Duration::from_secs(1));
        (started(&inst, KEY) == times(&[&agent.1], 2)).then_some(())
    });
}

/// A wait outlives neither the app nor ten minutes: nothing has ended, and the row says why.
#[test]
fn a_wait_ends_with_the_app_or_its_time() {
    let inst = rig("version 1.2.0\n", InstanceBuilder::virtual_clock);
    let agent = spawn(&inst, KEY);
    idle(&inst, std::slice::from_ref(&agent));
    report(&inst, &agent.0, "working");
    for closed in [true, false] {
        let mut asks = app(&inst, Some("ask"));
        answer(&mut asks, true);
        waits_for_someone(&mut asks);
        let (mut app, why) = if closed {
            drop(asks);
            wait_for("the app gone", PATIENCE, || {
                (inst.daemon().core_status()["app_attached"] == false).then_some(())
            });
            (app(&inst, Some("ask")), "the app was closed while the update waited")
        } else {
            inst.clock().advance(Duration::from_secs(10 * 60));
            (asks, "not all its agents were done within 10 minutes")
        };
        assert_eq!(phase(&mut app, "failed")["error"]["message"], why);
        // Whatever the agent does now ends nothing.
        report(&inst, &agent.0, "idle");
        inst.clock().advance(Duration::from_secs(60));
        assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running")], 0));
        answer(&mut app, false);
        report(&inst, &agent.0, "working");
    }
}

/// An agent zookeepr could not bring back keeps every session of its harness open, and the user is told which.
#[test]
fn a_session_that_would_not_come_back_is_never_ended() {
    let inst = plain("version 1.2.0\n");
    let mut app = app(&inst, Some("ask"));
    let agent = spawn(&inst, KEY);
    idle(&inst, std::slice::from_ref(&agent));
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    let shell = ok(&inst, &["terminal", "new", "--cwd", &cwd, "--title", "by hand"]);
    let shell = shell["id"].as_str().unwrap().to_owned();
    ok(
        &inst,
        &["terminal", "send", &shell, inst.fake().exe(KEY).to_str().unwrap()],
    );
    wait_for("the typed agent", PATIENCE, || {
        (row(&inst)["running"].as_array().map(Vec::len) == Some(2)).then_some(())
    });
    answer(&mut app, true);
    let failed = phase(&mut app, "failed");
    assert_eq!(failed["error"]["message"], "“by hand” has no session to come back to");
    assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running"); 2], 0));
}

/// AC-AGENT-54: one whose restriction cannot be repeated has a session; what it has not is a way back with the same limits.
#[test]
fn an_agent_whose_limits_cannot_be_set_again_goes_on() {
    let inst = plain("version 1.2.0\n");
    let mut app = app(&inst, Some("ask"));
    let cwd = inst.path("src/w").to_string_lossy().into_owned();
    let spawn = [
        "agent", "spawn", KEY, "--cwd", &cwd, "--prompt", "hello", "--", "--tools",
    ];
    let spawned = ok(
        &inst,
        &[&spawn[..], &["WebFetch(domain:abcdefghij0123456789xyz.example)"]].concat(),
    );
    let id = |key: &str| spawned[key].as_str().map(str::to_owned);
    let terminal = spawned["terminal"]["id"].as_str().unwrap().to_owned();
    let title = spawned["terminal"]["title"].as_str().unwrap();
    idle(&inst, &[(terminal, id("session_id").unwrap())]);
    let running = row(&inst)["running"][0].clone();
    assert_eq!(
        (&running["limited"], running.get("returns")),
        (&json!(true), None),
        "{running}"
    );
    answer(&mut app, true);
    let why = format!("the limits “{title}” was started with cannot be set again, so it keeps running as it is");
    assert_eq!(phase(&mut app, "failed")["error"]["message"], why);
    assert_eq!((states(&inst), updaters(&inst).len()), (vec![json!("running")], 0));
}

/// A core killed with the sessions told to end, before the updater ran, and one killed while it runs: each session comes
/// back once.
#[test]
fn a_core_killed_after_it_ended_the_sessions_loses_none() {
    for hold in [true, false] {
        let inst = rig(WAITS, |builder| {
            if hold {
                builder.bootstrap_env("ZOOKEEPR_TEST_HOLD", "agent.session_update")
            } else {
                builder
            }
        });
        let mut asks = app(&inst, Some("ask"));
        let agents: Vec<(String, String)> = (0..2).map(|_| spawn(&inst, KEY)).collect();
        idle(&inst, &agents);
        let sessions: Vec<String> = agents.iter().map(|(_, session)| session.clone()).collect();
        answer(&mut asks, true);
        if hold {
            wait_for("the ended sessions", PATIENCE, || {
                inst.core_log().contains("agent.session_update waits").then_some(())
            });
        } else {
            updater(&inst, 0);
        }
        assert_eq!(states(&inst), ["pending", "pending"]);
        drop(asks);
        crash(&inst);
        let mut app = app(&inst, Some("ask"));
        if !hold && cfg!(unix) {
            phase(&mut app, "updating");
            assert_eq!(started(&inst, KEY).len(), 2, "started beside the updater");
            go_on(&inst, &updaters(&inst)[0]);
        } else {
            phase(&mut app, "asking");
            answer(&mut app, false);
        }
        all_back_once(&inst, &sessions);
    }
}

/// What an ending agent and its shell still say changes nothing: a hand-typed session comes back in its shell.
#[cfg(target_os = "linux")]
#[test]
fn a_typed_session_ends_with_its_shell_and_both_come_back() {
    const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    let inst = Instance::builder().fake_harnesses(&["claude"]).build();
    inst.fake().plan(
        "[[launch]]\nharness = \"claude\"\nargv = [\"update\"]\nscript = \"up.zkfake\"\n[default]\nscript = \"agent.zkfake\"\n",
    );
    inst.fake().script("up.zkfake", "version 9.9.9\n");
    // On its way out it says that nothing works and lets the prompt come back.
    let goodbye = "wait signal HUP\nemit 7501 state=working app=claude-code\nemit 133 A\nexit 0\n";
    inst.fake().script(
        "agent.zkfake",
        &format!("session hook\nemit 7501 state=idle app=claude-code\n{goodbye}"),
    );
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {U}\nemit 7501 state=idle app=claude-code\n{goodbye}"),
    );
    let plan = std::fs::read_to_string(inst.path("fake/plan.toml")).unwrap();
    inst.fake().plan(&format!(
        "[[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n{plan}"
    ));
    inst.start_daemon_direct();
    TestApp::connect(&inst).set_up_agents();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let shell = ok(&inst, &["terminal", "new", "--cwd", dir.to_str().unwrap()]);
    let shell = shell["id"].as_str().unwrap().to_owned();
    ok(
        &inst,
        &[
            "terminal",
            "send",
            &shell,
            inst.path("fakebin/claude").to_str().unwrap(),
        ],
    );
    let typed = || inst.workspace_json().unwrap()["terminals"][0]["typed_agent"]["session_id"] == U;
    wait_for("the session on the record", PATIENCE, || typed().then_some(()));
    let rows = wait_for("the idle agent", PATIENCE, || {
        let rows = ok(&inst, &["agent", "update"]);
        (rows["harnesses"][0]["running"][0]["returns"] == true).then_some(rows)
    });
    assert_eq!(rows["harnesses"][0]["running"][0]["in_shell"], true);

    let mut app = TestApp::connect(&inst);
    say(&mut app, "claude", "start", &json!(0));
    let resumed = wait_for("the session back", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|launch| launch["mode"] == "resume")
    });
    assert_eq!(
        (&resumed["session"], &resumed["env"]["ZOOKEEPR_TERMINAL_ID"]),
        (&json!(U), &json!(shell))
    );
    assert_eq!(updaters(&inst).len(), 1);
    assert!(typed());
}
