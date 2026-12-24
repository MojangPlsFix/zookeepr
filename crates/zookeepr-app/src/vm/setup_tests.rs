use serde_json::json;
use zookeepr_proto::skill::SkillRow;

use super::*;
use crate::vm::close::{DialogKey, DialogState, Resolution};

/// A status whose rows are `(harness, name, offered)`.
fn status(answered: bool, rows: &[(&str, &str, bool)]) -> SetupStatus {
    let rows: Vec<_> = rows
        .iter()
        .map(|(key, name, offer)| {
            json!({"harness": key, "name": name, "state": "not_installed", "action": "install", "offer": offer})
        })
        .collect();
    serde_json::from_value(json!({"harnesses": rows, "answered": answered})).unwrap()
}

fn env<'a>(id: &str, name: &str, state: EnvState, known: Known<'a>) -> Env<'a> {
    Env {
        id: id.to_owned(),
        name: name.to_owned(),
        state,
        known,
    }
}

const NATIVE: &str = "native";

use EnvState::{Connected, Starting, Stopped};

#[test]
fn the_question_covers_what_is_connected_and_comes_only_before_the_first_answer() {
    let new = status(false, &[("claude", "Claude Code", true)]);
    let settled = status(true, &[("claude", "Claude Code", false)]);
    let question = Some(Offer::Question { hooks: true });
    let asked = |envs: &[Env<'_>]| offer(envs, NATIVE);
    let windows = |known| env(NATIVE, "Windows", Connected, known);
    let ubuntu = |state, known| env("wsl:Ubuntu", "Ubuntu", state, known);

    assert_eq!(asked(&[windows(Known::Status(&new))]), question);
    let both = [windows(Known::Status(&new)), ubuntu(Connected, Known::Status(&new))];
    assert_eq!(asked(&both), question);
    // A stopped or starting distro is not waited for, and what is remembered of one is no offer.
    assert_eq!(
        asked(&[windows(Known::Status(&new)), ubuntu(Stopped, Known::Nothing)]),
        question
    );
    assert_eq!(
        asked(&[windows(Known::Status(&new)), ubuntu(Starting, Known::Nothing)]),
        question
    );
    let none = status(false, &[]);
    assert_eq!(
        asked(&[windows(Known::Status(&none)), ubuntu(Stopped, Known::Status(&new))]),
        None
    );

    // A connected core that has not told yet, and the native one while it starts, may know of an answer.
    assert_eq!(
        asked(&[windows(Known::Status(&new)), ubuntu(Connected, Known::Nothing)]),
        None
    );
    let starting = env(NATIVE, "Windows", Starting, Known::Nothing);
    assert_eq!(asked(&[starting, ubuntu(Connected, Known::Status(&new))]), None);
    // It stays "starting" while its core is of another protocol, which never tells.
    let refusing = env(NATIVE, "Windows", Starting, Known::Failed);
    assert_eq!(asked(&[refusing, ubuntu(Connected, Known::Status(&new))]), question);
    // One that could not tell holds nothing up, the native one neither.
    let new_there = ubuntu(Connected, Known::Status(&new));
    assert_eq!(asked(&[windows(Known::Failed), new_there]), question);
    // A server that says nothing holds nothing up either.
    for state in [Connected, Starting, EnvState::Away] {
        let server = env("ssh:build", "Build box", state, Known::Nothing);
        assert_eq!(asked(&[windows(Known::Status(&new)), server]), question, "{state:?}");
    }
    assert_eq!(asked(&[windows(Known::Failed)]), None);

    // Answered anywhere: no question again, a bar names what is new.
    let later = [windows(Known::Status(&settled)), ubuntu(Connected, Known::Status(&new))];
    let Some(Offer::Bar(text)) = asked(&later) else {
        panic!("{:?}", asked(&later));
    };
    assert!(text.starts_with("Not set up yet: Claude Code in Ubuntu. "), "{text}");
    let only = vec![Offered {
        env: "wsl:Ubuntu".to_owned(),
        harnesses: vec!["claude".to_owned()],
    }];
    assert_eq!(offered(&later), only);
    let alone = status(true, &[("claude", "Claude Code", false), ("pi", "Pi", true)]);
    let Some(Offer::Bar(text)) = asked(&[windows(Known::Status(&alone))]) else {
        panic!("no bar");
    };
    assert!(text.starts_with("Not set up yet: Pi. "), "{text}");
    // Nothing to offer, or a core that knows no offers.
    assert_eq!(asked(&[windows(Known::Status(&settled))]), None);
    assert_eq!(asked(&[windows(Known::SkillOnly)]), None);
    assert_eq!(asked(&[]), None);
}

/// Without hooks an agent does not come back by itself, so the bar does not say so; the environments it offers nothing
/// for do not count.
#[test]
fn the_bar_promises_a_return_only_with_hooks() {
    let off = |status| SetupStatus {
        hooks_off: true,
        ..status
    };
    let settled = status(true, &[("claude", "Claude Code", false)]);
    let (new, new_off) = (
        status(false, &[("pi", "Pi", true)]),
        off(status(false, &[("pi", "Pi", true)])),
    );
    for (offered, promised) in [(&new, true), (&new_off, false)] {
        let envs = [
            env(NATIVE, "Windows", Connected, Known::Status(&settled)),
            env("wsl:Ubuntu", "Ubuntu", Connected, Known::Status(offered)),
        ];
        let Some(Offer::Bar(text)) = offer(&envs, NATIVE) else {
            panic!("no bar");
        };
        assert!(text.contains("zookeepr commands"), "{text}");
        assert_eq!(text.contains("restart"), promised, "{text}");
    }
}

#[test]
fn not_now_to_the_question_is_told_to_every_connected_core() {
    let (new, none) = (status(false, &[("pi", "Pi", true)]), status(false, &[]));
    let envs = [
        env(NATIVE, "Windows", Connected, Known::Status(&none)),
        env("wsl:Ubuntu", "Ubuntu", Connected, Known::Status(&new)),
        env("wsl:Debian", "Debian", Connected, Known::Nothing),
        env("wsl:Old", "Old", Connected, Known::SkillOnly),
        env("wsl:Arch", "Arch", Stopped, Known::Nothing),
        env("wsl:Fedora", "Fedora", Starting, Known::Status(&new)),
    ];
    assert_eq!(declined(&envs, &Plan::All), [NATIVE, "wsl:Ubuntu", "wsl:Debian"]);
    // To the bar, only where it offered something.
    let known = status(true, &[]);
    let envs = [
        env(NATIVE, "Windows", Connected, Known::Status(&known)),
        env("wsl:Ubuntu", "Ubuntu", Connected, Known::Status(&new)),
    ];
    assert_eq!(declined(&envs, &Plan::Offered(offered(&envs))), ["wsl:Ubuntu"]);
}

#[test]
fn the_question_has_three_answers_and_a_stray_enter_decides_nothing() {
    let dialog = question(true);
    assert!(dialog.body.contains("come back after a restart") && dialog.body.contains("zookeepr commands"));
    assert!(!question(false).body.contains("restart"), "no hooks, no promise");
    let answer = |resolution| dialog.action_for(resolution, false);
    assert_eq!(answer(Resolution::Confirmed), Some(Action::Agents(Reply::InstallAll)));
    assert_eq!(answer(Resolution::Alternate), Some(Action::Agents(Reply::Choose)));
    assert_eq!(answer(Resolution::Cancelled), Some(Action::Agents(Reply::NotNow)));
    let mut state = DialogState::of(&dialog);
    assert_eq!(state.handle(DialogKey::Enter), Some(Resolution::Alternate));
    assert_eq!(state.handle(DialogKey::Escape), Some(Resolution::Cancelled));
}

#[test]
fn a_call_writes_the_rows_it_names() {
    let one = SetupCall::Install(Some(vec!["pi".to_owned()]));
    assert!(one.writes("pi") && !one.writes("claude"));
    assert!(SetupCall::Install(None).writes("claude"));
    let remove = SetupCall::Remove("pi".to_owned());
    assert!(remove.writes("pi") && !remove.writes("claude"));
    assert!(!SetupCall::Status.writes("pi") && !SetupCall::Answer { choose: true }.writes("pi"));
}

/// The rows an install left: `(name, outcome, note)`.
fn installed(rows: &[(&str, Option<&str>, Option<&str>)]) -> SetupStatus {
    let rows: Vec<_> = rows
        .iter()
        .map(|(name, outcome, note)| {
            json!({"harness": name, "name": name, "state": "installed", "outcome": outcome, "note": note})
        })
        .collect();
    serde_json::from_value(json!({"harnesses": rows, "answered": true})).unwrap()
}

/// AC-PANEL-51: two environments, one more stopped, one with an older core.
#[test]
fn install_all_says_what_it_did_and_what_it_skipped_and_why() {
    let known = status(true, &[]);
    let envs = [
        env(NATIVE, "Windows", Connected, Known::Status(&known)),
        env("wsl:Ubuntu", "Ubuntu", Connected, Known::Nothing),
        env("wsl:Arch", "Arch", Stopped, Known::Nothing),
        env("wsl:Fedora", "Fedora", Starting, Known::Nothing),
        env("wsl:Old", "Old", Connected, Known::SkillOnly),
    ];
    let (mut run, calls) = Run::start(&envs, &Plan::All);
    let all = SetupCall::Install(None);
    // Nothing goes to a distro that does not run.
    assert_eq!(
        calls,
        [(NATIVE.to_owned(), all.clone()), ("wsl:Ubuntu".to_owned(), all.clone())]
    );
    assert!(!run.ended());
    let windows = installed(&[("Claude Code", Some("done"), None), ("Pi", None, None)]);
    // Another request's answer is not this run's.
    assert!(!run.answered(NATIVE, &SetupCall::Status, Ok(&windows)));
    assert!(run.answered(NATIVE, &all, Ok(&windows)));
    assert!(!run.answered(NATIVE, &all, Ok(&windows)));
    assert!(!run.ended() && !run.has_failed());
    let ubuntu = installed(&[
        ("Codex", Some("failed"), Some("config.toml is read-only")),
        ("omp", Some("modified"), Some("Your edited skill stays as it is.")),
    ]);
    assert!(run.answered("wsl:Ubuntu", &all, Ok(&ubuntu)));
    assert!(run.ended() && run.has_failed() && !run.all_done());
    assert_eq!(
        run.summary(),
        "Set up Claude Code in Windows. Skipped: omp in Ubuntu (you edited its skill), Arch (stopped), Fedora (still \
         starting), Old (older core, restart it first). Failed: Codex in Ubuntu (config.toml is read-only)."
    );
}

/// AC-PANEL-51: the line follows the rail, not which environment answers first.
#[test]
fn a_summary_keeps_the_order_of_the_environments() {
    let known = status(true, &[]);
    let envs = [
        env(NATIVE, "Windows", Connected, Known::Status(&known)),
        env("wsl:Ubuntu", "Ubuntu", Connected, Known::Status(&known)),
    ];
    let (mut run, calls) = Run::start(&envs, &Plan::All);
    let done = installed(&[("Codex", Some("done"), None), ("Pi", Some("done"), None)]);
    let claude = installed(&[("Claude Code", Some("done"), None)]);
    assert!(run.answered("wsl:Ubuntu", &calls[1].1, Ok(&done)));
    assert!(run.answered(NATIVE, &calls[0].1, Ok(&claude)));
    assert_eq!(
        run.summary(),
        "Set up Claude Code in Windows, Codex in Ubuntu, Pi in Ubuntu."
    );
}

#[test]
fn a_summary_counts_many_and_names_few() {
    let known = status(true, &[]);
    let one = [env(NATIVE, "Linux", Connected, Known::Status(&known))];
    let summary = |result: Result<&SetupStatus, &str>| {
        let (mut run, calls) = Run::start(&one, &Plan::All);
        assert!(run.answered(NATIVE, &calls[0].1, result));
        let summary = run.summary();
        let asks = ["Skipped", "Failed"].iter().any(|word| summary.contains(word));
        assert_eq!(run.all_done(), !asks, "{summary}");
        summary
    };
    let done = |names: &[&str]| -> SetupStatus {
        let rows: Vec<_> = names.iter().map(|name| (*name, Some("done"), None)).collect();
        installed(&rows)
    };
    assert_eq!(summary(Ok(&done(&["Codex", "omp", "Pi"]))), "Set up Codex, omp, Pi.");
    assert_eq!(
        summary(Ok(&done(&["Claude Code", "Codex", "omp", "Pi"]))),
        "Set up 4 agents."
    );
    assert_eq!(
        summary(Ok(&installed(&[("Pi", None, None)]))),
        "Nothing left to set up."
    );
    assert_eq!(summary(Ok(&installed(&[]))), "No agents found.");
    assert_eq!(
        summary(Err("the connection ended")),
        "Failed: Linux (the connection ended)."
    );
    let kept = installed(&[("Pi", Some("modified"), None)]);
    assert_eq!(
        summary(Ok(&kept)),
        "Nothing left to set up. Skipped: Pi (you edited its skill)."
    );
}

#[test]
fn a_bars_install_takes_what_it_named_and_mentions_nothing_else() {
    let (known, new) = (status(true, &[]), status(false, &[("pi", "Pi", true)]));
    let envs = [
        env(NATIVE, "Windows", Connected, Known::Status(&known)),
        env("wsl:Ubuntu", "Ubuntu", Connected, Known::Status(&new)),
        env("wsl:Arch", "Arch", Stopped, Known::Nothing),
    ];
    let (mut run, calls) = Run::start(&envs, &Plan::Offered(offered(&envs)));
    let only = SetupCall::Install(Some(vec!["pi".to_owned()]));
    assert_eq!(calls, [("wsl:Ubuntu".to_owned(), only.clone())]);
    run.answered("wsl:Ubuntu", &only, Ok(&installed(&[("Pi", Some("done"), None)])));
    assert_eq!(run.summary(), "Set up Pi in Ubuntu.");
}

#[test]
fn an_older_cores_skills_take_the_same_form() {
    let of = |target, state| SkillRow {
        target,
        path: "/h/SKILL.md".to_owned(),
        state,
    };
    let told = |state| {
        let status = skill_rows(&SkillStatus {
            targets: vec![of(SkillTarget::Claude, state), of(SkillTarget::Unknown, state)],
        });
        assert_eq!(status.harnesses.len(), 1);
        assert!(status.offered().is_empty() && status.answered);
        (status.harnesses[0].state, status.harnesses[0].action)
    };
    use SetupAction::{Install, Remove, Update};
    assert_eq!(
        told(SkillState::NotInstalled),
        (SetupState::NotInstalled, Some(Install))
    );
    assert_eq!(told(SkillState::Installed), (SetupState::Installed, Some(Remove)));
    assert_eq!(
        told(SkillState::UpdateAvailable),
        (SetupState::UpdateAvailable, Some(Update))
    );
    assert_eq!(told(SkillState::Modified), (SetupState::Modified, None));
    assert_eq!(told(SkillState::Unknown), (SetupState::Unknown, None));
    let agents = skill_rows(&SkillStatus {
        targets: vec![of(SkillTarget::Agents, SkillState::Installed)],
    });
    assert_eq!(skill_target(&agents.harnesses[0].harness), Some(SkillTarget::Agents));
    assert_eq!(skill_target("claude"), Some(SkillTarget::Claude));
    assert_eq!(skill_target("codex"), None);
}

/// AC-COPY: the words are `docs/ui/ui-spec.toml`'s.
#[test]
fn copy_matches_the_ui_spec() {
    let spec: toml::Table = include_str!("../../../../docs/ui/ui-spec.toml").parse().unwrap();
    let copy = |key: &str| {
        spec["copy"][key]
            .as_str()
            .unwrap_or_else(|| panic!("copy.{key}"))
            .to_owned()
    };
    for (key, text) in [
        ("setup_title", TITLE),
        ("setup_body", BODY),
        ("setup_body_no_hooks", BODY_NO_HOOKS),
        ("setup_running", RUNNING),
    ] {
        assert_eq!(copy(key), text, "{key}");
    }
    for (key, hooks_off) in [("setup_bar", false), ("setup_bar_no_hooks", true)] {
        let pi = SetupStatus {
            hooks_off,
            ..status(true, &[("pi", "Pi", true)])
        };
        let bar = offer(&[env(NATIVE, "Linux", Connected, Known::Status(&pi))], NATIVE);
        assert_eq!(bar, Some(Offer::Bar(copy(key).replace("{agents}", "Pi"))));
    }
    assert_eq!(
        spec["motion"]["setup_summary_ms"].as_integer(),
        i64::try_from(SUMMARY_MS).ok()
    );
    let answers: Vec<&str> = spec["copy"]["setup_answers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str())
        .collect();
    assert_eq!(Reply::ALL.map(Reply::label).as_slice(), answers);
}
