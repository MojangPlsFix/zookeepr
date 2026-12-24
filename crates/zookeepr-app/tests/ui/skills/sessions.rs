//! A harness with open sessions on the Agents page (AC-PANEL-57): what its row says, offers and asks for, over the
//! [`host`] whose fake daemons answer with given rows and rounds.

use serde_json::{Value, json};
use zookeepr_app::vm::harness_versions::Progress;
use zookeepr_proto::setup::SetupState;

use super::host::{Opened, States, WINDOW, open_scene};
use crate::harness::case;

const SCENE: &str = "s-agent-sessions";

fn states() -> States {
    ["claude", "codex", "omp"]
        .map(|key| ("native".to_owned(), key.to_owned(), SetupState::Installed))
        .to_vec()
}

fn row(harness: &str, versions: [&str; 2], running: Value) -> Value {
    json!({"harness": harness, "name": harness, "installed": versions[0], "latest": versions[1], "state": "newer",
           "updatable": true, "running": running})
}

fn at(terminal: &str, title: &str, change: Value) -> Value {
    let mut at = json!({"terminal": terminal, "title": title, "returns": true});
    at.as_object_mut()
        .expect("a row")
        .extend(change.as_object().expect("a change").clone());
    at
}

/// The page over Claude Code with two idle sessions and a tab nobody has written to, Codex with a working one, and omp with
/// one that would not come back.
fn opened(size: (f32, f32)) -> Opened {
    let mut t = open_scene(SCENE, states(), size);
    t.open_page();
    let rows = json!([
        row(
            "claude",
            ["2.1.356", "2.1.360"],
            json!([
                at("t_1", "fix login", json!({})),
                at("t_2", "api", json!({})),
                at("t_5", "main", json!({"returns": false, "empty": true}))
            ])
        ),
        row(
            "codex",
            ["0.178.0", "0.179.0"],
            json!([at("t_3", "docs", json!({"busy": true, "in_shell": true}))])
        ),
        row(
            "omp",
            ["19.4.1", "19.8.10"],
            json!([{"terminal": "t_4", "title": "notes"}])
        ),
    ]);
    let rows = serde_json::from_value(json!({"harnesses": rows, "check": true})).expect("rows");
    t.versions("native", |versions| {
        versions.answered(Ok(rows));
    });
    t
}

/// The core tells this round of `harness`.
fn tell(t: &mut Opened, harness: &str, round: Value) {
    let mut one = json!({"harness": harness, "name": harness, "from": "2.1.356", "to": "2.1.360"});
    one.as_object_mut()
        .expect("a round")
        .extend(round.as_object().expect("a change").clone());
    let told = serde_json::from_value(json!([one]))
        .map(|told: Vec<_>| told)
        .expect("rounds");
    t.versions("native", |versions| {
        versions.sessions_told(&told);
    });
}

fn update(key: &str) -> String {
    format!("skills.row.update:native:{key}")
}

#[test]
fn ac_panel_57_a_row_says_what_becomes_of_its_open_sessions() {
    case(
        "ac_panel_57_a_row_says_what_becomes_of_its_open_sessions",
        Some("AC-PANEL-57"),
        SCENE,
        "interact, layout",
        || {
            for size in [WINDOW, (420.0, 640.0)] {
                let mut t = opened(size);
                let shot = t.driver.capture();
                assert_eq!(
                    ["claude", "codex", "omp"].map(|key| shot.has_id(&update(key))),
                    [true, true, false]
                );
                assert!(!shot.has_id("skills.update_all"), "it would end sessions nobody named");
                for id in [update("claude"), update("codex")] {
                    shot.assert_inside(&id, "skills.page");
                }
                let dump = t.driver.text_dump();
                for says in [
                    "Update and resume",
                    "3 open sessions end and come back in their tabs. Unsent text and earlier output are lost. “main” \
                     starts empty.",
                    "“notes” has no session to come back to. Send it a message or close it, then update.",
                ] {
                    assert!(dump.has(says), "{says}: {dump:?}");
                }
            }
        },
    );
}

#[test]
fn ac_panel_57_the_update_waits_can_be_cancelled_and_tells_its_end() {
    case(
        "ac_panel_57_the_update_waits_can_be_cancelled_and_tells_its_end",
        Some("AC-PANEL-57"),
        SCENE,
        "interact",
        || {
            let mut t = opened(WINDOW);
            let asked = |t: &mut Opened| t.read(|host, _| host.sessions.clone());
            let one = |update| ("native".to_owned(), "codex".to_owned(), update);
            t.driver.click(&update("codex"));
            assert_eq!(asked(&mut t), [one(true)]);
            tell(
                &mut t,
                "codex",
                json!({"phase": "waiting", "waiting_for": [at("t_3", "docs", json!({"busy": true}))]}),
            );
            let dump = t.driver.text_dump();
            assert!(dump.has("Starts once “docs” is done. Waits 10 minutes at most.") && dump.has("Cancel"));
            t.driver.keys("enter");
            assert_eq!(asked(&mut t), [one(true), one(false)], "the focus is on it still");
            t.versions("native", |versions| {
                versions.sessions_told(&[]);
            });
            let whole = "1 open session ends and comes back in its tab. Unsent text and earlier output are lost. Anything \
                         else in the tab ends too. Waits while “docs” is busy.";
            assert!(t.driver.text_dump().has(whole));

            tell(&mut t, "claude", json!({"phase": "updating", "sessions": 3}));
            let dump = t.driver.text_dump();
            assert!(
                dump.has("Updating…")
                    && dump.has("Its sessions come back when this ends. The updater is stopped after 10 minutes.")
            );
            t.driver.click(&update("claude"));
            assert_eq!(asked(&mut t).len(), 2, "it runs");
            let error = json!({"code": "timeout", "message": "the updater of Claude Code did not end within 10 min"});
            tell(&mut t, "claude", json!({"phase": "failed", "error": error}));
            assert!(
                t.driver
                    .text_dump()
                    .has("Not updated: The updater of Claude Code did not end within 10 min.")
            );
            let page = t.page().expect("the page");
            let shown = page.sections()[0].shown("claude").expect("a row");
            assert_eq!((shown.sessions, shown.progress), (3, None::<Progress>), "another try");
        },
    );
}

#[test]
fn ac_panel_57_golden_s_agent_sessions() {
    case(
        "ac_panel_57_golden_s_agent_sessions",
        Some("AC-PANEL-57"),
        SCENE,
        "golden",
        || {
            opened(WINDOW).driver.capture().golden();
        },
    );
}
