use SetupAction::{Install, Remove, Update};
use serde_json::json;

use super::*;

/// The harness with a skill root of its own, and three that share theirs: whichever the table has.
fn alone() -> Harness {
    reader(SkillTarget::Claude, 0)
}
fn one() -> Harness {
    reader(SkillTarget::Agents, 0)
}
fn two() -> Harness {
    reader(SkillTarget::Agents, 1)
}
fn three() -> Harness {
    reader(SkillTarget::Agents, 2)
}
fn reader(skill: SkillTarget, n: usize) -> Harness {
    let mut readers = harness::supported().filter(|harness| harness.spec().skill == skill);
    readers.nth(n).expect("a harness that reads it")
}

fn facts(harness: Harness, hook: HookPart, skill: SkillState) -> Facts {
    Facts {
        harness,
        hook,
        skill,
        kept: false,
        paths: vec!["/f".to_owned()],
    }
}

/// A record in which the user set up (`true`) or removed (`false`) each of `chosen`.
fn record(chosen: &[(Harness, bool)]) -> Record {
    let mut record = Record::default();
    for (harness, on) in chosen {
        record.harnesses.insert(harness.key().to_owned(), *on);
    }
    record
}

fn broken(ours: bool) -> HookPart {
    HookPart::Failed {
        why: "settings.json is not a JSON object".to_owned(),
        ours,
    }
}

/// The status, action and note of the first of `all`.
#[track_caller]
fn first(record: &Record, all: &[Facts]) -> (SetupState, Option<SetupAction>, Option<String>) {
    let row = rows(record, all, &[]).remove(0);
    (row.state, row.action, row.note)
}

#[test]
fn both_parts_make_one_status_and_one_action() {
    use HookPart::{Current, Missing, Off, Outdated};
    use SetupState::{Failed, Installed, Modified, NotInstalled, UpdateAvailable};
    use SkillState as Skill;
    let none = record(&[]);
    for (hook, skill, state, action, note) in [
        (Missing, Skill::NotInstalled, NotInstalled, Some(Install), None),
        (Current, Skill::Installed, Installed, Some(Remove), None),
        // An earlier build's hook without the skill (alpha 2), and the skill without the hook.
        (
            Current,
            Skill::NotInstalled,
            UpdateAvailable,
            Some(Update),
            Some(MISSING_SKILL),
        ),
        (
            Outdated,
            Skill::NotInstalled,
            UpdateAvailable,
            Some(Update),
            Some(MISSING_SKILL),
        ),
        (
            Missing,
            Skill::Installed,
            UpdateAvailable,
            Some(Update),
            Some(MISSING_HOOK),
        ),
        (Outdated, Skill::Installed, UpdateAvailable, Some(Update), None),
        (Current, Skill::UpdateAvailable, UpdateAvailable, Some(Update), None),
        // The user's own file: the hook can still come, be updated and go.
        (Missing, Skill::Modified, Modified, Some(Install), Some(EDITED)),
        (Outdated, Skill::Modified, Modified, Some(Update), Some(EDITED)),
        (Current, Skill::Modified, Modified, Some(Remove), Some(EDITED)),
        (Off, Skill::Modified, Modified, None, Some(EDITED)),
        // Without hooks the setup is the skill.
        (Off, Skill::NotInstalled, NotInstalled, Some(Install), None),
        (Off, Skill::Installed, Installed, Some(Remove), None),
        (Off, Skill::UpdateAvailable, UpdateAvailable, Some(Update), None),
        (
            broken(true),
            Skill::Installed,
            Failed,
            Some(Install),
            Some("settings.json is not a JSON object"),
        ),
    ] {
        let what = format!("{hook:?} {skill:?}");
        let got = first(&none, &[facts(alone(), hook, skill)]);
        assert_eq!(got, (state, action, note.map(str::to_owned)), "{what}");
    }
}

#[test]
fn a_shared_skill_is_no_part_of_a_setup_the_harness_does_not_have() {
    use HookPart::{Current, Missing, Off};
    let skill = SkillState::Installed;
    let pi_missing = facts(two(), Missing, skill);
    // The first brought the skill; the second was never set up, or was removed.
    for chosen in [vec![(one(), true)], vec![(one(), true), (two(), false)]] {
        let all = [pi_missing.clone(), facts(one(), Current, skill)];
        let got = first(&record(&chosen), &all);
        assert_eq!(got, (SetupState::NotInstalled, Some(Install), None), "{chosen:?}");
    }
    // The second was set up and lost its hook: that is what is missing.
    let all = [pi_missing.clone(), facts(one(), Current, skill)];
    assert_eq!(first(&record(&[(two(), true)]), &all).0, SetupState::UpdateAvailable);
    // One with a skill root of its own shares nothing.
    let all = [pi_missing, facts(alone(), Current, skill)];
    assert_eq!(first(&record(&[]), &all).0, SetupState::UpdateAvailable);
    // Without hooks the shared skill is the whole setup, but not of one the user removed.
    let all = [facts(two(), Off, skill), facts(one(), Off, skill)];
    assert_eq!(first(&record(&[]), &all).0, SetupState::Installed);
    assert_eq!(first(&record(&[(two(), false)]), &all).0, SetupState::NotInstalled);
}

#[test]
fn the_shared_skill_goes_with_the_last_harness_that_is_set_up() {
    use HookPart::{Current, Missing, Off, Outdated};
    let shared = |chosen: &[(Harness, bool)], pi: HookPart, skill| {
        let all = [facts(one(), Current, skill), facts(two(), pi, skill)];
        skill_shared(&record(chosen), &all, &one().mark())
    };
    let installed = SkillState::Installed;
    assert!(shared(&[(two(), true)], Missing, installed));
    // Set up by an earlier build, which kept no record.
    assert!(shared(&[], Current, installed) && shared(&[], Outdated, installed));
    assert!(shared(&[], Off, installed) && shared(&[], Off, SkillState::Modified));
    assert!(!shared(&[], Off, SkillState::NotInstalled));
    assert!(!shared(&[], Missing, installed));
    assert!(!shared(&[(two(), false)], Current, installed));
    // The second is off the `PATH`: what the user chose for it counts.
    let away =
        |chosen: &[(Harness, bool)]| skill_shared(&record(chosen), &[facts(one(), Current, installed)], &one().mark());
    assert!(away(&[(two(), true)]));
    assert!(!away(&[(two(), false)]) && !away(&[(alone(), true), (one(), true)]));
    // Neither itself nor a harness with another skill root counts.
    let all = [facts(one(), Current, installed), facts(alone(), Current, installed)];
    assert!(!skill_shared(&record(&[(one(), true)]), &all, &one().mark()));
}

#[test]
fn a_hook_another_instance_keeps_is_not_this_ones_setup() {
    let kept = |chosen: &[(Harness, bool)], skill| {
        let one = Facts {
            kept: true,
            ..facts(alone(), HookPart::Current, skill)
        };
        first(&record(chosen), &[one])
    };
    let gone = (SetupState::NotInstalled, Some(Install), Some(KEPT.to_owned()));
    assert_eq!(kept(&[(alone(), false)], SkillState::NotInstalled), gone);
    assert_eq!(kept(&[(alone(), false)], SkillState::Installed), gone);
    assert_eq!(kept(&[(alone(), true)], SkillState::Installed).0, SetupState::Installed);
    assert_eq!(kept(&[], SkillState::Installed).0, SetupState::Installed);
    // Removed here, and nobody else keeps it: a hook that is there after all is told and can go.
    let still = facts(alone(), HookPart::Current, SkillState::Installed);
    let got = first(&record(&[(alone(), false)]), &[still]);
    assert_eq!((got.0, got.1), (SetupState::Installed, Some(Remove)));
}

#[test]
fn a_failure_is_told_with_its_reason_and_what_to_try_again() {
    let removed = record(&[(alone(), false)]);
    let of = |record: &Record, ours| first(record, &[facts(alone(), broken(ours), SkillState::NotInstalled)]);
    assert_eq!(of(&removed, true).1, Some(Remove));
    assert_eq!(of(&removed, false).1, Some(Install));
    assert_eq!(of(&record(&[(alone(), true)]), true).1, Some(Install));
    // A write that just failed, in a file that reads well.
    let all = [
        facts(alone(), HookPart::Missing, SkillState::Installed),
        facts(two(), HookPart::Current, SkillState::Installed),
    ];
    let failed = [(alone().key(), "settings.json cannot be changed: full".to_owned())];
    let told = rows(&record(&[]), &all, &failed);
    assert_eq!((told[0].state, told[0].action), (SetupState::Failed, Some(Update)));
    assert_eq!(told[0].note.as_deref(), Some("settings.json cannot be changed: full"));
    assert_eq!(
        (told[0].harness.as_str(), told[0].name.as_str()),
        (alone().key(), alone().name())
    );
    assert_eq!(told[0].paths, ["/f"]);
    assert_eq!(told[1].state, SetupState::Installed);
}

/// One complete, one new, one edited with its hook there and one with a broken file.
fn mixed() -> Vec<Facts> {
    vec![
        facts(alone(), HookPart::Current, SkillState::Installed),
        facts(one(), HookPart::Missing, SkillState::NotInstalled),
        facts(three(), HookPart::Current, SkillState::Modified),
        facts(two(), broken(false), SkillState::NotInstalled),
    ]
}

#[test]
fn install_all_takes_every_incomplete_one_and_says_what_became_of_it() {
    let before = rows(&record(&[]), &mixed(), &[]);
    assert_eq!(to_install(&before, None), [one(), two()]);
    assert_eq!(to_install(&before, Some(&[one()])), [one()]);
    assert_eq!(to_install(&before, Some(&[alone()])), []);
    // What was complete already is on record from now on, but not one whose removal just failed.
    assert_eq!(to_record(&before, None), [alone(), one(), three(), two()]);
    assert_eq!(to_record(&before, Some(&[alone()])), [alone()]);
    let stuck = [facts(two(), broken(true), SkillState::NotInstalled)];
    assert_eq!(to_record(&rows(&record(&[(two(), false)]), &stuck, &[]), None), []);

    let mut all = mixed();
    all[1] = facts(one(), HookPart::Current, SkillState::Installed);
    let after = rows(&record(&[(one(), true), (two(), true)]), &all, &[]);
    let outcomes = |only: Option<&[Harness]>| -> Vec<Option<SetupOutcome>> {
        with_outcomes(after.clone(), &before, only)
            .iter()
            .map(|row| row.outcome)
            .collect()
    };
    let done = Some(SetupOutcome::Done);
    assert_eq!(
        outcomes(None),
        [None, done, Some(SetupOutcome::Modified), Some(SetupOutcome::Failed)]
    );
    assert_eq!(outcomes(Some(&[one()])), [None, done, None, None]);
}

#[test]
fn an_offer_is_made_once_for_what_the_user_never_chose() {
    let all = mixed();
    let found: Vec<Harness> = all.iter().map(|facts| facts.harness).collect();
    let offered = |record: &Record, all: &[Facts]| rows(record, all, &[]).iter().any(|row| row.offer);
    let fresh = Record::default();
    assert!(offered(&fresh, &all));
    // Nothing to do, or nothing zookeepr may do.
    assert!(!offered(&fresh, &[all[0].clone(), all[2].clone()]));
    assert!(!offered(&record(&[(one(), false), (two(), true)]), &all));

    // Every answer covers what was found.
    let (codex, pi) = (&all[..2], &all);
    for answer in [Answer::Choose, Answer::NotNow] {
        let mut record = Record::default();
        record.answer(answer, &found[..2]);
        assert!(!offered(&record, codex), "{answer:?}");
        // One that appears later is offered after a decision, never after "Not now".
        assert_eq!(offered(&record, pi), answer == Answer::Choose, "{answer:?}");
    }
    let mut record = Record::default();
    record.install(&[one()], &found[..2]);
    assert!(offered(&record, pi));
    // "Not now" to the later one covers that one alone: the first decision stands.
    record.answer(Answer::NotNow, &found);
    assert!(!offered(&record, pi));
    assert_eq!(record.answer, Some(Answered::Decided));
    // The page ends a "Not now".
    let mut record = Record::default();
    record.answer(Answer::NotNow, &found);
    assert_eq!(record.answer, Some(Answered::NotNow));
    record.answer(Answer::Choose, &found);
    assert_eq!(record.answer, Some(Answered::Decided));
    assert_eq!(
        record.offered,
        found.iter().map(|harness| harness.key()).collect::<Vec<_>>()
    );
}

#[test]
fn the_start_follows_what_is_set_up_and_nothing_else() {
    let found = [alone(), one(), two()];
    let fresh = Record::default();
    assert!(!fresh.follows());
    assert_eq!((fresh.hooks(&found), fresh.skill_roots()), (vec![], vec![]));

    let mut record = Record::default();
    record.install(&[one(), two()], &found);
    assert_eq!(record.hooks(&found), [one(), two()]);
    // One that is gone from the system is left alone.
    assert_eq!(record.hooks(&found[..2]), [one()]);
    assert_eq!(record.skill_roots(), [SkillTarget::Agents]);

    // Removed stays removed; the shared skill goes with the last.
    record.remove(&one().mark(), false);
    assert_eq!(record.hooks(&found), [two()]);
    assert_eq!(record.skill_roots(), [SkillTarget::Agents]);
    assert!(record.follows());
    record.remove(&two().mark(), true);
    assert_eq!((record.hooks(&found), record.skill_roots()), (vec![], vec![]));
    assert!(!record.follows());
}

#[test]
fn each_folder_claude_codes_skill_is_kept_in_is_on_record_once() {
    let mut record = Record::default();
    record.install(&[one()], &[one()]);
    record.claude_skill_in(Path::new("/a"));
    assert!(record.claude_skills.is_empty(), "no skill of Claude Code's is kept");
    record.install(&[alone()], &[alone()]);
    for dir in ["/a", "/b", "/a"] {
        record.claude_skill_in(Path::new(dir));
    }
    assert_eq!(record.claude_skills, ["/a", "/b"].map(PathBuf::from));
}

#[test]
fn the_skill_verbs_choose_for_the_skill_alone() {
    let mut record = Record::default();
    record.skill(SkillOp::Status);
    assert_eq!(record, Record::default());
    record.skill(SkillOp::Install(None));
    assert_eq!(record.skill_roots(), SkillTarget::ALL);
    record.skill(SkillOp::Remove(Some(SkillTarget::Claude)));
    assert_eq!(record.skill_roots(), [SkillTarget::Agents]);
    assert!(record.follows() && record.harnesses.is_empty() && record.answer.is_none());
    assert_eq!(
        serde_json::to_value(&record).unwrap(),
        json!({"version": 1, "offered": [], "harnesses": {}, "skills": {"agents": true, "claude": false}})
    );
}
