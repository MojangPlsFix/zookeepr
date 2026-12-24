use serde_json::{Value, json};

use super::*;

fn store(rows: Value) -> HarnessVersions {
    let mut store = HarnessVersions::default();
    store.answered(Ok(
        serde_json::from_value(json!({"harnesses": rows, "check": true})).unwrap()
    ));
    store
}

/// An updater that fails after it removed its harness: nothing is left to update, also while others still wait for
/// theirs and the versions are not read again. One that left the old version can be tried again.
#[test]
fn a_harness_its_failed_updater_removed_is_not_offered() {
    let row = |key: &str| {
        json!({"harness": key, "name": key, "installed": "1.0", "latest": "1.1", "state": "newer",
               "updatable": true})
    };
    for (left, offered, version) in [
        (None, &["omp"][..], None),
        (Some("1.0"), &["pi", "omp"], Some("1.0 → 1.1")),
    ] {
        let mut store = store(json!([row("pi"), row("omp"), row("codex")]));
        assert!(store.update_asked("pi") && !store.update_asked("codex"));
        let done =
            json!({"results": [{"harness": "pi", "name": "Pi", "outcome": "failed", "from": "1.0", "to": left}]});
        store.update_ended("pi", serde_json::from_value(done).map_err(|err| err.to_string()));
        assert_eq!(store.next(), Some("codex"), "no versions are read before it ends");
        assert_eq!(store.offered(), offered);
        assert_eq!(store.shown("pi").unwrap().version.as_deref(), version);
    }
}

#[test]
fn update_is_offered_only_when_it_can_succeed() {
    let row = |key: &str, change: Value| {
        let mut row = json!({"harness": key, "name": key, "state": "newer", "updatable": true});
        row.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        row
    };
    let mut store = store(json!([
        row("free", json!({})),
        row("current", json!({"state": "current"})),
        row("future", json!({"state": "zz_future"})),
        row("managed", json!({"updatable": false})),
        row("runs", json!({"running": [{"terminal": "t_1", "title": "x"}]})),
        row("elsewhere", json!({"updating": true})),
        row("second", json!({})),
    ]));
    assert_eq!(store.offered(), ["free", "second"]);
    store.update_asked("free");
    assert_eq!(store.offered(), ["second"], "asked for once");
    // The end of one says nothing about another.
    store.update_asked("second");
    store.update_ended("second", Err("no".to_owned()));
    assert_eq!(store.offered(), ["second"]);
    store.lost();
    assert_eq!(store.offered(), ["free", "second"]);
}

#[test]
fn an_update_keeps_its_end_until_the_next_one() {
    let mut store = store(json!([{"harness": "x", "name": "X"}, {"harness": "pi", "name": "Pi"}]));
    store.update_asked("pi");
    assert!(store.ended("pi").is_none());
    let done = json!({"results": [{"harness": "pi", "name": "Pi", "outcome": "updated", "to": "1.2.0"}]});
    store.update_ended("pi", Ok(serde_json::from_value(done).unwrap()));
    let to = |store: &HarnessVersions| store.ended("pi").map(|row| (row.outcome, row.to.clone()));
    assert_eq!(to(&store), Some((UpdateOutcome::Updated, Some("1.2.0".to_owned()))));
    store.update_asked("pi");
    assert_eq!(to(&store), None);
    // Without a row of its own, an answer is a failure that says why.
    for (answer, why) in [
        (Err("busy".to_owned()), "busy"),
        (Ok(AgentUpdated::default()), "the core named no result"),
    ] {
        store.update_ended("pi", answer);
        let row = store.ended("pi").unwrap();
        assert_eq!((row.outcome, row.log.join("")), (UpdateOutcome::Failed, why.to_owned()));
        assert_eq!(row.name, "Pi");
    }
}

#[test]
fn a_failed_question_keeps_the_last_rows() {
    let mut store = store(json!([{"harness": "pi", "name": "Pi"}]));
    assert!(store.ask(&[]));
    assert!(!store.answered(Err("no".to_owned())));
    assert_eq!((store.asking, store.error.as_deref()), (false, Some("no")));
    assert_eq!(store.answer.as_ref().unwrap().harnesses.len(), 1);
    store.answered(Ok(AgentVersions::default()));
    assert_eq!(store.error, None);
}

/// One harness's row, what is told of it, and the notes' texts.
fn shown(store: &HarnessVersions) -> (Shown, Vec<String>) {
    let shown = store.shown("claude").unwrap_or_default();
    let notes = shown.notes.iter().map(|note| note.text.clone()).collect();
    (shown, notes)
}

fn one(change: Value) -> HarnessVersions {
    let mut row = json!({"harness": "claude", "name": "Claude Code", "installed": "2.1.356", "latest": "2.1.360",
                         "state": "newer", "updatable": true});
    row.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
    store(json!([row]))
}

#[test]
fn a_row_says_the_newest_version_only_when_it_differs() {
    let (newer, notes) = shown(&one(json!({})));
    assert_eq!(newer.version.as_deref(), Some("2.1.356 → 2.1.360"));
    assert_eq!((newer.update_to.as_deref(), notes.len()), (Some("2.1.360"), 0));
    let (current, _) = shown(&one(json!({"state": "current", "installed": "2.1.360"})));
    assert_eq!((current.version.as_deref(), current.update_to), (Some("2.1.360"), None));
    // The check is off, or the publisher never answered.
    let (alone, _) = shown(&one(json!({"state": "unknown", "latest": null})));
    assert_eq!((alone.version.as_deref(), alone.update_to), (Some("2.1.356"), None));
    // Nothing known, nothing said: no version, no such row, no answer yet.
    assert_eq!(
        one(json!({"state": "unknown", "installed": null, "latest": null})).shown("claude"),
        None
    );
    assert_eq!(one(json!({})).shown("pi"), None);
    assert_eq!(HarnessVersions::default().shown("claude"), None);
}

#[test]
fn a_row_says_why_it_offers_no_update() {
    let runs = |titles: &[&str]| -> String {
        let at: Vec<Value> = titles
            .iter()
            .map(|title| json!({"terminal": "t_1", "title": title}))
            .collect();
        let (row, notes) = shown(&one(json!({"running": at})));
        assert_eq!((row.update_to, row.command), (None, None));
        notes.join("|")
    };
    assert_eq!(
        runs(&["fix login"]),
        "“fix login” has no session to come back to. Send it a message or close it, then update."
    );
    assert_eq!(
        runs(&["a", "b"]),
        "“a” and “b” have no session to come back to. Send them a message or close them, then update."
    );
    assert_eq!(
        runs(&["a", "b", "c"]),
        "“a”, “b” and “c” have no session to come back to. Send them a message or close them, then update."
    );
    assert_eq!(
        runs(&["a", "b", "c", "d", "e"]),
        "“a”, “b”, “c” and 2 more have no session to come back to. Send them a message or close them, then update."
    );
    // A core from before sessions came back with an update tells nothing of theirs: the row blames the core, not them.
    let of_older = |restart: bool, titles: &[&str]| {
        let at: Vec<Value> = titles
            .iter()
            .map(|title| json!({"terminal": "t_1", "title": title}))
            .collect();
        let mut store = one(json!({"running": at}));
        store.older = Some(OlderCore { restart });
        let (row, notes) = shown(&store);
        assert_eq!((row.update_to, row.command), (None, None));
        notes.join("|")
    };
    assert_eq!(
        of_older(true, &["fix login", "api"]),
        "Runs in “fix login” and “api”. Click “Restart core” above the terminal, then update here with them open."
    );
    assert_eq!(
        of_older(true, &["api"]),
        "Runs in “api”. Click “Restart core” above the terminal, then update here with it open."
    );
    assert_eq!(of_older(false, &["api"]), "Runs in “api”. Quit it there to update.");
    assert_eq!(
        of_older(false, &["a", "b"]),
        "Runs in “a” and “b”. Quit them there to update."
    );
    // Without a newer version neither the agents nor the installer matter.
    let managed = json!({"reason": "installed with npm for all users", "command": "sudo npm install -g x@latest"});
    let current = json!({"state": "current", "updatable": false, "manual": managed,
                         "running": [{"terminal": "t_1", "title": "x"}]});
    let (row, notes) = shown(&one(current));
    assert_eq!((row.command, notes.len()), (None, 0));
    let (row, notes) = shown(&one(json!({"updatable": false, "manual": managed})));
    assert_eq!(notes, ["Installed with npm for all users."]);
    assert_eq!(row.command.as_deref(), Some("sudo npm install -g x@latest"));
    assert_eq!(row.update_to, None);
    let (row, notes) = shown(&one(json!({"state": "current", "warning": "it is too old"})));
    assert_eq!((notes, row.notes[0].alert), (vec!["It is too old.".to_owned()], true));
}

#[test]
fn a_row_says_how_its_update_goes_and_ended() {
    let mut store = one(json!({"warning": "it is too old"}));
    assert!(store.update_asked("claude"));
    let (row, notes) = shown(&store);
    assert_eq!(
        (row.progress, row.update_to, notes.len()),
        (Some(Progress::Running), None, 0)
    );
    assert!(store.updates());

    let end = |change: Value| -> Result<AgentUpdated, String> {
        let mut row = json!({"harness": "claude", "name": "Claude Code"});
        row.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        Ok(serde_json::from_value(json!({"results": [row]})).unwrap())
    };
    let mut store = one(json!({}));
    let failed = json!({"outcome": "failed", "to": "2.1.356", "error": {"code": "update_failed", "message": "the updater ended"},
                        "log": ["one", "two"]});
    store.update_asked("claude");
    store.update_ended("claude", end(failed));
    assert!(!store.updates());
    let (row, notes) = shown(&store);
    assert_eq!(notes, ["Not updated: The updater ended."]);
    assert_eq!((row.notes[0].alert, row.notes[0].detail.as_str()), (true, "one\ntwo"));
    assert!(row.update_to.is_some(), "it can be tried again");
    // Kept for the next look at the page, until the harness is current all the same.
    store.opened();
    assert_eq!(shown(&store).1.len(), 1);
    let current = json!([{"harness": "claude", "name": "Claude Code", "state": "current"}]);
    store.answered(Ok(serde_json::from_value(json!({"harnesses": current})).unwrap()));
    assert_eq!(store.shown("claude"), None);

    // Without an answer there is only the reason.
    let mut store = one(json!({}));
    store.update_ended("claude", Err("the link ended".to_owned()));
    let (row, notes) = shown(&store);
    assert_eq!(notes, ["Not updated: The link ended."]);
    assert_eq!(row.notes[0].detail, "");

    // Refused for running agents: their note is the versions' own, gone with them.
    let mut store = one(json!({}));
    let running = json!([{"terminal": "t_1", "title": "api"}]);
    let refused = json!({"outcome": "refused", "running": running, "error": {"code": "busy", "message": "runs"}});
    store.update_ended("claude", end(refused));
    assert_eq!(
        shown(&store).1,
        ["“api” has no session to come back to. Send it a message or close it, then update."]
    );
    assert!(store.ended("claude").is_none() && store.offered().is_empty());
    // Refused for anything else.
    let mut store = one(json!({}));
    store.update_ended(
        "claude",
        end(json!({"outcome": "refused", "error": {"code": "busy", "message": "busy"}})),
    );
    assert_eq!(shown(&store).1, ["Not updated: Busy."]);

    // Done: said until the page opens again.
    let mut store = one(json!({"state": "current"}));
    store.update_ended("claude", end(json!({"outcome": "updated", "from": "2.1.355"})));
    let (row, notes) = shown(&store);
    assert_eq!(
        (notes, row.notes[0].alert),
        (vec!["Updated from 2.1.355.".to_owned()], false)
    );
    store.opened();
    assert_eq!(shown(&store).1.len(), 0);
}

/// Until the versions are read again, the row is the new version's: another click would run the updater once more.
#[test]
fn an_update_that_went_well_is_not_offered_again() {
    let done = |outcome: &str| -> Result<AgentUpdated, String> {
        let row = json!({"harness": "claude", "name": "Claude Code", "outcome": outcome, "from": "2.1.356",
                         "to": "2.1.360"});
        Ok(serde_json::from_value(json!({"results": [row]})).unwrap())
    };
    for outcome in ["updated", "current"] {
        let mut store = one(json!({"warning": "it is too old"}));
        let before = store.answer.clone().unwrap();
        store.update_asked("claude");
        // A question from before its end, whose answer comes after it and tells the old version.
        assert!(store.ask(&[]));
        store.update_ended("claude", done(outcome));
        assert!(!store.ask(&[]));
        for _ in 0..2 {
            let (row, notes) = shown(&store);
            assert_eq!(
                (row.version.as_deref(), row.update_to, row.progress),
                (Some("2.1.360"), None, None)
            );
            assert!(store.offered().is_empty() && !notes.contains(&"It is too old.".to_owned()));
            store.answered(Ok(before.clone()));
        }
        // The next answer counts again.
        assert_eq!(store.offered(), ["claude"]);
    }
}

#[test]
fn a_failure_outlives_its_harness() {
    let mut store = one(json!({}));
    store.update_asked("claude");
    store.update_ended("claude", Err("no space left".to_owned()));
    store.answered(Ok(AgentVersions::default()));
    store.opened();
    assert_eq!(shown(&store).1, ["Not updated: No space left."]);
}

#[test]
fn updates_take_turns() {
    let row = |key: &str, updating| json!({"harness": key, "name": key, "updating": updating});
    let mut store = store(json!([row("a", false), row("b", false), row("c", true)]));
    assert!(store.updates_elsewhere(), "c was not asked for here");
    assert!(store.update_asked("a"));
    assert!(
        !store.update_asked("b") && !store.update_asked("a"),
        "b waits, a is asked once"
    );
    let progress = |store: &HarnessVersions| ["a", "b", "c"].map(|key| store.shown(key).and_then(|row| row.progress));
    use Progress::{Running, Waiting};
    assert_eq!(progress(&store), [Some(Running), Some(Waiting), Some(Running)]);
    store.update_ended("a", Err("no".to_owned()));
    assert_eq!(store.next(), Some("b"));
    assert_eq!(progress(&store)[1], Some(Running));
    store.update_ended("b", Err("no".to_owned()));
    assert_eq!(store.next(), None);
    store.update_asked("c");
    assert!(!store.updates_elsewhere());
}

/// The versions are read after the last update only, so a row read during its own must not say `Updating…` till then.
#[test]
fn a_row_read_during_its_update_is_done_with_it() {
    let row = |key: &str| json!({"harness": key, "name": key, "installed": "1.0", "updating": key == "a"});
    for (outcome, progress) in [
        ("updated", None),
        ("failed", None),
        // Something else updates it.
        ("refused", Some(Progress::Running)),
    ] {
        let mut store = store(json!([row("a"), row("b")]));
        store.update_asked("a");
        store.update_asked("b");
        let done = json!({"results": [{"harness": "a", "name": "a", "outcome": outcome, "to": "1.1"}]});
        store.update_ended("a", Ok(serde_json::from_value(done).unwrap()));
        assert_eq!(store.shown("a").and_then(|shown| shown.progress), progress, "{outcome}");
        assert_eq!(store.updates_elsewhere(), progress.is_some());
    }
}

#[test]
fn a_question_during_an_answer_follows_it() {
    let mut store = HarnessVersions::default();
    assert!(store.ask(&[]));
    assert!(!store.answered(Ok(AgentVersions::default())));
    assert!(store.ask(&[]) && !store.ask(&[]));
    assert!(store.answered(Ok(AgentVersions::default())), "once more");
    assert!(store.ask(&[]) && !store.answered(Ok(AgentVersions::default())));
    assert!(store.ask(&[]) && !store.ask(&[]));
    store.lost();
    assert!(
        store.ask(&[]) && !store.answered(Ok(AgentVersions::default())),
        "a new link"
    );
}

fn round(phase: &str, change: Value) -> SessionUpdate {
    let mut round =
        json!({"harness": "claude", "name": "Claude Code", "phase": phase, "from": "2.1.356", "to": "2.1.360"});
    round
        .as_object_mut()
        .unwrap()
        .extend(change.as_object().unwrap().clone());
    serde_json::from_value(round).unwrap()
}

/// Open sessions are in the way only when one of them would not come back.
#[test]
fn an_update_with_open_sessions_is_offered_when_each_comes_back() {
    let open = |returns: [bool; 2]| {
        let at = |(i, returns): (usize, &bool)| json!({"terminal": format!("t_{i}"), "title": format!("tab {i}"), "returns": returns});
        let at: Vec<Value> = returns.iter().enumerate().map(at).collect();
        one(json!({"running": at}))
    };
    let store = open([true, true]);
    let (row, notes) = shown(&store);
    assert_eq!(
        (row.update_to.as_deref(), row.sessions, row.waits),
        (Some("2.1.360"), 2, false)
    );
    assert!(
        notes.join("|").starts_with("2 open sessions end and come back"),
        "{notes:?}"
    );
    assert!(store.offered().is_empty(), "`Update agents` ends no session");
    let (row, notes) = shown(&open([true, false]));
    assert_eq!((row.update_to, row.sessions), (None, 0));
    // Only what stands in the way is named, and what helps.
    let one = "“tab 1” has no session to come back to. Send it a message or close it, then update.";
    assert_eq!(notes, [one]);
    let both = "“tab 0” and “tab 1” have no session to come back to. Send them a message or close them, then update.";
    assert_eq!(shown(&open([false, false])).1, [both]);
}

/// One nobody has written to yet has no session to come back to, and is in nobody's way.
#[test]
fn an_unwritten_agent_does_not_keep_an_update_from_being_offered() {
    let unwritten = json!([{"terminal": "t_1", "title": "api", "returns": true}, {"terminal": "t_2", "title": "notes", "empty": true}]);
    let (row, notes) = shown(&one(json!({"running": unwritten})));
    assert_eq!((row.update_to.as_deref(), row.sessions), (Some("2.1.360"), 2));
    assert!(notes[0].ends_with(" “notes” starts empty."), "{notes:?}");
}

/// Whatever an agent does that nobody had written to, the core is asked again whether it still starts empty.
#[test]
fn the_page_asks_again_when_an_unwritten_agent_moves() {
    let idle = agent(Some("idle"), 0, 1);
    for (state, asks) in [("idle", false), ("working", true), ("blocked", true)] {
        let mut store = one(json!({"running": [{"terminal": "t_00000001", "title": "api", "empty": true}]}));
        let rows = store.answer.clone().unwrap();
        store.ask(std::slice::from_ref(&idle));
        store.answered(Ok(rows));
        let now = [agent(Some(state), 0, 1)];
        store.follow(&now);
        assert_eq!(store.outdated(&now), asks, "{state}");
    }
}

#[test]
fn a_row_follows_the_update_of_its_sessions() {
    let mut store = one(json!({"running": [{"terminal": "t_1", "title": "api", "returns": true}]}));
    let busy = json!({"waiting_for": [{"terminal": "t_1", "title": "api", "busy": true}]});
    assert_eq!(store.sessions_told(&[round("waiting", busy)]), Some(false));
    let (row, notes) = shown(&store);
    assert_eq!((row.waits, row.update_to, row.progress), (true, None, None));
    assert_eq!(notes, ["Starts once “api” is done. Waits 10 minutes at most."]);

    assert_eq!(
        store.sessions_told(&[round("updating", json!({"sessions": 1}))]),
        Some(false)
    );
    let (row, notes) = shown(&store);
    assert_eq!(
        (row.waits, row.progress, notes),
        (
            false,
            Some(Progress::Running),
            vec![session_updates::COME_BACK.to_owned()]
        )
    );
    assert_eq!(store.sessions_told(&[]), Some(true));
    let (row, notes) = shown(&store);
    assert_eq!(
        (row.version.as_deref(), row.update_to, row.progress),
        (Some("2.1.360"), None, None)
    );
    assert_eq!(notes, ["Updated from 2.1.356."]);
    assert_eq!(store.sessions_told(&[]), None);

    // A failure stays on the row until the next try.
    let mut store = one(json!({"running": [{"terminal": "t_1", "title": "api", "returns": true}]}));
    let error = json!({"error": {"code": "timeout", "message": "it hung"}, "log": ["last"]});
    assert_eq!(store.sessions_told(&[round("failed", error)]), Some(true));
    let (row, notes) = shown(&store);
    assert_eq!(
        (row.sessions, notes.last().map(String::as_str)),
        (1, Some("Not updated: It hung."))
    );
    assert_eq!(row.notes.last().unwrap().detail, "last");
    // Each harness has one end, its last.
    let codex = round("failed", json!({"harness": "codex", "name": "Codex", "to": "0.179.0"}));
    assert_eq!(store.sessions_told(&[round("failed", json!({})), codex]), Some(true));
    let ends = store.ended.iter().map(|end| (end.name.as_str(), end.to.as_deref()));
    let want = [("Claude Code", Some("2.1.360")), ("Codex", Some("0.179.0"))];
    assert_eq!(ends.collect::<Vec<_>>(), want);
    store.sessions_told(&[round("waiting", json!({}))]);
    assert_eq!(shown(&store).1, ["Starts in a moment."]);
    store.lost();
    assert!(!shown(&store).0.waits);
}

/// The word beside the version says what a press does, else how far the update is.
#[test]
fn a_row_has_one_word_for_its_update() {
    let of = |update: bool, sessions, waits, progress| {
        let shown = Shown {
            update_to: update.then(|| "1.1".to_owned()),
            sessions,
            waits,
            progress,
            ..Shown::default()
        };
        shown.word()
    };
    assert_eq!(of(false, 0, false, None), None);
    assert_eq!(of(true, 0, false, None), Some(UPDATE));
    assert_eq!(of(true, 1, false, None), Some(UPDATE_SESSIONS));
    assert_eq!(of(false, 0, true, None), Some(CANCEL));
    assert_eq!(of(true, 1, false, Some(Progress::Waiting)), Some(WAITING));
    assert_eq!(of(false, 0, false, Some(Progress::Running)), Some(UPDATING));
}

/// `t_00000001` as it tells `state` after `turns` turns, its record on session `sessions`.
fn agent(state: Option<&str>, turns: u32, sessions: u32) -> TerminalInfo {
    let status = state.map(|state| json!({"seq": 1, "word": "x", "state": state, "completion_gen": turns}));
    serde_json::from_value(json!({
        "id": "t_00000001", "title": "api", "env": "native", "cwd": "/w", "kind": "command", "running": true,
        "harness": "claude", "persistence": "durable", "status": status, "sessions": sessions
    }))
    .unwrap()
}

/// What was read while `then` ran, which `returns` or not.
fn read(then: &TerminalInfo, returns: bool) -> HarnessVersions {
    let at = json!({"terminal": "t_00000001", "title": "api", "returns": returns});
    let mut store = one(json!({"running": [at]}));
    let rows = store.answer.clone().unwrap();
    store.ask(std::slice::from_ref(then));
    store.answered(Ok(rows));
    store
}

/// An open page knows at once who works, without a read.
#[test]
fn the_page_follows_who_works() {
    let mut open = read(&agent(Some("idle"), 0, 1), true);
    for (state, busy, changed) in [
        (Some("idle"), false, false),
        (Some("working"), true, true),
        (Some("blocked"), true, false),
        (None, true, false),
        (Some("done"), false, true),
    ] {
        let now = [agent(state, 1, 1)];
        assert_eq!(open.follow(&now), changed, "{state:?}");
        let running = &open.answer.as_ref().unwrap().harnesses[0].running;
        assert_eq!((running[0].busy, open.outdated(&now)), (busy, false), "{state:?}");
    }
}

/// An agent that could not be brought back is asked about again when its session may be there: compared with what it told
/// last, not with what it told when the page asked.
#[test]
fn the_page_asks_again_when_a_session_may_be_there() {
    let idle = agent(Some("idle"), 3, 0);
    for (then, told, again, case) in [
        (agent(None, 0, 0), vec![idle.clone()], true, "its first word"),
        (agent(None, 0, 0), vec![agent(None, 0, 0)], false, "nothing told"),
        (idle.clone(), vec![idle.clone()], false, "no news"),
        (idle.clone(), vec![agent(Some("working"), 3, 0)], false, "a turn began"),
        (
            idle.clone(),
            vec![agent(Some("working"), 3, 0), idle.clone()],
            true,
            "a turn without a result",
        ),
        (
            idle.clone(),
            vec![agent(Some("idle"), 4, 0)],
            true,
            "a whole turn between two looks",
        ),
    ] {
        for (returns, asks) in [(false, again), (true, false)] {
            let mut store = read(&then, returns);
            for now in &told {
                store.follow(std::slice::from_ref(now));
            }
            assert_eq!(
                store.outdated(&told[told.len() - 1..]),
                asks,
                "{case}, returns {returns}"
            );
        }
    }
    // Another session may be gone where the last one was there, too.
    for (then, now) in [(0, 1), (1, 2), (1, 0)] {
        for returns in [true, false] {
            let mut store = read(&agent(Some("idle"), 3, then), returns);
            let now = [agent(Some("idle"), 3, now)];
            store.follow(&now);
            assert!(store.outdated(&now), "{then} then {now:?}, returns {returns}");
        }
    }
    // While an answer is on its way nobody knows what it will say.
    let mut store = read(&idle, true);
    store.ask(std::slice::from_ref(&idle));
    let later = [agent(Some("idle"), 4, 0)];
    store.follow(&later);
    assert!(store.outdated(&later));
    store.answered(Ok(AgentVersions::default()));
    store.ask(&later);
    assert!(!store.outdated(&later), "asked again");
}

#[test]
fn versions_are_read_again_when_agents_come_and_go() {
    let idle = agent(Some("idle"), 0, 1);
    let another = TerminalInfo {
        id: "t_00000002".parse().unwrap(),
        ..idle.clone()
    };
    let mut two = one(json!({}));
    two.ask(&[idle.clone(), another.clone()]);
    assert!(two.outdated(std::slice::from_ref(&another)), "one of two ended");
    let named = read(&idle, true);
    let other = TerminalInfo {
        harness: Some("pi".into()),
        ..idle.clone()
    };
    assert!(named.outdated(&[]) && named.outdated(&[other]) && named.outdated(&[idle, another]));
}
