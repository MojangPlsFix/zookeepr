use zookeepr_proto::update::Manual;

use super::*;

const H: Harness = Harness::Claude;
const O: Harness = Harness::Omp;
const ASK: UpdateBeforeResume = UpdateBeforeResume::Ask;
const ALWAYS: UpdateBeforeResume = UpdateBeforeResume::Always;
const NEVER: UpdateBeforeResume = UpdateBeforeResume::Never;

fn versions() -> Versions {
    ("1.0.0".to_owned(), "1.1.0".to_owned())
}

fn err(code: ErrorCode) -> ErrorBody {
    ErrorBody::new(code, "why")
}

fn done(outcome: UpdateOutcome) -> UpdateResult {
    let failed = matches!(outcome, UpdateOutcome::Failed | UpdateOutcome::Refused);
    UpdateResult {
        outcome,
        error: failed.then(|| err(ErrorCode::Timeout)),
        log: if failed {
            vec!["last line".to_owned()]
        } else {
            Vec::new()
        },
        ..UpdateResult::default()
    }
}

fn busy(id: &str) -> Vec<RunningIn> {
    let at = serde_json::json!({"terminal": id, "title": "api", "busy": true, "returns": true});
    vec![serde_json::from_value(at).unwrap()]
}

/// What the app is told of `harness`, with one session waiting.
fn told(rounds: &Rounds, harness: Harness) -> Option<(SessionPhase, u32)> {
    let mut shown = rounds.shown(|_| 1).into_iter();
    let row = shown.find(|row| row.harness == harness.key())?;
    Some((row.phase, row.sessions))
}

/// A start at 100 whose question about [`H`] is open, with the app attached.
fn asking() -> Rounds {
    let mut rounds = Rounds::default();
    assert_eq!(rounds.start(vec![(H, versions())], ASK, 100), [Do::Look(H)]);
    rounds.app(true, 200);
    assert_eq!(rounds.looked(H, Some(versions())), None);
    assert_eq!(told(&rounds, H), Some((SessionPhase::Asking, 1)));
    rounds
}

/// An update of [`H`] with open sessions that a working agent holds up.
fn waiting() -> Rounds {
    let mut rounds = Rounds::default();
    assert_eq!(rounds.answer(H, true), Some(Do::Watch(H)));
    assert_eq!(rounds.seen(H, Seen::Busy(busy("t_00000001")), 1_000), None);
    rounds
}

#[test]
fn only_an_outdated_harness_waits_and_only_while_it_may_be_asked_about() {
    let mut rounds = Rounds::default();
    assert_eq!(rounds.start(Vec::new(), ASK, 0), []);
    assert!(!rounds.holds(H) && rounds.shown(|_| 1).is_empty());
    assert_eq!(rounds.start(vec![(H, versions())], NEVER, 0), []);
    assert!(!rounds.holds(H));

    assert_eq!(rounds.start(vec![(H, versions())], ASK, 0), [Do::Look(H)]);
    assert!(rounds.holds(H) && !rounds.holds(O));
    assert!(told(&rounds, H).is_none(), "nothing to say before its version was read");
    // It updated itself meanwhile, or is not zookeepr's to update.
    assert_eq!(rounds.looked(H, None), Some(Do::Resume(H)));
    assert!(!rounds.holds(H));
    assert_eq!(rounds.looked(H, Some(versions())), None, "a late answer asks nothing");
}

#[test]
fn the_answer_is_taken_once() {
    let mut rounds = asking();
    assert!(rounds.holds(H));
    assert_eq!(rounds.answer(H, false), Some(Do::Resume(H)));
    assert!(!rounds.holds(H) && told(&rounds, H).is_none());
    assert_eq!(rounds.answer(H, false), None);

    let mut rounds = asking();
    assert_eq!(rounds.answer(H, true), Some(Do::Update(H)));
    assert_eq!(
        (rounds.answer(H, true), rounds.answer(H, false)),
        (None, None),
        "it runs"
    );
    assert_eq!(rounds.ended(H, Ok(()), 300), None);
    assert_eq!(
        (rounds.answer(H, true), rounds.answer(H, false)),
        (None, None),
        "it still runs"
    );
    assert!(rounds.holds(H));
    assert_eq!(told(&rounds, H), Some((SessionPhase::Updating, 1)));
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Updated)), Some(Do::Resume(H)));
    assert!(!rounds.holds(H) && told(&rounds, H).is_none());
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Updated)), None, "resumed once");
}

#[test]
fn a_failure_resumes_and_is_told_until_it_was_read() {
    let manual = UpdateResult {
        outcome: UpdateOutcome::Manual,
        manual: Some(Manual {
            reason: "Homebrew installed it".to_owned(),
            command: None,
        }),
        ..UpdateResult::default()
    };
    for (result, says) in [
        (done(UpdateOutcome::Failed), "why"),
        (done(UpdateOutcome::Refused), "why"),
        (manual, "Homebrew installed it"),
        (UpdateResult::default(), "the updater told no result"),
    ] {
        let mut rounds = asking();
        rounds.answer(H, true);
        rounds.ended(H, Ok(()), 300);
        let log = result.log.clone();
        assert_eq!(rounds.updated(H, result), Some(Do::Resume(H)));
        assert!(!rounds.holds(H));
        let shown = rounds.shown(|_| 0).remove(0);
        assert_eq!((shown.phase, shown.log), (SessionPhase::Failed, log));
        assert_eq!(shown.error.unwrap().message, says);
        assert_eq!(
            (shown.from.as_deref(), shown.to.as_deref()),
            (Some("1.0.0"), Some("1.1.0"))
        );
        assert_eq!(rounds.answer(H, false), None);
        assert!(rounds.shown(|_| 0).is_empty());
    }
}

#[test]
fn without_an_app_the_sessions_come_back_by_themselves() {
    // None ever came.
    let mut rounds = Rounds::default();
    rounds.start(vec![(H, versions()), (O, versions())], ASK, 100);
    assert_eq!(rounds.wake(), None, "nothing is asked yet");
    rounds.looked(H, Some(versions()));
    rounds.looked(O, Some(versions()));
    assert_eq!(rounds.wake(), Some(100 + APP_MS));
    assert_eq!(rounds.tick(99 + APP_MS), []);
    assert_eq!(rounds.tick(100 + APP_MS), [Do::Resume(H), Do::Resume(O)]);
    assert_eq!((rounds.wake(), rounds.holds(H)), (None, false));

    // It closed while it asked; one that comes back in time asks again.
    let mut rounds = asking();
    assert_eq!(rounds.wake(), None, "the user has the time they need");
    rounds.app(false, 5_000);
    rounds.app(false, 9_000);
    assert_eq!(rounds.wake(), Some(5_000 + APP_MS), "counted from when it left");
    rounds.app(true, 6_000);
    assert_eq!((rounds.wake(), rounds.tick(u64::MAX)), (None, vec![]));
    rounds.app(false, 7_000);
    assert_eq!(rounds.tick(7_000 + APP_MS), [Do::Resume(H)]);

    // Answered in time, its update goes on without it.
    let mut rounds = asking();
    rounds.answer(H, true);
    rounds.app(false, 1_000);
    assert_eq!((rounds.wake(), rounds.tick(u64::MAX)), (None, vec![]));
    rounds.ended(H, Ok(()), 1_001);
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Updated)), Some(Do::Resume(H)));
}

#[test]
fn the_setting_answers_for_the_user() {
    let mut rounds = Rounds::default();
    rounds.start(vec![(H, versions())], ALWAYS, 0);
    assert_eq!(
        rounds.looked(H, Some(versions())),
        Some(Do::Update(H)),
        "with no app too"
    );

    for (policy, does) in [(ASK, None), (ALWAYS, Some(Do::Update(H))), (NEVER, Some(Do::Resume(H)))] {
        let mut rounds = asking();
        assert_eq!(rounds.follow(policy), Vec::from_iter(does), "{policy:?} while it asks");
        let mut rounds = Rounds::default();
        rounds.start(vec![(H, versions())], ASK, 0);
        assert_eq!(rounds.follow(policy), []);
        assert_eq!(rounds.looked(H, Some(versions())), does, "{policy:?} before it asks");
    }
    // A running update and a wait the user asked for are not its business.
    let mut rounds = waiting();
    rounds.begin(O, Phase::Updating, None);
    assert_eq!(rounds.follow(NEVER), []);
    assert!(rounds.holds(O) && rounds.waits(H).is_some());
}

/// "Resume everything" answers each question; an update that runs is not one.
#[test]
fn resuming_everything_answers_every_question() {
    let mut rounds = Rounds::default();
    let outdated = [H, O, Harness::Pi].map(|harness| (harness, versions()));
    rounds.start(outdated.to_vec(), ASK, 100);
    rounds.app(true, 200);
    for harness in [H, O, Harness::Pi] {
        rounds.looked(harness, Some(versions()));
    }
    rounds.answer(Harness::Pi, true);
    assert!(!rounds.is_empty());
    assert_eq!(rounds.resume_all(), [Do::Resume(H), Do::Resume(O)]);
    assert!(rounds.holds(Harness::Pi) && !rounds.holds(H) && !rounds.is_empty());
}

#[test]
fn a_question_goes_with_the_last_session_that_waits() {
    let mut rounds = asking();
    rounds.keep(|_| 1);
    assert!(rounds.holds(H));
    rounds.keep(|harness| usize::from(harness != H));
    assert!(!rounds.holds(H) && rounds.shown(|_| 0).is_empty());
    // An update that runs still ends, whatever became of the tabs.
    let mut rounds = asking();
    rounds.answer(H, true);
    rounds.keep(|_| 0);
    assert!(rounds.holds(H));
}

#[test]
fn an_updater_the_core_before_left_holds_its_harness() {
    // Nothing of it waits: no more than its end matters.
    let mut rounds = Rounds::default();
    rounds.left(H);
    assert_eq!(rounds.start(Vec::new(), ASK, 0), []);
    assert!(rounds.holds(H));
    assert_eq!(told(&rounds, H), Some((SessionPhase::Updating, 1)));
    assert_eq!(rounds.left_ended(H), Some(Do::Resume(H)));
    assert!(!rounds.holds(H));
    assert_eq!(rounds.left_ended(H), None);

    // It is asked about only once that one ended, if it is still outdated then.
    let mut rounds = Rounds::default();
    rounds.left(H);
    assert_eq!(
        rounds.start(vec![(H, versions()), (O, versions())], ASK, 0),
        [Do::Look(O)]
    );
    assert_eq!(rounds.left_ended(H), Some(Do::Look(H)));
    assert!(rounds.holds(H));
    assert_eq!(rounds.looked(H, None), Some(Do::Resume(H)));

    let mut rounds = Rounds::default();
    rounds.left(H);
    assert_eq!(rounds.start(vec![(H, versions())], NEVER, 0), []);
    assert!(rounds.holds(H), "its files are being replaced, whatever the setting");
    assert_eq!(rounds.left_ended(H), Some(Do::Resume(H)));
}

#[test]
fn idle_sessions_end_at_once_and_come_back_after_the_update() {
    let mut rounds = Rounds::default();
    assert_eq!(rounds.answer(H, true), Some(Do::Watch(H)));
    assert!(!rounds.holds(H), "until they end, its agents start as ever");
    assert_eq!(rounds.seen(H, Seen::Idle, 1_000), Some(Do::Update(H)));
    assert_eq!((rounds.waits(H), rounds.holds(H)), (None, true));
    assert_eq!(rounds.seen(H, Seen::Idle, 1_001), None, "ended once");
    assert_eq!(rounds.answer(H, false), None, "too late");
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Updated)), None, "they still end");
    assert_eq!(rounds.ended(H, Ok(()), 1_002), None);
    assert_eq!((rounds.ended(H, Ok(()), 1_003), rounds.moot(H)), (None, None));
    assert!(rounds.holds(H));
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Failed)), Some(Do::Resume(H)));

    // It turned out to be current: nothing ended.
    let mut rounds = Rounds::default();
    rounds.answer(H, true);
    rounds.seen(H, Seen::Idle, 1_000);
    assert_eq!(rounds.moot(H), Some(Do::Resume(H)));
    assert!(rounds.is_empty());
}

#[test]
fn a_working_agent_holds_the_update_up_until_all_have_been_idle_for_a_while() {
    let mut rounds = waiting();
    let shown = rounds.shown(|_| 0).remove(0);
    assert_eq!(
        (shown.phase, shown.waiting_for),
        (SessionPhase::Waiting, busy("t_00000001"))
    );
    assert_eq!(rounds.wake(), None, "no timer while one works");
    assert_eq!(rounds.seen(H, Seen::Idle, 2_000), None);
    assert!(rounds.shown(|_| 0)[0].waiting_for.is_empty());
    assert_eq!(rounds.wake(), Some(2_000 + SETTLE_MS));
    // It goes on by itself: the time starts again.
    assert_eq!(rounds.seen(H, Seen::Busy(busy("t_00000001")), 3_000), None);
    assert_eq!(rounds.wake(), None);
    assert_eq!(rounds.seen(H, Seen::Idle, 4_000), None);
    assert_eq!(rounds.seen(H, Seen::Idle, 4_500), None);
    assert_eq!(rounds.tick(3_999 + SETTLE_MS), []);
    assert_eq!(rounds.seen(H, Seen::Idle, 3_999 + SETTLE_MS), None);
    assert_eq!((rounds.tick(4_000 + SETTLE_MS), rounds.wake()), (vec![], None));
    assert_eq!(rounds.seen(H, Seen::Idle, 4_000 + SETTLE_MS), Some(Do::Update(H)));

    // One that works again right when the time is up is waited for like any other.
    let mut rounds = waiting();
    rounds.seen(H, Seen::Idle, 2_000);
    rounds.tick(2_000 + SETTLE_MS);
    assert_eq!(rounds.seen(H, Seen::Busy(busy("t_00000001")), 8_000), None);
    assert_eq!(rounds.seen(H, Seen::Idle, 9_000), None);
    assert_eq!(rounds.wake(), Some(9_000 + SETTLE_MS));
}

#[test]
fn a_wait_can_be_cancelled_and_asked_for_again() {
    let mut rounds = waiting();
    let first = rounds.waits(H).unwrap();
    assert_eq!(rounds.answer(H, true), None, "it waits already");
    assert_eq!(rounds.waits(H), Some(first));
    assert_eq!(rounds.answer(H, false), None);
    assert!(rounds.waits(H).is_none() && rounds.shown(|_| 0).is_empty());
    assert_eq!(rounds.seen(H, Seen::Idle, 9_000), None, "nothing ends any more");
    assert_eq!(rounds.answer(H, true), Some(Do::Watch(H)));
    assert_ne!(rounds.waits(H), Some(first), "another wait");
}

#[test]
fn an_agent_that_began_to_work_keeps_the_update_waiting() {
    let mut rounds = Rounds::default();
    rounds.answer(H, true);
    rounds.seen(H, Seen::Idle, 1_000);
    // Those that had ended come back at once.
    assert_eq!(rounds.ended(H, Err(err(ErrorCode::Busy)), 2_000), Some(Do::Resume(H)));
    assert!(!rounds.holds(H) && rounds.waits(H).is_some());
    assert_eq!(rounds.wake(), Some(2_000 + SETTLE_MS), "tried again");
    rounds.tick(2_000 + SETTLE_MS);
    assert_eq!(rounds.seen(H, Seen::Idle, 2_000 + SETTLE_MS), Some(Do::Update(H)));
    // One that cannot be ended is told.
    let failed = rounds.ended(H, Err(err(ErrorCode::Internal)), 9_000);
    assert_eq!(
        (failed, told(&rounds, H)),
        (Some(Do::Resume(H)), Some((SessionPhase::Failed, 1)))
    );
}

#[test]
fn a_session_that_would_not_come_back_is_never_ended() {
    let mut rounds = waiting();
    let stuck = Seen::Stuck(err(ErrorCode::Conflict));
    assert_eq!(rounds.seen(H, stuck, 2_000), Some(Do::Resume(H)));
    assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
    // Quit there, it is asked for again.
    assert_eq!(rounds.answer(H, true), Some(Do::Watch(H)));
}

#[test]
fn a_step_that_breaks_off_is_a_failure_that_resumes() {
    for reach in [0, 1, 2] {
        let mut rounds = waiting();
        if reach > 0 {
            rounds.begin(H, Phase::Ending, None);
        }
        if reach > 1 {
            rounds.ended(H, Ok(()), 0);
        }
        assert_eq!(
            rounds.broke(H, err(ErrorCode::Internal)),
            Some(Do::Resume(H)),
            "{reach}"
        );
        assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
        assert_eq!(rounds.broke(H, err(ErrorCode::Internal)), None);
    }
    assert_eq!(
        asking().broke(H, err(ErrorCode::Internal)),
        None,
        "nothing runs while it asks"
    );
}

/// Whatever happens in whatever order: at most one updater and never one without a hold, no session starts under a hold,
/// and once everything that runs has ended and no app is left, nothing is held.
#[test]
fn every_way_ends_with_the_sessions_back() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    for walk in 0..2_000 {
        let mut rounds = Rounds::default();
        let mut now = 0;
        let mut open: Vec<Do> = Vec::new();
        if next(4) == 0 {
            rounds.left(H);
        }
        let mut left = rounds.holds(H);
        // Whether the update that runs has ended the sessions.
        let mut ended = false;
        let policy = [ASK, ASK, ALWAYS, NEVER][next(4) as usize];
        let mut does = rounds.start(vec![(H, versions())], policy, now);
        for step in 0..60 {
            // After a while nothing new is asked for and the app leaves.
            let quiet = step >= 30;
            now += next(APP_MS);
            for one in does.drain(..) {
                match one {
                    Do::Resume(_) => assert!(!rounds.holds(H), "{walk}: resumed under a hold"),
                    Do::Update(_) => {
                        assert!(rounds.holds(H) && !left, "{walk}: updated without a hold");
                        assert!(!open.contains(&one), "{walk}: two updaters");
                        ended = false;
                        open.push(one);
                    }
                    _ => open.push(one),
                }
            }
            does = match next(if quiet { 3 } else { 7 }) {
                0 if left => {
                    left = false;
                    Vec::from_iter(rounds.left_ended(H))
                }
                0 | 1 if !open.is_empty() => match open.remove(0) {
                    Do::Look(_) => Vec::from_iter(rounds.looked(H, (next(3) > 0).then(versions))),
                    Do::Update(_) if ended => {
                        let ends = [UpdateOutcome::Updated, UpdateOutcome::Failed, UpdateOutcome::Refused];
                        Vec::from_iter(rounds.updated(H, done(ends[next(3) as usize])))
                    }
                    Do::Update(_) => match next(5) {
                        0 => Vec::from_iter(rounds.ended(H, Err(err(ErrorCode::Busy)), now)),
                        1 => Vec::from_iter(rounds.ended(H, Err(err(ErrorCode::Internal)), now)),
                        2 => Vec::from_iter(rounds.moot(H)),
                        _ => {
                            ended = true;
                            open.push(Do::Update(H));
                            Vec::from_iter(rounds.ended(H, Ok(()), now))
                        }
                    },
                    Do::Watch(_) | Do::Resume(_) => Vec::new(),
                },
                2 => {
                    if quiet {
                        rounds.app(false, now);
                    }
                    rounds.tick(now)
                }
                3 => Vec::from_iter(rounds.answer(H, next(2) == 0)),
                4 => {
                    let seen = [
                        Seen::Idle,
                        Seen::Busy(busy("t_00000001")),
                        Seen::Stuck(err(ErrorCode::Conflict)),
                    ];
                    Vec::from_iter(rounds.seen(H, seen[next(3) as usize].clone(), now))
                }
                5 => {
                    rounds.app(next(2) == 0, now);
                    Vec::new()
                }
                6 => rounds.follow([ASK, ALWAYS, NEVER][next(3) as usize]),
                _ => Vec::new(),
            };
        }
        // What runs ends, then the time for an app does.
        if left {
            open.extend(rounds.left_ended(H));
        }
        rounds.app(false, now);
        for _ in 0..8 {
            for one in std::mem::take(&mut open).into_iter().chain(std::mem::take(&mut does)) {
                let next = match one {
                    Do::Look(_) => rounds.looked(H, Some(versions())),
                    Do::Update(_) => {
                        rounds.ended(H, Ok(()), now);
                        rounds.updated(H, done(UpdateOutcome::Updated))
                    }
                    Do::Watch(_) | Do::Resume(_) => None,
                };
                open.extend(next);
            }
            now += APP_MS;
            open.extend(rounds.tick(now));
        }
        assert!(!rounds.holds(H), "{walk}: held for ever");
    }
}
