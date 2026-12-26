//! Tests of what `Quit zookeepr` asks (AC-MODAL-40, AC-SSH-56).

use serde_json::{Value, json};

use super::*;
use crate::vm::close::{Button, DialogState, Resolution, Subject};

/// A running tab: `kind`, its harness, the sessions the core knows and what the agent does.
fn tab(kind: &str, harness: Value, sessions: u32, state: &str) -> TerminalInfo {
    serde_json::from_value(json!({
        "id": "t_00000001", "title": "title", "env": "native", "cwd": "/w", "kind": kind, "harness": harness,
        "running": true, "persistence": "durable", "sessions": sessions,
        "status": {"word": state, "state": state},
    }))
    .expect("a terminal")
}

fn agent(state: &str) -> TerminalInfo {
    tab("command", json!("claude"), 1, state)
}

fn shell() -> TerminalInfo {
    TerminalInfo {
        status: None,
        ..tab("shell", Value::Null, 0, "idle")
    }
}

/// A shell with `program` in front.
fn runs(program: &str) -> TerminalInfo {
    TerminalInfo {
        foreground: Some(program.into()),
        ..shell()
    }
}

fn env(terminals: &[TerminalInfo], resumes: bool) -> Env<'_> {
    Env {
        terminals: Some(terminals),
        resumes,
    }
}

fn stake(terminals: &[TerminalInfo], resumes: bool) -> Stake {
    Stake::of([env(terminals, resumes)], false)
}

fn body(terminals: &[TerminalInfo]) -> String {
    dialog(&stake(terminals, true)).body
}

/// Every connected environment of this computer that can be asked is waited for, and none that cannot.
#[test]
fn it_waits_for_the_environments_that_read_what_runs() {
    use crate::vm::rail::{EnvIcon, EnvState, Tooltip};
    let env = |id: &str, state| EnvButton {
        look: Default::default(),
        id: id.into(),
        name: id.into(),
        icon: EnvIcon::Linux,
        state,
        selected: false,
        blocked: 0,
        done: 0,
        tooltip: Tooltip {
            title: id.into(),
            note: None,
        },
    };
    let envs = [
        env("native", EnvState::Connected),
        env("wsl:Ubuntu", EnvState::Connected),
        env("wsl:Arch", EnvState::Stopped),
        env("wsl:Debian", EnvState::Connected),
        env("ssh:build", EnvState::Connected),
    ];
    let mut asked = Vec::new();
    let mut reads = Reads::start(&envs, |id| {
        asked.push(id.to_owned());
        id != "wsl:Debian"
    });
    assert_eq!(asked, ["native", "wsl:Ubuntu", "wsl:Debian"]);
    reads.done("wsl:Ubuntu");
    assert!(!reads.is_done());
    reads.done("native");
    assert!(reads.is_done());
    assert!(Reads::start(&envs, |_| false).is_done());
}

/// AC-MODAL-40: what comes back as it was is no reason to ask.
#[test]
fn idle_agents_and_shells_at_their_prompt_are_no_reason_to_ask() {
    let typed = tab("shell", json!("claude"), 1, "done");
    let unsent = tab("command", json!("codex"), 0, "idle");
    let resumable = TerminalInfo {
        resumable: true,
        ..runs("nvim")
    };
    let ended = TerminalInfo {
        running: false,
        ..agent("working")
    };
    let empty = runs("");
    let all = [
        agent("idle"),
        agent("done"),
        typed,
        unsent,
        shell(),
        resumable,
        ended,
        empty,
    ];
    assert!(stake(&all, true).is_nothing());
    assert!(stake(&[], true).is_nothing() && Stake::of([], false).is_nothing());
    // A shell loses nothing, whoever starts it again.
    assert!(stake(&[shell()], false).is_nothing());
    for lost in [agent("working"), agent("blocked"), runs("npm")] {
        assert!(!stake(&[lost], true).is_nothing());
    }
    assert!(!stake(&[agent("idle")], false).is_nothing());
}

#[test]
fn the_question_names_what_is_lost() {
    assert_eq!(
        body(&[agent("working")]),
        "1 agent stops in the middle of its work. It comes back with its conversation."
    );
    assert_eq!(
        body(&[agent("working"), agent("blocked"), agent("idle"), shell()]),
        "2 agents stop in the middle of their work. They come back with their conversation. Everything else comes back at \
         the next start."
    );
    assert_eq!(
        body(&[runs("npm")]),
        "1 program (npm) ends and does not come back by itself."
    );
    let command = TerminalInfo {
        title: "cargo watch".into(),
        ..tab("command", Value::Null, 0, "idle")
    };
    assert_eq!(
        body(&[
            runs("npm"),
            command,
            tab("shell", json!("claude"), 0, "working"),
            shell()
        ]),
        "1 agent and 2 programs (npm, cargo watch) end and do not come back by themselves. Everything else comes back at \
         the next start."
    );
    let three = ["a", "b", "c"].map(runs);
    assert!(body(&three).starts_with("3 programs (a, b, c) end "));
    let four = ["a", "b", "c", "d"].map(runs);
    assert_eq!(body(&four), "4 programs end and do not come back by themselves.");
    // What a program calls itself is cleaned and cut; without a name left it is only counted.
    let long = body(&[runs("a\u{202e}bcdefghijklmnopqrstuvwxyz")]);
    assert_eq!(
        long,
        "1 program (abcdefghijklmnopqrstuvw…) ends and does not come back by itself."
    );
    assert_eq!(
        body(&[runs("\u{202e}")]),
        "1 program ends and does not come back by itself."
    );
}

/// An older core, `[resume] enabled = false`, and a session the core was not told of bring no agent back.
#[test]
fn it_promises_only_what_comes_back() {
    let gone = "1 agent ends and does not come back by itself.";
    assert_eq!(dialog(&stake(&[agent("working"), shell()], false)).body, gone);
    assert_eq!(body(&[tab("shell", json!("claude"), 0, "idle")]), gone);
    // A command that reports itself as one is an agent to the user, but comes back as a shell.
    let mut reports = tab("command", Value::Null, 0, "working");
    reports.status.as_mut().expect("a status").status.harness = Some("claude".into());
    assert_eq!(body(&[reports]), gone);
    // One environment that brings nothing back takes the promise about the rest.
    let (idle, front, prompt) = ([agent("idle")], [runs("npm")], [shell()]);
    let said = |envs: &[Env<'_>]| dialog(&Stake::of(envs.iter().copied(), false)).body;
    let npm = "1 program (npm) ends and does not come back by itself.";
    assert_eq!(said(&[env(&idle, true), env(&front, true), env(&prompt, false)]), npm);
    assert!(said(&[env(&idle, true), env(&front, true)]).ends_with(" Everything else comes back at the next start."));
}

#[test]
fn what_is_not_known_is_asked_about() {
    let unlisted = Env {
        terminals: None,
        resumes: true,
    };
    for unknown in [
        Stake::of([unlisted, env(&[agent("working")], true)], false),
        // The only core is still being connected.
        Stake::of([], true),
        Stake::of([env(&[], true)], true),
    ] {
        assert_eq!(dialog(&unknown).body, UNKNOWN);
        assert!(!unknown.is_nothing());
    }
    // Beside others that are connected it is left out, as the stop leaves it out.
    assert!(Stake::of([env(&[shell()], true)], true).is_nothing());
    // The last program ended while the dialog was open.
    assert_eq!(body(&[shell()]), NOTHING);
}

/// AC-SSH-56: a server is no reason to ask, and the question says that it goes on.
#[test]
fn servers_go_on() {
    assert!(Stake::of([], false).beside(true).is_nothing());
    let said = |servers| dialog(&stake(&[runs("npm")], true).beside(servers)).body;
    assert_eq!(
        said(true),
        "1 program (npm) ends and does not come back by itself. What runs on your servers goes on."
    );
    assert!(!said(false).contains("server"));
}

#[test]
fn it_offers_to_keep_everything_running_and_starts_on_cancel() {
    let dialog = dialog(&stake(&[runs("npm")], true));
    assert_eq!(DialogState::of(&dialog).focus(), Button::Cancel);
    assert_eq!(dialog.action_for(Resolution::Cancelled, false), None);
    assert_eq!(dialog.action_for(Resolution::Alternate, false), Some(Action::Leave));
    assert_eq!(dialog.action_for(Resolution::Confirmed, false), Some(Action::Quit));
    assert_eq!(dialog.subject(), Subject::App);
}

/// AC-SSH-56.
#[test]
fn what_did_not_stop_is_named_and_quit_is_a_key_away() {
    use StopResult::{Failed, Unconfirmed};
    let said = |failed: &[(&str, StopResult)]| {
        let named = failed.iter().map(|(name, answer)| ((*name).to_owned(), answer.clone()));
        unstopped(&named.collect::<Vec<_>>()).body
    };
    assert_eq!(
        said(&[("Ubuntu", Unconfirmed)]),
        "Ubuntu did not confirm the stop. What runs there may go on."
    );
    assert_eq!(
        said(&[("a", Unconfirmed), ("b", Unconfirmed), ("c", Unconfirmed)]),
        "a, b and c did not confirm the stop. What runs there may go on."
    );
    assert_eq!(
        said(&[
            ("late", Unconfirmed),
            ("Windows", Failed("busy.".into())),
            ("Arch", Failed("gone".into()))
        ]),
        "Could not stop Windows: busy; Arch: gone. late did not confirm the stop. What runs there may go on."
    );
    let dialog = unstopped(&[("late".to_owned(), Unconfirmed)]);
    assert_eq!(DialogState::of(&dialog).focus(), Button::Confirm);
    assert_eq!(dialog.action_for(Resolution::Confirmed, false), Some(Action::Leave));
    assert_eq!(dialog.action_for(Resolution::Cancelled, false), Some(Action::StayOpen));
    assert_eq!(dialog.subject(), Subject::App);
}

#[test]
fn copy_matches_the_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    let copy = spec["copy"].as_table().expect("[copy]");
    for (key, ours) in [
        ("confirm_title_quit", TITLE),
        ("confirm_action_quit", QUIT),
        ("confirm_action_quit_keep", KEEP),
        ("confirm_action_stay", STAY),
        ("confirm_quit_names", NAMES),
        ("confirm_quit_rest", REST),
        ("confirm_quit_servers", SERVERS),
        ("confirm_quit_unknown", UNKNOWN),
        ("confirm_quit_nothing", NOTHING),
        ("confirm_unstopped_failed", FAILED),
        ("confirm_unstopped_unconfirmed", UNCONFIRMED),
    ] {
        assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
    }
    for (key, ours) in [
        ("confirm_quit_interrupted", INTERRUPTED),
        ("confirm_quit_agents", AGENTS),
        ("confirm_quit_programs", PROGRAMS),
        ("confirm_quit_ends", ENDS),
    ] {
        let theirs = copy[key].as_array().expect("a list").iter();
        assert_eq!(
            theirs.filter_map(toml::Value::as_str).collect::<Vec<_>>(),
            ours,
            "copy.{key}"
        );
    }
    for (key, ours) in [("quit_names", NAMED), ("quit_name_max_chars", NAME_MAX_CHARS)] {
        assert_eq!(
            spec["limits"][key].as_integer(),
            i64::try_from(ours).ok(),
            "limits.{key}"
        );
    }
}
