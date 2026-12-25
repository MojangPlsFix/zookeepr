//! The update notice from the check to the restart (AC-PKG-30, AC-PKG-31, AC-STATE-27).

use super::*;

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn release(text: &str) -> Release {
    Release {
        version: version(text),
        in_short: vec![format!("New in {text}.")],
    }
}

fn found(newer: Option<&str>) -> Answer {
    Answer {
        newer: newer.map(release),
        running: None,
    }
}

impl Updates {
    /// The list was read, at a time that does not matter.
    fn listed_now(&mut self, answer: Answer) {
        self.answered(Checked::Listed(answer), 0);
    }
}

const RUNNING: &str = "0.1.0-alpha.3";

fn started(memory: Memory) -> Updates {
    Updates::new(version(RUNNING), memory, true, true, None)
}

/// The app was closed and starts as version `as_version`.
fn restarted(old: &Updates, as_version: &str) -> Updates {
    let json = serde_json::to_string(old.memory()).unwrap();
    Updates::new(
        version(as_version),
        serde_json::from_str(&json).unwrap(),
        true,
        true,
        None,
    )
}

#[test]
fn a_newer_release_stays_until_it_runs() {
    let mut updates = started(Memory::default());
    assert_eq!((updates.offer(), updates.card()), (None, None));
    updates.listed_now(found(None));
    assert_eq!(updates.offer(), None);
    updates.listed_now(found(Some("0.1.0-alpha.4")));
    // Offline after a restart: still there.
    let mut updates = restarted(&updates, RUNNING);
    assert_eq!(updates.offer(), Some(&release("0.1.0-alpha.4")));
    updates.listed_now(found(Some("0.1.0")));
    assert_eq!(updates.offer(), Some(&release("0.1.0")), "a newer one takes its place");
    updates.listed_now(found(None));
    assert_eq!(updates.offer(), None, "withdrawn");
    updates.listed_now(found(Some("0.1.0-alpha.4")));
    // Opening and closing its card keeps it.
    updates.card_opened();
    updates.card_closed();
    assert!(updates.card().is_some());
}

#[test]
fn an_older_or_equal_answer_offers_nothing() {
    for text in [RUNNING, "0.1.0-alpha.2", "0.0.9"] {
        let mut updates = started(Memory::default());
        updates.listed_now(found(Some(text)));
        assert_eq!(updates.card(), None, "{text}");
    }
}

#[test]
fn news_show_once_after_an_update() {
    // Told before the update: known without asking.
    let mut old = started(Memory::default());
    old.listed_now(found(Some("0.1.0-alpha.4")));
    let mut updates = restarted(&old, "0.1.0-alpha.4");
    let card = updates.card().unwrap();
    assert_eq!(card.title, "Updated to zookeepr 0.1.0-alpha.4");
    assert_eq!(
        (card.points, card.action),
        (vec!["New in 0.1.0-alpha.4.".to_owned()], Some(Action::Close))
    );
    // Never on screen (the app only sat in the tray): still owed.
    assert!(restarted(&updates, "0.1.0-alpha.4").unseen());
    updates.card_opened();
    assert!(updates.unseen(), "while the card is open");
    assert!(!restarted(&updates, "0.1.0-alpha.4").unseen());

    updates.card_closed();
    assert_eq!(updates.card(), None);

    // Updated by hand to a release this app never told: its check brings them.
    let mut updates = restarted(&old, "0.1.0-alpha.5");
    assert!(!updates.unseen());
    let running = || Some(release("0.1.0-alpha.5"));
    updates.listed_now(Answer {
        newer: None,
        running: running(),
    });
    assert_eq!(updates.card().unwrap().title, "Updated to zookeepr 0.1.0-alpha.5");
    updates.card_opened();
    updates.card_closed();
    updates.listed_now(Answer {
        newer: None,
        running: running(),
    });
    assert!(!updates.unseen(), "a later check");

    // A first start, the same version again and an older one have none.
    let mut first = started(Memory::default());
    first.listed_now(Answer {
        newer: None,
        running: Some(release(RUNNING)),
    });
    assert!(!first.unseen());
    for again in [RUNNING, "0.1.0-alpha.2"] {
        let mut updates = restarted(&first, again);
        updates.listed_now(Answer {
            newer: None,
            running: Some(release(again)),
        });
        assert!(!updates.unseen(), "{again}");
    }
}

/// Without points there is nothing to show, and the update counts as seen.
#[test]
fn news_without_points_do_not_show() {
    let mut old = started(Memory::default());
    old.listed_now(found(Some("0.1.0-alpha.4")));
    let mut updates = restarted(&old, "0.1.0-alpha.5");
    let silent = Release {
        version: version("0.1.0-alpha.5"),
        in_short: Vec::new(),
    };
    updates.listed_now(Answer {
        newer: None,
        running: Some(silent),
    });
    assert!(!updates.unseen());
    assert_eq!(updates.memory().seen, Some(version("0.1.0-alpha.5")));
}

#[test]
fn update_now_goes_from_download_to_installer_to_restart() {
    let mut updates = started(Memory::default());
    assert_eq!(updates.start(), None, "nothing to install");
    updates.listed_now(found(Some("0.1.0-alpha.4")));
    let card = updates.card().unwrap();
    assert_eq!(card.title, "zookeepr 0.1.0-alpha.4 is available");
    assert_eq!((card.action, card.failed), (Some(Action::Update), false));
    assert_eq!(card.note.as_deref(), Some(KEEPS_RUNNING));
    assert_eq!(updates.start(), Some(version("0.1.0-alpha.4")));
    assert_eq!(updates.start(), None, "a second click");
    let card = updates.card().unwrap();
    assert_eq!((card.note.as_deref(), card.action), (Some(DOWNLOADING), None));
    // The hour's check does not swap the release being installed.
    updates.listed_now(found(Some("0.1.0-alpha.5")));
    assert_eq!(updates.offer(), Some(&release("0.1.0-alpha.4")));
    assert!(updates.stepped(Ok(())));
    assert_eq!(updates.card().unwrap().note.as_deref(), Some(INSTALLING));
    assert_eq!(updates.start(), None);
    assert!(updates.stepped(Ok(())), "the restart follows");
    assert_eq!(*updates.stage(), Stage::Installing);
}

#[test]
fn a_failed_step_says_why_and_can_be_tried_again() {
    for steps in [0, 1] {
        let mut updates = started(Memory::default());
        updates.listed_now(found(Some("0.1.0-alpha.4")));
        updates.start();
        for _ in 0..steps {
            assert!(updates.stepped(Ok(())));
        }
        assert!(!updates.stepped(Err("no space left".into())));
        let card = updates.card().unwrap();
        assert!(card.failed);
        assert_eq!(
            card.note.as_deref(),
            Some("The update failed, nothing was changed: no space left")
        );
        assert_eq!(card.action.map(Action::label), Some("Update now"));
        assert!(updates.unseen(), "the card opens by itself");
        updates.card_opened();
        updates.card_closed();
        assert!(!updates.unseen(), "but not again once closed");
        assert_eq!(updates.card(), Some(card));
        assert_eq!(updates.start(), Some(version("0.1.0-alpha.4")));
    }
}

/// AC-PKG-30: when the clock asks again, by a window's focus and by the timer; the timer comes a little later, never
/// sooner.
#[test]
fn the_clock_asks_every_hour_and_after_a_failure_as_allowed() {
    const HOUR: u64 = 3_600_000;
    const RETRY: u64 = 300_000;
    let mut updates = started(Memory::default());
    assert!(!updates.due(u64::MAX), "the first check is the start's");
    assert!(updates.ask(false));
    assert!(!updates.due(u64::MAX), "it still runs");
    let refused = |wait_s| Some(CheckFailure::Refused { wait_s });
    for (failed, focus, timer) in [
        (None, HOUR, HOUR),
        (Some(CheckFailure::Unreachable), RETRY, HOUR),
        (Some(CheckFailure::Unusable), RETRY, HOUR),
        (refused(60), RETRY, HOUR),
        (refused(1800), HOUR / 2, HOUR),
        (refused(7200), 2 * HOUR, 2 * HOUR),
    ] {
        updates.ask(false);
        match failed {
            None => updates.answered(Checked::Unchanged, 1_000),
            Some(why) => updates.unanswered(why, 1_000),
        }
        assert!(!updates.due(1_000 + focus - 1), "{failed:?}");
        assert!(updates.due(1_000 + focus), "{failed:?}");
        assert!(!updates.due(0), "the clock was set back");
        assert_eq!(updates.next_ms(0), timer, "{failed:?}");
        assert_eq!(updates.next_ms(SHIFT_MS), timer + SHIFT_MS);
        for chance in [1, SHIFT_MS + 1, u64::MAX] {
            assert!((timer..=timer + SHIFT_MS).contains(&updates.next_ms(chance)));
        }
        assert_ne!(updates.next_ms(1), updates.next_ms(2), "apart from each other");
    }
}

/// AC-PKG-30: one check at a time, and the user who asks during one waits for its answer.
#[test]
fn a_check_that_runs_answers_whoever_asks() {
    let mut updates = started(Memory::default());
    assert!(updates.ask(false) && !updates.asked_by_hand());
    assert!(!updates.ask(true) && updates.asked_by_hand());
    assert!(
        !updates.ask(false) && updates.asked_by_hand(),
        "the clock does not take it back"
    );
    updates.unanswered(CheckFailure::Unreachable, 0);
    assert!(!updates.asked_by_hand());
    assert!(updates.ask(true) && !updates.ask(true), "a second click");
}

/// AC-PKG-30: the release a check need not read again, and what that it is still the latest means.
#[test]
fn an_unchanged_latest_release_keeps_what_is_known() {
    let mut old = started(Memory::default());
    assert_eq!(old.known(), Some(version(RUNNING)));
    old.listed_now(found(Some("0.1.0-alpha.4")));
    assert_eq!(old.known(), Some(version("0.1.0-alpha.4")));
    old.answered(Checked::Unchanged, 0);
    assert_eq!(old.offer(), Some(&release("0.1.0-alpha.4")));
    // Its own "In short" is missing after an update by hand: only the list has it.
    let mut updated = restarted(&old, "0.1.0-alpha.5");
    assert_eq!(updated.known(), None);
    updated.listed_now(found(None));
    assert_eq!(updated.known(), Some(version("0.1.0-alpha.5")));
}

/// AC-CONFIG-18: with the switch off a check by hand still finds and offers a release; turning it off once more
/// hides the notice, and the row goes on offering it.
#[test]
fn a_check_by_hand_works_with_the_switch_off() {
    let mut updates = started(Memory::default());
    updates.enable(false);
    assert!(updates.ask(true));
    updates.listed_now(found(Some("0.1.0-alpha.4")));
    assert!(updates.card().is_some());
    updates.enable(false);
    assert_eq!((updates.card(), updates.start()), (None, None));
    let row = updates.line(|_| "14:05".to_owned());
    assert_eq!(row.action, Some(Action::Update));
    assert_eq!(updates.start_by_hand(), Some(version("0.1.0-alpha.4")));
    assert_eq!(updates.card().unwrap().note.as_deref(), Some(DOWNLOADING));
}

/// AC-CONFIG-18: what the version's row says, from the start to an update.
#[test]
fn the_row_says_when_it_asked_and_what_came_out() {
    let mut updates = started(Memory::default());
    let row = |updates: &Updates| {
        let line = updates.line(|at| format!("[{at}]"));
        assert_eq!((line.version.as_str(), line.checks), (RUNNING, true));
        (line.about, line.action)
    };
    let says = |text: &str| (text.to_owned(), None);
    assert_eq!(row(&updates), says("Not checked since zookeepr started."));
    updates.ask(false);
    assert_eq!(row(&updates), says("Checking…"));
    updates.answered(Checked::Unchanged, 7);
    assert_eq!(row(&updates), says("zookeepr is up to date. Last checked: [7]."));
    for (why, text) in [
        (
            CheckFailure::Unreachable,
            "GitHub could not be reached. Is this computer online? Last tried: [9].",
        ),
        (
            CheckFailure::Refused { wait_s: 60 },
            "GitHub takes no more requests from this network until [60009]. Last tried: [9].",
        ),
        (
            CheckFailure::Unusable,
            "GitHub gave no usable answer. Try again later. Last tried: [9].",
        ),
        (
            CheckFailure::Local,
            "The check did not run. The log says why. Last tried: [9].",
        ),
    ] {
        updates.unanswered(why, 9);
        assert_eq!(row(&updates), says(text));
    }
    let offers = |text: &str| (text.to_owned(), Some(Action::Update));
    updates.answered(Checked::Listed(found(Some("0.1.0-alpha.4"))), 9);
    assert_eq!(row(&updates), offers("0.1.0-alpha.4 is available. Last checked: [9]."));
    updates.unanswered(CheckFailure::Unreachable, 9);
    assert_eq!(
        row(&updates),
        offers("0.1.0-alpha.4 is available. GitHub could not be reached. Is this computer online? Last tried: [9].")
    );
    updates.answered(Checked::Unchanged, 9);
    updates.start();
    assert_eq!(
        row(&updates),
        says("0.1.0-alpha.4 is available. Downloading… Last checked: [9].")
    );
    updates.stepped(Ok(()));
    assert_eq!(
        row(&updates),
        says("0.1.0-alpha.4 is available. Installing… Last checked: [9].")
    );
    updates.stepped(Err("no space left".into()));
    assert_eq!(
        row(&updates),
        offers("0.1.0-alpha.4 is available. The update failed, nothing was changed: no space left. Last checked: [9].")
    );
    // Withdrawn after that: nothing is left to say about it.
    updates.listed_now(found(None));
    assert_eq!(row(&updates), says("zookeepr is up to date. Last checked: [0]."));
}

/// Windows installs after the app quit: what failed there is told by the version that starts again.
#[test]
fn a_failure_after_the_quit_shows_at_the_next_start() {
    let mut old = started(Memory::default());
    old.listed_now(found(Some("0.1.0-alpha.4")));
    let again = |running: &str| {
        Updates::new(
            version(running),
            old.memory().clone(),
            true,
            true,
            Some("cannot replace it".into()),
        )
    };
    assert!(again(RUNNING).card().unwrap().failed);
    // The new version runs: only something after the swap failed, and nothing is left to update.
    assert!(!again("0.1.0-alpha.4").card().unwrap().failed);
    assert_eq!(*again("0.1.0-alpha.4").stage(), Stage::Idle);
}

/// AC-PKG-31: the new version ran for a moment, showed its news and asked what is newer, all of which `ui.json` has. Put
/// back, the old one still says why.
#[test]
fn a_new_version_that_ran_for_a_moment_leaves_the_failure_to_tell() {
    let mut old = started(Memory::default());
    old.listed_now(found(Some("0.1.0-alpha.4")));
    let mut new = restarted(&old, "0.1.0-alpha.4");
    new.card_opened();
    let running = |newer: Option<&str>| Answer {
        newer: newer.map(release),
        running: Some(release("0.1.0-alpha.4")),
    };
    new.listed_now(running(None));
    let back = |new: &Updates| {
        let memory = new.memory().clone();
        Updates::new(version(RUNNING), memory, true, true, Some("it ended".into()))
    };
    let card = back(&new).card().unwrap();
    assert!(card.failed && back(&new).unseen());
    assert_eq!(card.title, "zookeepr 0.1.0-alpha.4 is available");
    // The next release takes its place.
    new.listed_now(running(Some("0.1.0-alpha.5")));
    assert_eq!(new.offer(), Some(&release("0.1.0-alpha.5")));
    new.listed_now(running(None));
    assert_eq!(new.memory().offer, None, "withdrawn");
}

#[test]
fn an_installation_of_someone_else_gets_the_command() {
    let mut updates = Updates::new(version(RUNNING), Memory::default(), true, false, None);
    updates.listed_now(found(Some("0.1.0-alpha.4")));
    let card = updates.card().unwrap();
    assert_eq!((card.command, card.action), (Some(COMMAND), Some(Action::Copy)));
    assert_eq!(card.note.as_deref(), Some(BY_HAND));
    assert_eq!(updates.start(), None);
    let row = updates.line(|_| "14:05".to_owned());
    assert_eq!(
        (row.about, row.action),
        (
            format!("0.1.0-alpha.4 is available. {NOT_OURS} Last checked: 14:05."),
            Some(Action::Copy)
        )
    );
}

#[test]
fn the_switch_hides_the_offer_and_turning_it_on_asks() {
    let mut updates = started(Memory::default());
    updates.listed_now(found(Some("0.1.0-alpha.4")));
    assert!(!updates.enable(true), "it was on");
    assert!(!updates.enable(false));
    assert_eq!((updates.offer(), updates.card()), (None, None));
    assert_eq!(updates.start(), None);
    assert!(updates.enable(true));
    assert!(updates.offer().is_some());
    // Off at the start after an update: nothing will ask, so nothing is owed for later.
    let off = Updates::new(version("0.1.0-alpha.5"), updates.memory().clone(), false, true, None);
    assert_eq!(off.memory().seen, Some(version("0.1.0-alpha.5")));
}

/// With the check off there is no "In short" either, told before the update or not; turning it on later brings none back.
#[test]
fn the_switch_hides_the_news() {
    let mut old = started(Memory::default());
    old.listed_now(found(Some("0.1.0-alpha.4")));
    let updated = |enabled| Updates::new(version("0.1.0-alpha.4"), old.memory().clone(), enabled, true, None);
    let mut off = updated(false);
    assert_eq!((off.card(), off.unseen()), (None, false));
    assert_eq!(off.memory().seen, Some(version("0.1.0-alpha.4")));
    assert!(off.enable(true));
    assert_eq!(off.card(), None);

    // Turned off while they wait, or while the check that brings them runs.
    let mut waiting = updated(true);
    assert!(waiting.unseen());
    waiting.enable(false);
    assert_eq!((waiting.card(), waiting.unseen()), (None, false));
    assert!(!restarted(&waiting, "0.1.0-alpha.4").unseen());
    let mut asked = restarted(&old, "0.1.0-alpha.5");
    asked.enable(false);
    asked.listed_now(Answer {
        newer: None,
        running: Some(release("0.1.0-alpha.5")),
    });
    assert_eq!(asked.card(), None);
}

#[test]
fn only_what_our_installer_made_is_replaced() {
    let exe = Path::new("/home/a/.local/share/zookeepr/bin/zookeepr-app");
    let manifest = Path::new("/home/a/.local/share/zookeepr/.install-manifest");
    let ours = Installation::of(exe, false, |file| file == manifest).unwrap();
    assert_eq!(ours.target, Path::new("/home/a/.local/share"));
    assert_eq!(ours.app, exe);
    assert_eq!(ours.writes, [Path::new("/home/a/.local/share/zookeepr/bin")]);
    assert_eq!(Installation::of(exe, false, |_| false), None);
    // Where install.sh cannot put it again: another folder name, a system path.
    for other in ["/opt/zk/bin/zookeepr-app", "/usr/bin/zookeepr-app", "/zookeepr-app"] {
        assert_eq!(Installation::of(Path::new(other), false, |_| true), None, "{other}");
    }
    let exe = Path::new("/apps/zookeepr/zookeepr-app.exe");
    let options = Path::new("/apps/zookeepr/install-options.json");
    let ours = Installation::of(exe, true, |file| file == options).unwrap();
    assert_eq!(ours.target, Path::new("/apps/zookeepr"));
    assert_eq!(ours.writes, [Path::new("/apps"), Path::new("/apps/zookeepr")]);
    assert_eq!(Installation::of(exe, true, |_| false), None);
}

/// The installers leave the files [`Installation::of`] looks for.
#[test]
fn the_marker_files_are_the_installers() {
    let dist = |file: &str| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist").join(file);
        std::fs::read_to_string(path).unwrap()
    };
    assert!(dist("install.sh").contains(&format!("MANIFEST_NAME={MANIFEST_FILE}\n")));
    assert!(dist("install.ps1").contains(&format!("$OptionsFile = '{OPTIONS_FILE}'")));
}

#[test]
fn the_reason_is_the_installers_last_line() {
    let said = "install.sh: SHA256 ok\ninstall.sh: SHA256 mismatch for x\n\n";
    assert_eq!(reason(said).as_deref(), Some("SHA256 mismatch for x"));
    assert_eq!(
        reason("install.ps1: cannot replace it\r\n").as_deref(),
        Some("cannot replace it")
    );
    assert_eq!(reason("mv: no space left").as_deref(), Some("mv: no space left"));
    assert_eq!(reason(" \n"), None);
}

#[test]
fn a_quote_in_a_path_does_not_end_the_powershell_literal() {
    assert_eq!(ps_quote(r"C:\Users\Neil\x"), r"'C:\Users\Neil\x'");
    for quote in ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        assert_eq!(
            ps_quote(&format!("C:\\O{quote}Neil\\x")),
            format!("'C:\\O{quote}{quote}Neil\\x'")
        );
    }
}

/// AC-CLI-52: what an agent is told, and when it is asked for again.
#[test]
fn an_agent_is_told_the_last_answer_until_it_is_old() {
    let time = |at: u64| at.to_string();
    let told = |updates: &Updates| {
        let told = updates.told(time);
        (told.state, told.newest, told.checked_ms, told.reason.is_some())
    };
    let text = |version: &str| Some(version.to_owned());
    let mut updates = started(Memory::default());
    assert!(!updates.asking() && !updates.answers(0));
    assert_eq!(told(&updates), (UpdateState::Unknown, None, None, false));
    updates.unanswered(CheckFailure::Unreachable, 1_000);
    assert_eq!(told(&updates), (UpdateState::Unknown, None, Some(1_000), true));
    assert!(updates.answers(60_999) && !updates.answers(61_000));

    assert!(updates.ask(false) && updates.asking());
    updates.answered(Checked::Listed(found(None)), 100_000);
    assert!(!updates.asking());
    assert_eq!(
        told(&updates),
        (UpdateState::Current, text(RUNNING), Some(100_000), false)
    );

    updates.answered(Checked::Listed(found(Some("0.1.0-alpha.4"))), 200_000);
    updates.unanswered(CheckFailure::Refused { wait_s: 600 }, 300_000);
    let newer = (UpdateState::Newer, text("0.1.0-alpha.4"), Some(300_000), true);
    assert_eq!(told(&updates), newer);
    assert!(updates.answers(899_999), "GitHub still refuses");
    assert!(!updates.answers(300_000 + CHECK_EVERY_MS), "it takes requests again");
}
