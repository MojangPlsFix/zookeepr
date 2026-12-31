use serde_json::{Value, json};

use super::*;
use crate::vm::close::{Button, DialogState, Resolution};
use crate::vm::harness_versions::HarnessVersions;
use crate::vm::skills::{Command, EnvInfo, Page, Stop};

fn at(title: &str, change: Value) -> RunningIn {
    let mut at = json!({"terminal": "t_00000001", "title": title, "returns": true});
    at.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
    serde_json::from_value(at).unwrap()
}

fn one(harness: &str, phase: &str, sessions: u32) -> SessionUpdate {
    let error = (phase == "failed").then(|| json!({"code": "timeout", "message": "it did not end within 10 min"}));
    serde_json::from_value(json!({
        "harness": harness, "round": harness.len(), "name": harness.to_uppercase(), "phase": phase, "from": "1.0", "to": "1.1",
        "sessions": sessions, "error": error
    }))
    .unwrap()
}

fn of(harness: &str, round: u64) -> SessionUpdateOf {
    let harness = harness.to_owned();
    SessionUpdateOf { harness, round }
}

fn told(updates: &[SessionUpdate]) -> SessionUpdates {
    let mut sessions = SessionUpdates::default();
    sessions.told(updates);
    sessions
}

fn env<'a>(id: &'a str, name: &'a str, state: EnvState, sessions: &'a SessionUpdates) -> Env<'a> {
    Env {
        id,
        name,
        state,
        sessions,
    }
}

#[test]
fn the_question_names_harnesses_versions_and_environments() {
    let (native, wsl) = (
        told(&[one("claude", "asking", 3), one("pi", "updating", 1)]),
        told(&[one("omp", "asking", 1), one("claude", "waiting", 2)]),
    );
    let alone = question(&[env("native", "Windows", EnvState::Connected, &native)]).unwrap();
    assert_eq!(alone.body, format!("{BODY}\nCLAUDE: 1.0 → 1.1, 3 sessions"));

    let envs = [
        env("native", "Windows", EnvState::Connected, &native),
        env("wsl:Ubuntu", "Ubuntu", EnvState::Connected, &wsl),
        env("wsl:Arch", "Arch", EnvState::Stopped, &native),
    ];
    let both = question(&envs).unwrap();
    assert_eq!(
        both.body,
        format!("{BODY}\nCLAUDE in Windows: 1.0 → 1.1, 3 sessions\nOMP in Ubuntu: 1.0 → 1.1, 1 session")
    );
    let named = vec![
        ("native".to_owned(), vec![of("claude", 6)]),
        ("wsl:Ubuntu".to_owned(), vec![of("omp", 3)]),
    ];
    let answer = |resolution| both.action_for(resolution, false);
    for (resolution, update) in [(Resolution::Confirmed, true), (Resolution::Cancelled, false)] {
        let named = named.clone();
        assert_eq!(answer(resolution), Some(Action::UpdateFirst { update, named }));
    }
    assert_eq!(
        (both.confirm.as_str(), both.decline.as_ref().unwrap().label.as_str()),
        (UPDATE, RESUME)
    );
    // A key meant for the terminal agrees to nothing.
    assert_eq!(DialogState::of(&both).focus(), Button::Cancel);

    let quiet = told(&[one("claude", "failed", 0)]);
    assert_eq!(question(&[env("native", "Windows", EnvState::Connected, &quiet)]), None);
    assert!(native.asks() && !quiet.asks());
}

/// The core tells the question on until it has the answer: it is not asked again meanwhile, and one it asks later is new.
#[test]
fn an_answered_question_is_not_asked_again() {
    let (claude, pi) = (one("claude", "asking", 3), one("pi", "asking", 1));
    let mut sessions = told(&[claude, pi.clone()]);
    assert_eq!(sessions.unanswered(), 4);
    sessions.answered(&[of("claude", 6)]);
    assert_eq!(sessions.unanswered(), 1);
    let asked = |sessions: &SessionUpdates| {
        let dialog = question(&[env("native", "Linux", EnvState::Connected, sessions)]);
        dialog.map(|dialog| dialog.body.lines().skip(1).collect::<Vec<_>>().join("+"))
    };
    let mut alone = told(&[one("claude", "asking", 3)]);
    alone.answered(&[of("claude", 6)]);
    alone.told(&[one("claude", "asking", 2)]);
    assert!(!alone.asks(), "still on its way");
    let only_pi = Some("PI: 1.0 → 1.1, 1 session".to_owned());
    assert_eq!(asked(&sessions), only_pi);
    sessions.told(&[one("claude", "asking", 2), pi.clone()]);
    assert_eq!(asked(&sessions), only_pi, "a tab was closed before the answer came");
    sessions.told(std::slice::from_ref(&pi));
    sessions.answered(&[of("pi", 2)]);
    assert!(!sessions.asks());
    assert_eq!(sessions.unanswered(), 0);
    let later = SessionUpdate {
        round: 9,
        ..one("claude", "asking", 3)
    };
    sessions.told(&[later, pi]);
    assert_eq!(asked(&sessions), Some("CLAUDE: 1.0 → 1.1, 3 sessions".to_owned()));
    sessions.lost();
    sessions.told(&[one("pi", "asking", 1)]);
    assert!(sessions.asks(), "the answer may have been lost with the link");
}

#[test]
fn a_starting_environment_is_waited_for_but_not_for_ever() {
    let none = SessionUpdates::default();
    let with = |state| {
        [
            env("native", "Windows", EnvState::Connected, &none),
            env("wsl:Ubuntu", "Ubuntu", state, &none),
        ]
    };
    assert_eq!(asked_at(&with(EnvState::Starting), 100, 100), Some(100 + WAIT_MS));
    assert_eq!(
        asked_at(&with(EnvState::Starting), 100, 99 + WAIT_MS),
        Some(100 + WAIT_MS)
    );
    assert_eq!(asked_at(&with(EnvState::Starting), 100, 100 + WAIT_MS), None);
    for state in [EnvState::Connected, EnvState::Stopped] {
        assert_eq!(asked_at(&with(state), 100, 100), None, "{state:?}");
    }
    // A server may never answer.
    let server = env("ssh:build", "Build box", EnvState::Starting, &none);
    assert_eq!(asked_at(&[server], 100, 100), None);
}

/// A core that still reads a version may ask about that harness too: one question names both.
#[test]
fn a_version_that_is_read_is_waited_for() {
    let reads = told(&[one("claude", "asking", 1), one("pi", "checking", 1)]);
    let asks = told(&[one("claude", "asking", 1)]);
    let two = |state, other| {
        [
            env("native", "Windows", EnvState::Connected, &asks),
            env("wsl:Ubuntu", "Ubuntu", state, other),
        ]
    };
    assert!(checking(&two(EnvState::Connected, &reads)));
    assert!(!checking(&two(EnvState::Connected, &asks)));
    assert!(!checking(&two(EnvState::Stopped, &reads)), "nothing comes from there");
    let server = env("ssh:build", "Build box", EnvState::Connected, &reads);
    assert!(!checking(&[server]), "a server holds up no question");
    assert!(!told(&[one("pi", "checking", 1)]).asks());
}

#[test]
fn news_says_what_is_over_once() {
    let mut sessions = SessionUpdates::default();
    assert_eq!(sessions.told(&[]), None);
    let (asking, updating) = (one("claude", "asking", 2), one("claude", "updating", 2));
    assert_eq!(sessions.told(std::slice::from_ref(&asking)), Some(vec![]));
    assert_eq!(sessions.told(std::slice::from_ref(&asking)), None, "no news");
    assert!(sessions.holds("claude") && !sessions.updates("claude") && !sessions.holds("pi"));
    assert_eq!(sessions.told(std::slice::from_ref(&updating)), Some(vec![]));
    assert!(sessions.updates("claude"));
    assert_eq!(sessions.told(&[]), Some(vec![updating.clone()]), "it went well");
    assert!(sessions.take_failed().is_empty());

    // Declined, or its tabs were closed: nothing was updated.
    sessions.told(&[asking]);
    assert_eq!(sessions.told(&[]), Some(vec![]));

    let failed = one("claude", "failed", 0);
    sessions.told(&[updating]);
    assert_eq!(sessions.told(std::slice::from_ref(&failed)), Some(vec![failed.clone()]));
    assert!(!sessions.holds("claude"), "it can be tried again");
    let other = one("pi", "waiting", 0);
    assert_eq!(sessions.told(&[failed.clone(), other]), Some(vec![]), "told before");
    assert_eq!(sessions.waits("pi"), Some(&[][..]));
    assert_eq!(sessions.waits("claude"), None);
    assert_eq!(sessions.take_failed(), [failed]);
    assert!(sessions.take_failed().is_empty(), "told once");
    sessions.lost();
    assert_eq!(sessions, SessionUpdates::default());
}

#[test]
fn a_row_says_what_an_update_does_to_the_open_sessions() {
    let idle = at("api", json!({}));
    assert_eq!(
        ends(std::slice::from_ref(&idle)),
        "1 open session ends and comes back in its tab. Unsent text and earlier output are lost."
    );
    let all = [
        idle,
        at("docs", json!({"busy": true, "in_shell": true})),
        at("fix", json!({"busy": true})),
    ];
    assert_eq!(
        ends(&all),
        "3 open sessions end and come back in their tabs. Unsent text and earlier output are lost. Anything else in the \
         tab ends too. Waits while “docs” and “fix” are busy."
    );
    assert!(ends(&all[..2]).ends_with(" Waits while “docs” is busy."));
    assert_eq!(
        waits_for(&all[1..]),
        "Starts once “docs” and “fix” are done. Waits 10 minutes at most."
    );
    assert_eq!(
        waits_for(&all[..1]),
        "Starts once “api” is done. Waits 10 minutes at most."
    );
    assert_eq!(waits_for(&[]), "Starts in a moment.");
}

/// AC-PANEL-57: the tabs that have nothing to come back with are named; one that works by now has.
#[test]
fn a_row_says_which_tabs_start_empty() {
    let empty = |title: &str, busy: bool| at(title, json!({"returns": false, "empty": true, "busy": busy}));
    let lost = "3 open sessions end and come back in their tabs. Unsent text and earlier output are lost.";
    let all = [at("api", json!({})), empty("notes", false), empty("docs", false)];
    assert_eq!(ends(&all), format!("{lost} “notes” and “docs” start empty."));
    let all = [
        empty("notes", false),
        empty("docs", true),
        at("api", json!({"in_shell": true})),
    ];
    let says = " “notes” starts empty. Anything else in the tab ends too. Waits while “docs” is busy.";
    assert_eq!(ends(&all), format!("{lost}{says}"));
    // It stands in nobody's way.
    let stuck = at("old", json!({"returns": false}));
    assert!(stands_in_the_way(&[empty("notes", false), stuck]).starts_with("“old” has no session"));
}

#[test]
fn a_failure_is_told_with_its_reason() {
    let failure = one("claude", "failed", 0);
    assert_eq!(
        failed(&failure, None),
        "CLAUDE was not updated: It did not end within 10 min."
    );
    assert_eq!(
        failed(&failure, Some("Ubuntu")),
        "CLAUDE in Ubuntu was not updated: It did not end within 10 min."
    );
}

/// AC-PANEL-57: the row's word asks for the update with its sessions, then for the end of the wait, and `Update agents`
/// never for either.
#[test]
fn a_row_asks_for_its_sessions_and_calls_the_wait_off() {
    let mut page = Page::open(&[EnvInfo {
        id: "native".into(),
        label: "Linux".into(),
        state: EnvState::Connected,
        home: "/home/u".into(),
    }]);
    let status = json!({"harnesses": [{"harness": "pi", "name": "Pi", "state": "installed", "action": "remove"}]});
    let status = serde_json::from_value(status).unwrap();
    page.answered("native", &status, false, &crate::vm::setup::SetupCall::Status);
    let mut versions = HarnessVersions::default();
    let mut press = |updates: &[SessionUpdate], running: Value| {
        let rows = json!({"harnesses": [{"harness": "pi", "name": "Pi", "installed": "1.0", "latest": "1.1",
                                         "state": "newer", "updatable": true, "running": running}]});
        versions.answered(Ok(serde_json::from_value(rows).unwrap()));
        versions.sessions_told(updates);
        page.set_versions("native", &versions);
        let stop = Stop::Update {
            env: "native".into(),
            key: "pi".into(),
        };
        let at = page.focus_on(&stop);
        (at, page.activate(&stop), page.stops().contains(&Stop::UpdateAll))
    };
    let asks = |update| {
        Some(Command::Sessions {
            env: "native".into(),
            key: "pi".into(),
            update,
        })
    };
    let open = json!([at("a", json!({}))]);
    assert_eq!(press(&[], open.clone()), (true, asks(true), false));
    assert_eq!(
        press(&[one("pi", "waiting", 0)], open.clone()),
        (true, asks(false), false)
    );
    assert_eq!(press(&[one("pi", "updating", 1)], json!([])), (true, None, false));
    assert_eq!(press(&[one("pi", "failed", 0)], open), (true, asks(true), false));
    let plain = Command::Update(vec![("native".into(), "pi".into())]);
    assert_eq!(press(&[], json!([])), (true, Some(plain), true));
}

/// AC-COPY: the words are `docs/ui/ui-spec.toml`'s.
#[test]
fn copy_matches_the_ui_spec() {
    let spec: toml::Table = include_str!("../../../../docs/ui/ui-spec.toml").parse().unwrap();
    let copy = |key: &str| spec["copy"][key].as_str().unwrap_or_else(|| panic!("copy.{key}"));
    assert_eq!((copy("update_first_title"), copy("update_first_body")), (TITLE, BODY));
    let answers: Vec<_> = spec["copy"]["update_first_answers"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    assert_eq!(answers, [&toml::Value::from(UPDATE), &toml::Value::from(RESUME)]);
    let filled = |key: &str, values: &[(&str, &str)]| {
        let fill = |text: String, (name, value): &(&str, &str)| text.replace(&format!("{{{name}}}"), value);
        values.iter().fold(copy(key).to_owned(), fill)
    };
    let of = [
        ("harness", "PI"),
        ("env", "Ubuntu"),
        ("from", "1.0"),
        ("to", "1.1"),
        ("count", "2"),
    ];
    assert_eq!(
        line(&one("pi", "asking", 2), Some("Ubuntu")),
        filled("update_first_line", &of)
    );
    let reason = ("reason", "It did not end within 10 min.");
    let failed_line = filled("update_first_failed", &[of[0], of[1], reason]);
    assert_eq!(failed(&one("pi", "failed", 0), Some("Ubuntu")), failed_line);
    let busy = at("a", json!({"busy": true, "in_shell": true}));
    let agents = [("agents", "“a”")];
    let whole = [
        filled("skills_sessions_end", &[("count", "2")]),
        filled("skills_sessions_end_empty", &[("agents", "“b”")]),
        filled("skills_sessions_end_shell", &[]),
        filled("skills_sessions_end_busy", &agents),
    ];
    let empty = at("b", json!({"returns": false, "empty": true}));
    assert_eq!(ends(&[empty, busy.clone()]), whole.join(" "));
    assert_eq!(waits_for(&[busy]), filled("skills_waits_for", &agents));
    let without = at("b", json!({"returns": false}));
    let limited = at("a", json!({"returns": false, "limited": true}));
    let whole = [
        filled("skills_sessions_stuck", &[("agents", "“b”")]),
        filled("skills_sessions_limited", &agents),
    ];
    assert_eq!(stands_in_the_way(&[limited.clone(), without]), whole.join(" "));
    assert_eq!(
        stands_in_the_way(&[limited.clone(), limited]),
        "“a” and “a” keep running as they are: the limits they were started with cannot be set again. Close them, then update."
    );
    assert_eq!(
        spec["motion"]["update_first_wait_ms"].as_integer(),
        i64::try_from(WAIT_MS).ok()
    );
}

/// With no window nobody is told, and a core may go on and on.
#[test]
fn only_the_latest_failures_wait_to_be_told() {
    let mut sessions = SessionUpdates::default();
    for n in 0..1_000 {
        sessions.told(&[one(&format!("h{n}"), "failed", 1)]);
    }
    let told = sessions.take_failed();
    assert_eq!((told.len(), told[0].harness.as_str()), (UNTOLD_MAX, "h968"));
    assert!(sessions.take_failed().is_empty());
}
