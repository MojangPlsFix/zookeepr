use serde_json::json;

use super::*;
use crate::agent::harness::{ALL, Setup};
use crate::resume::returns::Back;

const H: Harness = Harness::Claude;

fn v(text: &str) -> Option<Release> {
    version::find(text)
}

#[test]
fn a_version_is_newer_only_when_both_are_known_and_it_comes_after() {
    for (installed, latest, want) in [
        ("2.1.355", "2.1.355", VersionState::Current),
        ("2.1.354", "2.1.355", VersionState::Newer),
        ("2.1.355", "2.1.352", VersionState::Current),
        // A pre-release: its own release is newer, the release before it is not.
        ("0.180.0-alpha.3", "0.180.0", VersionState::Newer),
        ("0.180.0-alpha.3", "0.179.0", VersionState::Current),
        ("garbage", "2.1.355", VersionState::Unknown),
        ("2.1.355", "", VersionState::Unknown),
    ] {
        assert_eq!(
            state(v(installed).as_ref(), v(latest).as_ref()),
            want,
            "{installed} {latest}"
        );
    }
}

#[test]
fn publishers_answer_with_text_or_a_json_field() {
    let read = |field, body: &str| answer(&Published { url: "u", field }, body.as_bytes()).map(|v| v.to_string());
    assert_eq!(read(None, "2.1.356\n").as_deref(), Some("2.1.356"));
    assert_eq!(read(None, "<html>\n9.9.9"), None, "only the first line");
    let tags = r#"{"canary":"19.4.11-canary.1","latest":"19.8.10"}"#;
    assert_eq!(read(Some("latest"), tags).as_deref(), Some("19.8.10"));
    assert_eq!(read(Some("canary"), tags).as_deref(), Some("19.4.11-canary.1"));
    assert_eq!(
        read(Some("tag_name"), r#"{"tag_name":"rust-v0.179.0"}"#).as_deref(),
        Some("0.179.0")
    );
    for body in ["", "{}", r#"{"latest":7}"#, r#"["latest"]"#, "2.1.356"] {
        assert_eq!(read(Some("latest"), body), None, "{body}");
    }
    assert_eq!(answer(&Published { url: "u", field: None }, b"\xff1.2.3"), None);
}

/// The version comes from where each harness's own updater takes it (`docs/research/agents.md` §Updates).
#[test]
fn the_source_follows_the_install_and_its_channel() {
    let npm = "/home/u/.npm-global/lib/node_modules/@x/y/cli.js";
    let source = |harness: Harness, file, installed: &str, settings| {
        let version = v(installed);
        let setup = Setup {
            file,
            version: version.as_ref(),
            settings,
        };
        let published = (harness.spec().updates.unwrap().source)(&setup);
        (published.url, published.field)
    };
    let stable = Some(r#"{"autoUpdatesChannel":"stable"}"#);
    let release = "https://downloads.claude.ai/claude-code-releases/";
    let native = "/home/u/.local/share/claude/versions/2.1.355";
    assert_eq!(source(H, native, "", None), (format!("{release}latest").as_str(), None));
    assert_eq!(
        source(H, native, "", Some("{broken")),
        (format!("{release}latest").as_str(), None)
    );
    assert_eq!(
        source(H, native, "", stable),
        (format!("{release}stable").as_str(), None)
    );
    assert_eq!(source(H, npm, "", None).1, Some("latest"));
    assert_eq!(source(H, npm, "", stable).1, Some("stable"));
    assert!(
        source(Harness::Codex, "/home/u/.codex/packages/standalone/x/codex", "", None)
            .0
            .contains("openai.com")
    );
    let windows = r"C:\Users\u\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js";
    for file in [npm, windows] {
        assert!(
            source(Harness::Codex, file, "", None).0.contains("registry.npmjs.org"),
            "{file}"
        );
    }
    assert_eq!(source(Harness::Omp, npm, "19.8.10", None).1, Some("latest"));
    assert_eq!(source(Harness::Omp, npm, "19.4.11-canary.1", None).1, Some("canary"));
    // OpenCode's version decides, not the install: 1 is never told of a 2, whose package is another.
    let one = ("https://registry.npmjs.org/opencode-ai/latest", Some("version"));
    let two = ("https://opencode.ai/update/api/latest/cli/npm", Some("version"));
    for (installed, want) in [("1.19.6", one), ("", one), ("2.0.0", two), ("3.1.0", two)] {
        assert_eq!(source(Harness::OpenCode, npm, installed, None), want, "{installed}");
    }
    for harness in ALL {
        assert!(
            source(harness, npm, "1.0.0", None).0.starts_with("https://"),
            "{harness:?}"
        );
    }
}

#[test]
fn a_version_without_status_reports_is_too_old() {
    let old = "Claude Code 2.1.294 is too old to report its status to zookeepr (2.1.295 or newer does)";
    assert_eq!(too_old(H, v("2.1.294").as_ref()).as_deref(), Some(old));
    for fine in ["2.1.295", "2.1.295-beta.1", "3.0.0", "unreadable"] {
        assert_eq!(too_old(H, v(fine).as_ref()), None, "{fine}");
    }
    // OpenCode 1 and 2 each began with a version of their own.
    for (installed, needed) in [("1.14.9", "1.15.0"), ("2.0.32", "2.1.0")] {
        let warning = too_old(Harness::OpenCode, v(installed).as_ref()).expect(installed);
        assert!(warning.contains(&format!("({needed} or newer does)")), "{warning}");
    }
    for fine in ["1.15.0", "1.19.6", "2.1.0"] {
        assert_eq!(too_old(Harness::OpenCode, v(fine).as_ref()), None, "{fine}");
    }
}

fn info(id: &str, harness: Option<&str>, foreground: Option<&str>, running: bool) -> TerminalInfo {
    serde_json::from_value(json!({
        "id": id, "title": format!("tab {id}"), "env": "native", "cwd": "/w", "kind": "shell", "running": running,
        "harness": harness, "foreground": foreground, "persistence": "durable"
    }))
    .unwrap()
}

#[test]
fn typed_agents_count_as_running() {
    let terminals = [
        info("t_00000001", Some("claude"), None, true),
        info("t_00000002", Some("claude"), None, false),
        info("t_00000003", None, Some("Claude.EXE"), true),
        info("t_00000004", None, Some("node"), true),
        info("t_00000005", None, None, true),
        info("t_00000006", Some("codex"), Some("codex"), true),
        info("t_00000007", None, Some("claude-helper"), true),
    ];
    // Its hook named a session in both; only in the first one something still runs.
    let reported = |id: &TerminalId| matches!(id.as_str(), "t_00000004" | "t_00000005");
    let describe = |info: &TerminalInfo| sessions::session(info, Some(Back::Session));
    let found = running(H, &terminals, &reported, &describe);
    let ids: Vec<&str> = found.iter().map(|at| at.terminal.as_str()).collect();
    assert_eq!(ids, ["t_00000001", "t_00000003", "t_00000004"]);
    assert_eq!(found[0].title, "tab t_00000001");
    let refused = still_running(H, &found[..2]);
    assert_eq!(refused.code, ErrorCode::Busy);
    assert_eq!(refused.message, "Claude Code runs in t_00000001, t_00000003");
}

#[test]
fn only_a_changed_version_is_an_update() {
    let run = |end, before: &str, after: &str, latest: &str| {
        let (before, after, latest) = (v(before), v(after), v(latest));
        let (outcome, error) = outcome(H, end, (before.as_ref(), after.as_ref()), latest.as_ref(), 10);
        (outcome, error.map(|err| (err.code, err.message)))
    };
    let ok = End::Exited(Some(0));
    for end in [ok, End::Exited(Some(1)), End::TimedOut] {
        assert_eq!(
            run(end, "2.0.0", "2.0.1", "2.0.1"),
            (UpdateOutcome::Updated, None),
            "{end:?}"
        );
    }
    assert_eq!(run(ok, "", "2.0.1", "").0, UpdateOutcome::Updated, "readable again");
    assert_eq!(run(ok, "2.0.1", "2.0.1", "2.0.1"), (UpdateOutcome::Current, None));
    assert_eq!(
        run(ok, "2.0.1", "2.0.1", ""),
        (UpdateOutcome::Current, None),
        "nothing newer is known"
    );

    for (end, after, code, says) in [
        (
            ok,
            "2.0.0",
            ErrorCode::UpdateFailed,
            "still 2.0.0, and 2.0.1 is published",
        ),
        (ok, "", ErrorCode::UpdateFailed, "no longer says its version"),
        (
            End::Exited(Some(7)),
            "2.0.0",
            ErrorCode::UpdateFailed,
            "exit code 7; Claude Code is still 2.0.0",
        ),
        (End::Exited(None), "", ErrorCode::UpdateFailed, "ended with a signal"),
        (End::TimedOut, "2.0.0", ErrorCode::Timeout, "within 10 min"),
        (End::Broken, "2.0.0", ErrorCode::SpawnFailed, "could not be run"),
        (End::Stopped, "2.0.0", ErrorCode::Unavailable, "shut down"),
    ] {
        let (outcome, error) = run(end, "2.0.0", after, "2.0.1");
        let (got, message) = error.expect(says);
        assert_eq!((outcome, got), (UpdateOutcome::Failed, code), "{message}");
        assert!(message.contains(says), "{message}");
    }
}

#[test]
fn only_what_was_asked_for_is_updated() {
    let ask = |harnesses: &[&str], all| {
        let harnesses = harnesses.iter().map(|key| (*key).to_owned()).collect();
        wanted(&UpdateParams { harnesses, all }).map_err(|err| err.code)
    };
    assert_eq!(ask(&["pi", "claude", "pi"], false), Ok(vec![Harness::Pi, H]));
    assert_eq!(ask(&[], true), Ok(ALL.to_vec()));
    for (harnesses, all) in [(&[][..], false), (&["pi"], true), (&["bash"], false)] {
        assert_eq!(ask(harnesses, all), Err(ErrorCode::BadRequest), "{harnesses:?} {all}");
    }
}

#[test]
fn a_current_harness_is_run_only_by_name_and_a_managed_one_never() {
    use VersionState::{Current, Newer, Unknown};
    for (state, managed, all, want) in [
        (Current, false, true, Step::Current),
        (Current, false, false, Step::Run),
        (Current, true, false, Step::Current),
        (Newer, false, true, Step::Run),
        (Unknown, false, true, Step::Run),
        (Newer, true, false, Step::Manual),
        (Unknown, true, true, Step::Manual),
    ] {
        assert_eq!(step(state, managed, all), want, "{state:?} managed {managed} all {all}");
    }
}
