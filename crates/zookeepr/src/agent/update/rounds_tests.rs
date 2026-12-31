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

/// What the user's press does to the round of `harness` as it is shown now.
fn say(rounds: &mut Rounds, harness: Harness, update: bool) -> Option<Do> {
    say_at(rounds, harness, update, 0)
}

fn say_at(rounds: &mut Rounds, harness: Harness, update: bool, now: u64) -> Option<Do> {
    let (phase, number) = rounds.at(harness).map(|round| (round.phase, round.number)).unzip();
    let op = match (phase, update) {
        (Some(Phase::Asking), true) => SessionUpdateOp::Update,
        (Some(Phase::Asking), false) => SessionUpdateOp::Resume,
        (_, true) => SessionUpdateOp::Start,
        (Some(Phase::Failed), false) => SessionUpdateOp::Read,
        (_, false) => SessionUpdateOp::Cancel,
    };
    rounds.word(harness, op, number.unwrap_or_default(), now)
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
    assert_eq!(say(&mut rounds, H, true), Some(Do::Watch(H)));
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
    assert_eq!(
        told(&rounds, H),
        Some((SessionPhase::Checking, 1)),
        "nothing to ask before its version was read"
    );
    // It updated itself meanwhile, or is not zookeepr's to update.
    assert_eq!(rounds.looked(H, None), Some(Do::Resume(H)));
    assert!(!rounds.holds(H));
    assert_eq!(rounds.looked(H, Some(versions())), None, "a late answer asks nothing");
}

#[test]
fn the_answer_is_taken_once() {
    let mut rounds = asking();
    assert!(rounds.holds(H));
    assert_eq!(say(&mut rounds, H, false), Some(Do::Resume(H)));
    assert!(!rounds.holds(H) && told(&rounds, H).is_none());
    assert_eq!(say(&mut rounds, H, false), None);

    let mut rounds = asking();
    assert_eq!(say(&mut rounds, H, true), Some(Do::Update(H)));
    assert_eq!(
        [say(&mut rounds, H, true), say(&mut rounds, H, false)],
        [None, None],
        "it runs"
    );
    assert_eq!(rounds.ended(H, Ok(()), 0), []);
    assert_eq!(
        [say(&mut rounds, H, true), say(&mut rounds, H, false)],
        [None, None],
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
        say(&mut rounds, H, true);
        rounds.ended(H, Ok(()), 0);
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
        assert_eq!(say(&mut rounds, H, false), None);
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
    say(&mut rounds, H, true);
    rounds.app(false, 1_000);
    assert_eq!((rounds.wake(), rounds.tick(u64::MAX)), (None, vec![]));
    rounds.ended(H, Ok(()), 0);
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
    rounds.begin(O, Phase::Updating, None, true);
    assert_eq!(rounds.follow(NEVER), []);
    assert!(rounds.holds(O) && rounds.waits(H).is_some());
}

/// "Resume everything" answers each question; an update that runs is not one.
#[test]
fn resuming_everything_answers_every_question() {
    let mut rounds = Rounds::default();
    let outdated = [H, O, Harness::Test].map(|harness| (harness, versions()));
    rounds.start(outdated.to_vec(), ASK, 100);
    rounds.app(true, 200);
    for harness in [H, O, Harness::Test] {
        rounds.looked(harness, Some(versions()));
    }
    say(&mut rounds, Harness::Test, true);
    assert!(!rounds.is_empty());
    assert_eq!(rounds.resume_all(), [Do::Resume(H), Do::Resume(O)]);
    assert!(rounds.holds(Harness::Test) && !rounds.holds(H) && !rounds.is_empty());
}

/// It answers the questions that are still to come too.
#[test]
fn resuming_everything_leaves_no_question_for_later() {
    let mut rounds = Rounds::default();
    rounds.left(O);
    rounds.start(vec![(H, versions()), (O, versions())], ASK, 100);
    assert_eq!(rounds.resume_all(), [Do::Resume(H)]);
    assert_eq!(rounds.looked(H, Some(versions())), None);
    assert!(rounds.holds(O), "its files are being replaced");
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
    say(&mut rounds, H, true);
    rounds.keep(|_| 0);
    assert!(rounds.holds(H));
}

/// Its end is the start's answer, whatever it did: no second question follows, under any setting.
#[test]
fn an_updater_the_core_before_left_holds_its_harness() {
    for policy in [ASK, ALWAYS, NEVER] {
        let mut rounds = Rounds::default();
        rounds.left(H);
        assert!(rounds.holds(H));
        assert_eq!(told(&rounds, H), Some((SessionPhase::Updating, 1)));
        let looks = rounds.start(vec![(H, versions()), (O, versions())], policy, 0);
        assert!(!looks.contains(&Do::Look(H)));
        assert_eq!(looks.len(), usize::from(policy != NEVER), "the other is looked at");
        assert!(rounds.holds(H), "its files are being replaced, whatever the setting");
        assert_eq!(rounds.left_ended(H), Some(Do::Resume(H)));
        assert_eq!((rounds.holds(H), rounds.left_ended(H)), (false, None));
    }
}

#[test]
fn idle_sessions_end_at_once_and_come_back_after_the_update() {
    let mut rounds = Rounds::default();
    assert_eq!(say(&mut rounds, H, true), Some(Do::Watch(H)));
    assert!(!rounds.holds(H), "until they end, its agents start as ever");
    assert_eq!(rounds.seen(H, Seen::Idle(SETTLE_MS), 1_000), Some(Do::Update(H)));
    assert_eq!((rounds.waits(H), rounds.holds(H)), (None, true));
    assert_eq!(rounds.seen(H, Seen::Idle(SETTLE_MS), 1_001), None, "ended once");
    assert_eq!(say(&mut rounds, H, false), None, "too late");
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Updated)), None, "they still end");
    assert_eq!(rounds.ended(H, Ok(()), 0), []);
    assert_eq!((rounds.ended(H, Ok(()), 0), rounds.moot(H)), (vec![], None));
    assert!(rounds.holds(H));
    assert_eq!(rounds.updated(H, done(UpdateOutcome::Failed)), Some(Do::Resume(H)));

    // It turned out to be current: nothing ended.
    let mut rounds = Rounds::default();
    say(&mut rounds, H, true);
    rounds.seen(H, Seen::Idle(SETTLE_MS), 1_000);
    assert_eq!(rounds.moot(H), Some(Do::Resume(H)));
    assert!(rounds.is_empty());
}

#[test]
fn an_update_waits_until_all_have_been_idle_for_a_while() {
    let mut rounds = waiting();
    let shown = rounds.shown(|_| 0).remove(0);
    assert_eq!(
        (shown.phase, shown.waiting_for),
        (SessionPhase::Waiting, busy("t_00000001"))
    );
    assert_eq!(rounds.wake(), Some(WAIT_MS), "no other timer while one works");
    assert_eq!(rounds.seen(H, Seen::Idle(0), 2_000), None);
    assert!(rounds.shown(|_| 0)[0].waiting_for.is_empty());
    assert_eq!(rounds.wake(), Some(2_000 + SETTLE_MS));
    // It goes on by itself: the time starts again.
    assert_eq!(rounds.seen(H, Seen::Busy(busy("t_00000001")), 3_000), None);
    assert_eq!(rounds.wake(), Some(WAIT_MS));
    assert_eq!(rounds.seen(H, Seen::Idle(100), 4_100), None);
    assert_eq!(
        rounds.wake(),
        Some(4_000 + SETTLE_MS),
        "since it is, not since it was looked at"
    );
    assert_eq!(rounds.tick(3_999 + SETTLE_MS), []);
    assert_eq!(rounds.wake(), Some(4_000 + SETTLE_MS));
    assert_eq!((rounds.tick(4_000 + SETTLE_MS), rounds.wake()), (vec![], Some(WAIT_MS)));
    assert_eq!(
        rounds.seen(H, Seen::Idle(SETTLE_MS), 4_000 + SETTLE_MS),
        Some(Do::Update(H))
    );

    // The same without a wait: one that ended its turn a moment ago may go on.
    let mut rounds = Rounds::default();
    say(&mut rounds, H, true);
    assert_eq!(rounds.seen(H, Seen::Idle(SETTLE_MS - 1), 10_000), None);
    assert_eq!(rounds.seen(H, Seen::Idle(SETTLE_MS), 10_001), Some(Do::Update(H)));
}

/// Nobody expects its end much later, or without the app: the wait is over, nothing has ended, and that is told.
#[test]
fn a_wait_ends_with_the_app_or_its_time() {
    let mut rounds = waiting();
    assert_eq!(WAIT_MS, 600_000, "as the row says");
    assert_eq!(rounds.tick(WAIT_MS - 1), []);
    assert!(rounds.waits(H).is_some());
    assert_eq!(rounds.tick(WAIT_MS), []);
    let over = |rounds: &Rounds| {
        assert!(rounds.waits(H).is_none() && !rounds.holds(H) && rounds.wake().is_none());
        let told = rounds.shown(|_| 0).remove(0);
        assert_eq!((told.phase, told.waiting_for.len()), (SessionPhase::Failed, 0));
        told.error.unwrap().message
    };
    assert_eq!(over(&rounds), "not all its agents were done within 10 minutes");
    let mut rounds = waiting();
    rounds.app(true, 5_000);
    assert!(rounds.waits(H).is_some());
    rounds.app(false, 6_000);
    assert_eq!(over(&rounds), "the app was closed while the update waited");
    // One whose sessions end or have ended goes on.
    let mut rounds = Rounds::default();
    say(&mut rounds, H, true);
    rounds.seen(H, Seen::Idle(SETTLE_MS), 1_000);
    rounds.app(false, 2_000);
    assert_eq!((rounds.tick(WAIT_MS), rounds.holds(H)), (vec![], true));
    // Going back to waiting does not start the time again.
    rounds.ended(H, Err(err(ErrorCode::Busy)), 0);
    rounds.tick(WAIT_MS);
    assert!(rounds.waits(H).is_none());
}

#[test]
fn a_wait_can_be_cancelled_and_asked_for_again() {
    let mut rounds = waiting();
    let first = rounds.waits(H).unwrap();
    assert_eq!(say(&mut rounds, H, true), None, "it waits already");
    assert_eq!(rounds.waits(H), Some(first));
    assert_eq!(say(&mut rounds, H, false), None);
    assert!(rounds.waits(H).is_none() && rounds.shown(|_| 0).is_empty());
    assert_eq!(
        rounds.seen(H, Seen::Idle(SETTLE_MS), 9_000),
        None,
        "nothing ends any more"
    );
    assert_eq!(say(&mut rounds, H, true), Some(Do::Watch(H)));
    assert_ne!(rounds.waits(H), Some(first), "another wait");
}

#[test]
fn an_agent_that_began_to_work_keeps_the_update_waiting() {
    let mut rounds = Rounds::default();
    say(&mut rounds, H, true);
    let first = rounds.waits(H).unwrap();
    rounds.seen(H, Seen::Idle(SETTLE_MS), 1_000);
    // Those that had ended come back at once, and somebody looks at them from then on.
    let again = [Do::Resume(H), Do::Watch(H)];
    assert_eq!(rounds.ended(H, Err(err(ErrorCode::Busy)), 0), again);
    assert!(!rounds.holds(H) && rounds.waits(H).is_some_and(|now| now != first));
    assert_eq!(
        rounds.seen(H, Seen::Idle(0), 2_000),
        None,
        "not before all were idle for a while"
    );
    assert_eq!(rounds.wake(), Some(2_000 + SETTLE_MS));
    rounds.tick(2_000 + SETTLE_MS);
    assert_eq!(
        rounds.seen(H, Seen::Idle(SETTLE_MS), 2_000 + SETTLE_MS),
        Some(Do::Update(H))
    );
    // One that cannot be ended is told.
    let failed = rounds.ended(H, Err(err(ErrorCode::Internal)), 0);
    assert_eq!(failed, [Do::Resume(H)]);
    assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
}

/// A wait begins again only while an app is attached and its time is not over, however it comes to be.
#[test]
fn a_busy_retry_waits_for_nobody_who_is_gone() {
    for quits in [true, false] {
        let mut rounds = Rounds::default();
        say(&mut rounds, H, true);
        assert_eq!(rounds.seen(H, Seen::Idle(SETTLE_MS), 1_000), Some(Do::Update(H)));
        if quits {
            rounds.app(false, 2_000);
        }
        let now = if quits { 3_000 } else { WAIT_MS };
        assert!(rounds.may_end(H, now).is_err(), "nor may it end one");
        assert_eq!(rounds.ended(H, Err(err(ErrorCode::Busy)), now), [Do::Resume(H)]);
        assert_eq!((rounds.waits(H), rounds.holds(H)), (None, false), "quits: {quits}");
        assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
        assert_eq!(rounds.seen(H, Seen::Idle(SETTLE_MS), now + SETTLE_MS), None);
    }
}

/// An updater left behind that ends before the start's plan is made was this start's update all the same.
#[test]
fn a_left_updater_that_ends_early_is_not_followed_by_another() {
    for policy in [ASK, ALWAYS] {
        let mut rounds = Rounds::default();
        rounds.left(H);
        assert_eq!(rounds.left_ended(H), Some(Do::Resume(H)));
        assert_eq!(
            rounds.start(vec![(H, versions()), (O, versions())], policy, 0),
            [Do::Look(O)]
        );
        assert!(!rounds.holds(H));
    }
}

/// The question is about lost sessions: its update ends none that runs, and waits for none.
#[test]
fn an_answered_question_ends_no_session() {
    let mut rounds = asking();
    assert!(rounds.ends_none(H));
    say(&mut rounds, H, true);
    assert_eq!(rounds.ended(H, Err(err(ErrorCode::Busy)), 0), [Do::Resume(H)]);
    assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
    say(&mut rounds, H, true);
    assert!(!rounds.ends_none(H) && !rounds.ends_none(O), "asked for on the page");
}

/// Each word is for one round in one phase; late, it does nothing.
#[test]
fn a_word_for_another_round_changes_nothing() {
    use SessionUpdateOp::{Cancel, Read, Resume, Start, Update};
    let mut rounds = Rounds::numbered(100);
    rounds.start(vec![(H, versions())], ASK, 0);
    rounds.looked(H, Some(versions()));
    let asked = rounds.shown(|_| 1)[0].round;
    assert!(asked > 100);
    for op in [Start, Cancel, Read] {
        assert_eq!(rounds.word(H, op, asked, 0), None, "{op:?}");
    }
    assert_eq!(rounds.word(H, Update, asked - 1, 0), None);
    assert_eq!(told(&rounds, H), Some((SessionPhase::Asking, 1)));
    // The last session was resumed by hand while the answer was on its way.
    rounds.keep(|_| 0);
    assert_eq!((rounds.word(H, Update, asked, 0), rounds.is_empty()), (None, true));

    rounds.app(true, 0);
    assert_eq!(rounds.word(H, Start, 0, 0), Some(Do::Watch(H)));
    let waits = rounds.shown(|_| 1)[0].round;
    assert_ne!(waits, asked);
    for (op, round) in [(Resume, waits), (Update, waits), (Read, waits), (Cancel, asked)] {
        assert_eq!(rounds.word(H, op, round, 0), None);
        assert!(rounds.waits(H).is_some(), "{op:?} {round}");
    }
    rounds.seen(H, Seen::Stuck(err(ErrorCode::Conflict)), 0);
    rounds.word(H, Cancel, waits, 0);
    assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)), "nobody read it yet");
    rounds.word(H, Read, waits, 0);
    assert!(rounds.is_empty());
}

#[test]
fn a_session_that_would_not_come_back_is_never_ended() {
    let mut rounds = waiting();
    let stuck = Seen::Stuck(err(ErrorCode::Conflict));
    assert_eq!(rounds.seen(H, stuck, 2_000), Some(Do::Resume(H)));
    assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
    // Quit there, it is asked for again.
    assert_eq!(say(&mut rounds, H, true), Some(Do::Watch(H)));
}

/// AC-AGENT-54: an agent nobody had written to gets its first message after the click. It works before its session is there:
/// that is waited for as any other's turn, whenever it is noticed. One that worked at the click stands in the way.
#[test]
fn a_first_turn_after_the_click_is_waited_for() {
    use crate::agent::update::sessions;
    let at = |busy: bool, returns: bool, empty: bool| -> Vec<RunningIn> {
        let at = serde_json::json!({"terminal": "t_00000001", "title": "api", "busy": busy, "returns": returns, "empty": empty});
        vec![serde_json::from_value(at).unwrap()]
    };
    let look = |rounds: &mut Rounds, running: &[RunningIn], rested, now| {
        let empty = rounds.empty(H, running);
        rounds.seen(H, sessions::seen(running, rested, &empty), now)
    };
    let (unwritten, first_turn) = (at(false, false, true), at(true, false, false));
    for ending in [false, true] {
        let mut rounds = Rounds::default();
        say(&mut rounds, H, true);
        let rested = if ending { SETTLE_MS } else { 0 };
        let ends = ending.then_some(Do::Update(H));
        assert_eq!(look(&mut rounds, &unwritten, rested, 1_000), ends);
        if ending {
            assert_eq!(rounds.ended(H, Err(err(ErrorCode::Busy)), 1_100).len(), 2);
        }
        assert_eq!(look(&mut rounds, &first_turn, 0, 1_200), None);
        assert_eq!(rounds.shown(|_| 0)[0].waiting_for, first_turn);
        // Its turn is over, and its session is there.
        assert_eq!(look(&mut rounds, &at(false, true, false), 0, 2_000), None);
        let rested = look(&mut rounds, &at(false, true, false), SETTLE_MS, 2_000 + SETTLE_MS);
        assert_eq!(rested, Some(Do::Update(H)));
    }
    // Without one it cannot come back.
    let mut rounds = Rounds::default();
    say(&mut rounds, H, true);
    look(&mut rounds, &unwritten, 0, 1_000);
    look(&mut rounds, &first_turn, 0, 1_200);
    assert_eq!(
        look(&mut rounds, &at(false, false, false), 0, 2_000),
        Some(Do::Resume(H))
    );
    assert_eq!(told(&rounds, H), Some((SessionPhase::Failed, 1)));
    let mut rounds = Rounds::default();
    say(&mut rounds, H, true);
    assert!(rounds.empty(O, &unwritten).is_empty(), "no round of it");
    assert_eq!(look(&mut rounds, &first_turn, 0, 1_000), Some(Do::Resume(H)));
    // Another round knows nothing of the last one's.
    say(&mut rounds, H, true);
    look(&mut rounds, &unwritten, 0, 2_000);
    say(&mut rounds, H, false);
    say(&mut rounds, H, true);
    assert_eq!(look(&mut rounds, &first_turn, 0, 3_000), Some(Do::Resume(H)));
}

#[test]
fn a_step_that_breaks_off_is_a_failure_that_resumes() {
    for reach in [0, 1, 2] {
        let mut rounds = waiting();
        if reach > 0 {
            rounds.begin(H, Phase::Ending, None, false);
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
/// and once everything that runs has ended and no app is left, nothing is held. The app may quit at every step: no update
/// waits or begins to end open sessions without one, nor later than its time.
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
        // The wait somebody looks at.
        let mut watched = None;
        let mut attached = false;
        // When the update of open sessions was asked for.
        let mut asked = 0;
        let policy = [ASK, ASK, ALWAYS, NEVER][next(4) as usize];
        let mut does = rounds.start(vec![(H, versions())], policy, now);
        for step in 0..60 {
            // After a while nothing new is asked for and the app leaves.
            let quiet = step >= 30;
            let acted = now;
            now += next(APP_MS);
            for one in does.drain(..) {
                match one {
                    Do::Update(_) if !rounds.ends_none(H) => {
                        assert!(
                            attached && acted < asked + WAIT_MS,
                            "{walk}: ends sessions of nobody who asks"
                        );
                        ended = false;
                        open.push(one);
                    }
                    Do::Resume(_) => assert!(!rounds.holds(H), "{walk}: resumed under a hold"),
                    Do::Update(_) => {
                        assert!(rounds.holds(H) && !left, "{walk}: updated without a hold");
                        assert!(!open.contains(&one), "{walk}: two updaters");
                        ended = false;
                        open.push(one);
                    }
                    Do::Watch(_) => watched = rounds.waits(H),
                    Do::Look(_) => open.push(one),
                }
            }
            if rounds.waits(H).is_some() {
                assert_eq!(rounds.waits(H), watched, "{walk}: nobody looks at its agents");
                assert!(attached, "{walk}: waits without an app");
            }
            if next(8) == 0 {
                attached = !attached && !quiet;
                rounds.app(attached, now);
                assert!(
                    attached || rounds.waits(H).is_none(),
                    "{walk}: waits on after the app quit"
                );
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
                        0 => rounds.ended(H, Err(err(ErrorCode::Busy)), now),
                        1 => rounds.ended(H, Err(err(ErrorCode::Internal)), now),
                        2 => Vec::from_iter(rounds.moot(H)),
                        _ => match rounds.may_end(H, now) {
                            Err(why) => rounds.ended(H, Err(why), now),
                            Ok(()) => {
                                let asks = attached && now < asked + WAIT_MS;
                                assert!(asks || rounds.ends_none(H), "{walk}: ended unasked");
                                ended = true;
                                open.push(Do::Update(H));
                                rounds.ended(H, Ok(()), now)
                            }
                        },
                    },
                    Do::Watch(_) | Do::Resume(_) => Vec::new(),
                },
                2 => {
                    if quiet {
                        attached = false;
                        rounds.app(false, now);
                    }
                    rounds.tick(now)
                }
                3 => {
                    let update = next(2) == 0;
                    let before = told(&rounds, H).map(|(phase, _)| phase);
                    if update && before.is_none_or(|phase| phase == SessionPhase::Failed) {
                        asked = now;
                    }
                    Vec::from_iter(say_at(&mut rounds, H, update, now))
                }
                4 => {
                    let seen = [
                        Seen::Idle(SETTLE_MS),
                        Seen::Busy(busy("t_00000001")),
                        Seen::Stuck(err(ErrorCode::Conflict)),
                    ];
                    Vec::from_iter(rounds.seen(H, seen[next(3) as usize].clone(), now))
                }
                5 => {
                    attached = next(2) == 0;
                    rounds.app(attached, now);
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
                        rounds.ended(H, Ok(()), 0);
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
