use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, BlockKind, Completion, Reason, Shown, Word};
use zookeepr_proto::msg::AppView;

use super::{
    Event, MSG_MAX, Report, agent_gone, apply, came_back, forget_agent, lost, mark_unread, same_turn, sanitize, shown,
    unwritten, view, watched,
};

fn report(word: Option<Word>) -> Report<'static> {
    Report {
        word,
        kind: None,
        id: "",
        app: "",
        msg: "",
    }
}

/// Applies a root report of `word` from a harness that reports done, at t = 7.
fn feed(status: &mut AgentStatus, word: Option<Word>) -> bool {
    apply(status, Event::Report(report(word)), true, 7)
}

fn run(words: &[Word], reports_done: bool) -> AgentStatus {
    let mut status = AgentStatus::default();
    for word in words {
        apply(&mut status, Event::Report(report(Some(*word))), reports_done, 1);
    }
    status
}

fn seen(status: &mut AgentStatus) -> bool {
    apply(status, Event::Seen, true, 9)
}

#[test]
fn root_working_applies() {
    let mut status = AgentStatus::default();
    let working = Report {
        app: "claude-code",
        ..report(Some(Word::Working))
    };
    assert!(apply(&mut status, Event::Report(working), true, 5));
    assert_eq!(status.word, Some(Word::Working));
    assert_eq!(status.app.as_deref(), Some("claude-code"));
    assert_eq!((status.seq, status.completion_gen, status.since_ms), (1, 0, 5));
    assert_eq!(shown(&status), Some(Shown::Working));
    // A report without `app` keeps the known one.
    feed(&mut status, Some(Word::Working));
    assert_eq!(status.app.as_deref(), Some("claude-code"));
}

#[test]
fn child_id_records_ignored() {
    let mut status = run(&[Word::Working], true);
    let before = status.clone();
    for word in [Some(Word::Done), Some(Word::Blocked), None] {
        let child = Report {
            id: "sub1",
            ..report(word)
        };
        assert!(!apply(&mut status, Event::Report(child), true, 3));
        assert_eq!(status, before);
    }
    assert_eq!(shown(&status), Some(Shown::Working));
}

#[test]
fn root_clear_resets() {
    let mut status = run(&[Word::Working, Word::Done], true);
    assert!(feed(&mut status, None));
    assert_eq!(status.word, None);
    assert_eq!(status.last_reason, Some(Reason::Cleared));
    assert_eq!((status.seq, status.completion_gen), (3, 1));
    assert_eq!(shown(&status), None);
}

#[test]
fn exit_clears_working_blocked_keeps_done_error() {
    for word in [Word::Working, Word::Blocked] {
        let mut status = run(&[Word::Working, word], true);
        let r#gen = status.completion_gen;
        assert!(apply(&mut status, Event::Exited, true, 11));
        assert_eq!(status.word, None);
        assert_eq!(status.last_reason, Some(Reason::Exited));
        assert_eq!((status.completion_gen, status.seq, status.since_ms), (r#gen, 3, 11));
        assert_eq!(status.kind, None);
        assert_eq!(shown(&status), None);
    }
    for (word, display) in [
        (Word::Done, Shown::Done),
        (Word::Error, Shown::Blocked),
        (Word::Idle, Shown::Idle),
    ] {
        let mut status = run(&[Word::Working, word], true);
        let before = status.clone();
        assert!(!apply(&mut status, Event::Exited, true, 11));
        assert_eq!(status, before);
        assert_eq!(shown(&status), Some(display));
    }
    let mut none = AgentStatus::default();
    assert!(!apply(&mut none, Event::Exited, true, 11));
}

#[test]
fn osc133a_clears_working_blocked_only() {
    let mut status = run(&[Word::Working, Word::Blocked], true);
    status.msg = Some("Allow?".into());
    assert!(apply(&mut status, Event::PromptStart, true, 4));
    assert_eq!((status.word, status.msg.as_deref()), (None, None));
    assert_eq!(status.last_reason, Some(Reason::Cleared));
    assert_eq!(status.completion_gen, 0);
    for words in [
        &[Word::Working, Word::Done][..],
        &[Word::Working, Word::Error],
        &[Word::Idle],
    ] {
        let mut status = run(words, true);
        let before = status.clone();
        assert!(!apply(&mut status, Event::PromptStart, true, 4));
        assert_eq!(status, before);
    }
}

#[test]
fn completion_gen_only_on_results() {
    assert_eq!(run(&[Word::Working, Word::Done], true).completion_gen, 1);
    assert_eq!(run(&[Word::Working, Word::Error], true).completion_gen, 1);
    assert_eq!(
        run(&[Word::Working, Word::Blocked, Word::Working], true).completion_gen,
        0
    );
    let twice = run(&[Word::Working, Word::Done, Word::Done], true);
    assert_eq!((twice.completion_gen, twice.seq), (1, 3));
    assert_eq!(run(&[Word::Working, Word::Error, Word::Error], true).completion_gen, 1);
    assert_eq!(
        run(&[Word::Working, Word::Done, Word::Working, Word::Done], true).completion_gen,
        2
    );
    // A result changes its kind: error then done is two results.
    assert_eq!(run(&[Word::Error, Word::Done], true).completion_gen, 2);
    let blocked = run(&[Word::Working, Word::Blocked, Word::Blocked], true);
    assert_eq!(
        (blocked.completion_gen, blocked.last_reason),
        (0, Some(Reason::Blocked))
    );
}

#[test]
fn idle_after_working_per_harness_flag() {
    let interrupted = run(&[Word::Working, Word::Idle], true);
    assert_eq!(interrupted.last_reason, Some(Reason::Interrupted));
    assert_eq!((interrupted.completion_gen, interrupted.completion), (0, None));
    assert_eq!(shown(&interrupted), Some(Shown::Idle));
    let finished = run(&[Word::Working, Word::Idle], false);
    assert_eq!(finished.completion_gen, 1);
    assert_eq!(finished.completion, Some(Completion::IdleAfterWorking));
    assert_eq!(finished.last_reason, Some(Reason::Done));
    assert_eq!(shown(&finished), Some(Shown::Done));
    // Cancelling a permission prompt ends the turn the same way.
    assert_eq!(
        run(&[Word::Blocked, Word::Idle], true).last_reason,
        Some(Reason::Interrupted)
    );
    assert_eq!(run(&[Word::Blocked, Word::Idle], false).completion_gen, 1);
    for flag in [true, false] {
        let idle = run(&[Word::Idle, Word::Idle], flag);
        assert_eq!((idle.completion_gen, idle.last_reason), (0, None));
        assert_eq!(run(&[Word::Done, Word::Idle], flag).completion_gen, 1);
    }
    let mut done_idle = run(&[Word::Working, Word::Idle], false);
    seen(&mut done_idle);
    assert_eq!(shown(&done_idle), Some(Shown::Idle));
}

#[test]
fn blocked_seen_then_done_displays_done() {
    let mut status = run(&[Word::Working, Word::Blocked], true);
    seen(&mut status);
    assert_eq!(shown(&status), Some(Shown::Blocked));
    feed(&mut status, Some(Word::Done));
    assert_eq!((status.completion_gen, status.seen_gen), (1, 0));
    assert_eq!(shown(&status), Some(Shown::Done));
}

#[test]
fn display_mapping_table() {
    let words = [
        None,
        Some(Word::Idle),
        Some(Word::Working),
        Some(Word::Done),
        Some(Word::Blocked),
        Some(Word::Error),
    ];
    let completions = [
        None,
        Some(Completion::Done),
        Some(Completion::Error),
        Some(Completion::IdleAfterWorking),
    ];
    // What ended the latest turn; every reason but the first two came after its result.
    let reasons = [
        Some(Reason::Done),
        Some(Reason::Error),
        Some(Reason::Interrupted),
        Some(Reason::Blocked),
        Some(Reason::Cleared),
        Some(Reason::Exited),
        None,
    ];
    let of = |word, completion, last_reason, unseen| AgentStatus {
        word,
        completion,
        last_reason,
        completion_gen: 4,
        seen_gen: if unseen { 3 } else { 4 },
        ..AgentStatus::default()
    };
    for (word, completion) in words.into_iter().flat_map(|w| completions.map(|c| (w, c))) {
        for (reason, unseen) in reasons.into_iter().flat_map(|r| [(r, false), (r, true)]) {
            let status = of(word, completion, reason, unseen);
            let stands = matches!(reason, Some(Reason::Done | Reason::Error));
            let want = match word {
                None => None,
                Some(Word::Working) => Some(Shown::Working),
                Some(Word::Blocked) => Some(Shown::Blocked),
                Some(Word::Error) if unseen => Some(Shown::Blocked),
                Some(Word::Done) if unseen => Some(Shown::Done),
                Some(Word::Idle) if unseen && stands => match completion {
                    Some(Completion::Error) => Some(Shown::Blocked),
                    Some(_) => Some(Shown::Done),
                    None => Some(Shown::Idle),
                },
                Some(_) => Some(Shown::Idle),
            };
            let case = format!("{word:?} {completion:?} {reason:?} unseen={unseen}");
            assert_eq!(shown(&status), want, "{case}");
            let row = view(&status);
            assert_eq!(row.state, want);
            let failed = want == Some(Shown::Blocked) && word != Some(Word::Blocked);
            assert_eq!(row.error, failed, "{case}");
            assert_eq!(row.seen, !unseen);
            assert_eq!(row.status, status);
        }
    }
}

/// AC-AGENT-55: a harness that comes back in its tab reports `idle`: the result it left stays what the tab shows until it is
/// seen or the agent works again, and can be marked unread after.
#[test]
fn an_unseen_result_outlives_a_resume() {
    for (result, state, error) in [(Word::Done, Shown::Done, false), (Word::Error, Shown::Blocked, true)] {
        let mut status = AgentStatus::default();
        for (word, at) in [(Word::Working, 10), (result, 20)] {
            apply(&mut status, Event::Report(report(Some(word))), true, at);
        }
        // The core or the PC went down with it, and it came back twice.
        assert!(!apply(&mut status, Event::Exited, true, 30));
        for at in [40, 50] {
            apply(&mut status, Event::Report(report(Some(Word::Idle))), true, at);
            let row = view(&status);
            assert_eq!((row.state, row.error, row.seen), (Some(state), error, false));
            assert_eq!(
                (status.completion_gen, status.since_ms),
                (1, 20),
                "the same result, as old as it is"
            );
        }
        let mut works = status.clone();
        feed(&mut works, Some(Word::Working));
        assert_eq!(shown(&works), Some(Shown::Working));
        feed(&mut works, Some(Word::Idle));
        assert_eq!(
            shown(&works),
            Some(Shown::Idle),
            "interrupted since: the old result is over"
        );

        assert!(seen(&mut status));
        assert_eq!((shown(&status), view(&status).error), (Some(Shown::Idle), false));
        assert_eq!(mark_unread(&mut status), Some(true));
        assert_eq!((shown(&status), view(&status).error), (Some(state), error));
    }
}

/// AC-RESUME-30: a shell whose agent comes back keeps only a result nobody has seen.
#[test]
fn a_shells_agent_that_comes_back_keeps_an_unseen_result() {
    for words in [
        &[Word::Working, Word::Done][..],
        &[Word::Error],
        &[Word::Done, Word::Idle],
    ] {
        let mut status = run(words, true);
        let before = status.clone();
        came_back(&mut status, 50);
        assert_eq!(status, before, "{words:?}");
        seen(&mut status);
        came_back(&mut status, 50);
        assert_eq!((status.word, status.since_ms), (None, 50), "{words:?}: seen");
    }
    // A result cleared since is not shown any more, so nothing of it is kept.
    for words in [&[Word::Done, Word::Working, Word::Idle][..], &[Word::Idle]] {
        let mut status = run(words, true);
        came_back(&mut status, 50);
        assert_eq!(status.word, None, "{words:?}");
        assert!(view(&status).seen);
    }
}

#[test]
fn watched_needs_the_terminal_visible_in_a_focused_window() {
    let (t, other) = (TerminalId::from_u32(1), TerminalId::from_u32(2));
    let view = |visible, focused, shown: Option<&TerminalId>| AppView {
        visible,
        focused,
        selected_project: None,
        selected_worktree: None,
        visible_terminal: shown.cloned(),
    };
    assert!(watched(&view(true, true, Some(&t)), &t));
    assert!(!watched(&view(false, true, Some(&t)), &t));
    assert!(!watched(&view(true, false, Some(&t)), &t));
    assert!(!watched(&view(true, true, Some(&other)), &t));
    assert!(!watched(&view(true, true, None), &t));
}

#[test]
fn seen_logic() {
    let mut status = run(&[Word::Working, Word::Error], true);
    assert_eq!(shown(&status), Some(Shown::Blocked));
    assert!(seen(&mut status));
    assert_eq!((status.seen_gen, status.seq), (1, 3));
    assert_eq!(shown(&status), Some(Shown::Idle));
    // Seeing it again changes nothing.
    assert!(!seen(&mut status));
    assert_eq!(status.seq, 3);
    // Seen done becomes idle; a working or blocked record is unaffected by seen.
    let mut done = run(&[Word::Working, Word::Done], true);
    seen(&mut done);
    assert_eq!(shown(&done), Some(Shown::Idle));
    let mut working = run(&[Word::Working], true);
    assert!(!seen(&mut working));
}

/// Ported from herdr-app `src/model.rs` `finishes_you_did_not_watch_are_done_until_seen` (Apache-2.0), with the
/// D38 rule that `working → idle` from a harness that reports done is an interruption.
#[test]
fn herdr_finishes_are_done_until_seen() {
    let mut status = run(&[Word::Working, Word::Idle], false);
    assert_eq!(shown(&status), Some(Shown::Done));
    seen(&mut status);
    assert_eq!(shown(&status), Some(Shown::Idle));
    feed(&mut status, Some(Word::Working));
    feed(&mut status, Some(Word::Done));
    assert_eq!(shown(&status), Some(Shown::Done));
    feed(&mut status, Some(Word::Blocked));
    assert_eq!(shown(&status), Some(Shown::Blocked));
}

/// Ported from herdr-core `src/status.rs` `the_status_time_moves_only_when_the_word_changes` (Apache-2.0).
#[test]
fn since_moves_only_when_the_word_changes() {
    let mut status = AgentStatus::default();
    apply(&mut status, Event::Report(report(Some(Word::Working))), true, 10);
    apply(&mut status, Event::Report(report(Some(Word::Working))), true, 20);
    assert_eq!((status.since_ms, status.seq), (10, 2));
    apply(&mut status, Event::Report(report(Some(Word::Done))), true, 30);
    assert_eq!(status.since_ms, 30);
    // An interrupted turn, though the result before it is still unseen.
    for (word, at) in [(Word::Working, 40), (Word::Idle, 50)] {
        apply(&mut status, Event::Report(report(Some(word))), true, at);
        assert_eq!(status.since_ms, at, "{word:?}");
    }
}

#[test]
fn kind_and_msg_follow_the_latest_report() {
    let mut status = AgentStatus::default();
    let ask = Report {
        kind: Some(BlockKind::Permission),
        msg: "Allow Bash?",
        ..report(Some(Word::Blocked))
    };
    apply(&mut status, Event::Report(ask), true, 1);
    assert_eq!(
        (status.kind, status.msg.as_deref()),
        (Some(BlockKind::Permission), Some("Allow Bash?"))
    );
    // A kind outside blocked is dropped; an empty msg is none.
    let working = Report {
        kind: Some(BlockKind::Question),
        ..report(Some(Word::Working))
    };
    apply(&mut status, Event::Report(working), true, 1);
    assert_eq!((status.kind, status.msg), (None, None));
}

#[test]
fn msg_strips_bidi_invisible_controls() {
    let evil = "ok\u{202E}gpj.exe\u{200B}\u{2066}x\u{2069}\u{FEFF}\u{1B}[31m done";
    assert_eq!(sanitize(evil), "okgpj.exex[31m done");
    assert_eq!(sanitize("héllo 日本 🦓"), "héllo 日本 🦓");
    for c in [
        '\u{200B}', '\u{200F}', '\u{202A}', '\u{202E}', '\u{2060}', '\u{2066}', '\u{2069}', '\u{FEFF}', '\u{9F}', '\n',
    ] {
        assert_eq!(sanitize(&format!("a{c}b")), "ab", "{:X}", c as u32);
    }
    for c in [
        '\u{200A}', '\u{2010}', '\u{2029}', '\u{202F}', '\u{205F}', '\u{206A}', '\u{FEFE}', '\u{A0}',
    ] {
        let kept = format!("a{c}b");
        assert_eq!(sanitize(&kept), kept, "{:X}", c as u32);
    }
    let mut status = AgentStatus::default();
    let msg = Report {
        msg: "a\u{200B}b",
        ..report(Some(Word::Working))
    };
    apply(&mut status, Event::Report(msg), true, 1);
    assert_eq!(status.msg.as_deref(), Some("ab"));
}

#[test]
fn msg_truncated_on_char_boundary() {
    let long = "é".repeat(1500);
    let cut = sanitize(&long);
    assert!(cut.len() <= MSG_MAX && long.starts_with(&cut));
    assert_eq!(cut.len(), MSG_MAX);
    assert_eq!(sanitize(&"a".repeat(MSG_MAX + 1)).len(), MSG_MAX);
    let odd = format!("a{}", "é".repeat(1500));
    assert_eq!(sanitize(&odd).len(), MSG_MAX - 1);
    assert_eq!(sanitize(&"a".repeat(MSG_MAX)).len(), MSG_MAX);
}

#[test]
fn seq_counts_root_reports_only() {
    let mut status = AgentStatus::default();
    for n in 1..=4 {
        feed(&mut status, Some(Word::Working));
        let child = Report {
            id: "c",
            ..report(Some(Word::Done))
        };
        apply(&mut status, Event::Report(child), true, 1);
        assert_eq!(status.seq, n);
    }
}

#[test]
fn vt_reports_map_to_words() {
    use std::borrow::Cow;
    use zookeepr_vt::{ProgramStatus, StatusKind, StatusState};
    let cases = [
        (StatusState::Idle, Some(Word::Idle)),
        (StatusState::Working, Some(Word::Working)),
        (StatusState::Done, Some(Word::Done)),
        (StatusState::Blocked, Some(Word::Blocked)),
        (StatusState::Error, Some(Word::Error)),
        (StatusState::Clear, None),
    ];
    let kinds = [
        (None, None),
        (Some(StatusKind::Permission), Some(BlockKind::Permission)),
        (Some(StatusKind::Question), Some(BlockKind::Question)),
        (Some(StatusKind::Auth), Some(BlockKind::Auth)),
    ];
    for ((state, word), (kind, want)) in cases.into_iter().zip(kinds.into_iter().cycle()) {
        let vt = ProgramStatus {
            state,
            kind,
            progress: None,
            id: Cow::Borrowed("i"),
            app: Cow::Borrowed("pi"),
            title: Cow::Borrowed("t"),
            message: Cow::Borrowed("m"),
        };
        let got = Report::from_vt(&vt);
        assert_eq!(
            got,
            Report {
                word,
                kind: want,
                id: "i",
                app: "pi",
                msg: "m"
            }
        );
    }
}

#[test]
fn a_shell_tab_agent_is_gone_at_the_prompt_or_when_its_named_harness_no_longer_runs() {
    // AC-AGENT-48
    for (runs, names) in [(true, true), (false, false), (true, false), (false, true)] {
        assert!(agent_gone(true, runs, names), "{runs} {names}");
    }
    assert!(agent_gone(false, false, true));
    assert!(!agent_gone(false, true, true), "the harness runs again");
    assert!(
        !agent_gone(false, false, false),
        "an unknown program is gone only at the prompt"
    );
    assert!(!agent_gone(false, true, false));
}

#[test]
fn a_gone_agent_leaves_no_status_unless_a_turn_runs_or_a_result_is_unseen() {
    // AC-AGENT-48: idle, or a seen result, goes with every field a program reported; the counters stay.
    let mut idle = run(&[Word::Working, Word::Done], true);
    idle.app = Some("claude-code".into());
    idle.msg = Some("ready".into());
    seen(&mut idle);
    let before = idle.clone();
    assert!(forget_agent(&mut idle, 40));
    assert_eq!(
        (idle.word, idle.app.as_deref(), idle.msg.as_deref()),
        (None, None, None)
    );
    assert_eq!(
        (idle.last_reason, idle.since_ms, idle.seq),
        (Some(Reason::Cleared), 40, before.seq + 1)
    );
    assert_eq!(
        (idle.completion_gen, idle.seen_gen),
        (before.completion_gen, before.seen_gen)
    );
    assert_eq!(shown(&idle), None);
    // An app left from a cleared root goes too.
    let mut app_only = AgentStatus {
        app: Some("omp".into()),
        seq: 3,
        ..AgentStatus::default()
    };
    assert!(forget_agent(&mut app_only, 41));
    assert_eq!((app_only.app, app_only.seq), (None, 4));
    // Nothing reported: nothing changes (no status event per prompt).
    let mut empty = AgentStatus::default();
    assert!(!forget_agent(&mut empty, 42));
    assert_eq!(empty, AgentStatus::default());
    // A running turn and an unseen result stay (D39).
    for words in [
        &[Word::Working][..],
        &[Word::Blocked],
        &[Word::Working, Word::Done],
        &[Word::Error],
    ] {
        let mut status = run(words, true);
        let before = status.clone();
        assert!(!forget_agent(&mut status, 43), "{words:?}");
        assert_eq!(status, before);
    }
}

#[test]
fn a_program_lost_with_its_terminal_leaves_no_status_even_unseen() {
    // AC-RESUME-30: the fresh program starts with nothing to show; the counters stay monotonic.
    let mut done = run(&[Word::Working, Word::Done], true);
    done.app = Some("claude-code".into());
    let before = done.clone();
    assert!(lost(&mut done, 50));
    assert_eq!((done.word, done.app.as_deref(), done.since_ms), (None, None, 50));
    assert_eq!((done.seq, done.completion_gen, done.seen_gen), (before.seq + 1, 1, 1));
    assert_eq!(view(&done).state, None);
    assert!(view(&done).seen);
    // A seen idle record goes as well.
    let mut idle = run(&[Word::Idle], true);
    assert!(lost(&mut idle, 51));
    assert_eq!(idle.word, None);
    // An unseen result whose root was cleared since is seen now.
    let mut cleared = run(&[Word::Done], true);
    feed(&mut cleared, None);
    assert!(lost(&mut cleared, 52));
    assert_eq!((cleared.seen_gen, cleared.since_ms), (1, 52));
    // Nothing reported, nothing unseen: unchanged.
    let mut empty = AgentStatus::default();
    assert!(!lost(&mut empty, 53));
    assert_eq!(empty, AgentStatus::default());
}

#[test]
fn the_view_names_the_harness_of_the_reporting_program() {
    let harness = |app: Option<&str>| {
        let status = AgentStatus {
            app: app.map(str::to_owned),
            ..AgentStatus::default()
        };
        view(&status).status.harness
    };
    assert_eq!(harness(Some("claude-code")).as_deref(), Some("claude"));
    assert_eq!(harness(Some("oh-my-pi")).as_deref(), Some("omp"));
    assert_eq!(harness(Some("vim")), None);
    assert_eq!(harness(None), None);
}

#[test]
fn only_a_finished_seen_turn_can_be_marked_unread() {
    // AC-AGENT-50.
    for refused in [
        &[][..],
        &[Word::Working],
        &[Word::Blocked],
        &[Word::Idle],
        &[Word::Working, Word::Idle],
    ] {
        let mut status = run(refused, true);
        let before = status.clone();
        assert_eq!(mark_unread(&mut status), None, "{refused:?}");
        assert_eq!(status, before);
    }
    for (words, reports_done, state) in [
        (&[Word::Working, Word::Done][..], true, Shown::Done),
        (&[Word::Working, Word::Error], true, Shown::Blocked),
        (&[Word::Working, Word::Idle], false, Shown::Done),
    ] {
        let mut status = run(words, reports_done);
        seen(&mut status);
        assert_eq!(shown(&status), Some(Shown::Idle));
        let seq = status.seq;
        assert_eq!(mark_unread(&mut status), Some(true), "{words:?}");
        assert_eq!((shown(&status), status.seq), (Some(state), seq + 1));
        assert_eq!(mark_unread(&mut status), Some(false), "unseen already");
        assert!(seen(&mut status));
        assert_eq!(shown(&status), Some(Shown::Idle));
    }
}

#[test]
fn only_a_message_leaves_the_turn_as_it_was() {
    let says = |word, msg| {
        Event::Report(Report {
            msg,
            ..report(Some(word))
        })
    };
    let mut status = run(&[Word::Done, Word::Working], true);
    let before = status.clone();
    assert!(apply(&mut status, says(Word::Working, "Bash"), true, 50));
    assert_ne!(status, before);
    assert!(same_turn(&before, &status));
    // What a crash must not lose, one by one: the word, a result, whether it was seen, what it waits for.
    let change = |change: fn(&mut AgentStatus)| {
        let mut after = before.clone();
        change(&mut after);
        !same_turn(&before, &after)
    };
    assert!(change(|s| s.word = Some(Word::Idle)));
    assert!(change(|s| s.kind = Some(BlockKind::Question)));
    assert!(change(|s| s.app = Some("pi".to_owned())));
    assert!(change(|s| s.harness = Some("pi".to_owned())));
    assert!(change(|s| s.completion_gen += 1));
    assert!(change(|s| s.completion = Some(Completion::Error)));
    assert!(change(|s| s.seen_gen += 1));
    assert!(change(|s| s.last_reason = Some(Reason::Interrupted)));
    assert!(change(|s| s.since_ms += 1));
    assert!(change(|s| s.asked_first = true));
}

/// AC-AGENT-54: only an agent that never began a turn was never written to; one that asked something before the first counts.
#[test]
fn an_agent_nobody_wrote_to_has_only_rested_or_asked() {
    use Word::{Blocked, Done, Error, Idle, Working};
    for (words, want) in [
        (&[][..], false),
        (&[Idle], true),
        (&[Idle, Idle], true),
        (&[Blocked], false),
        (&[Blocked, Idle], true),
        (&[Blocked, Idle, Blocked, Blocked, Idle], true),
        (&[Idle, Blocked, Idle], true),
        (&[Working, Idle], false),
        (&[Idle, Working], false),
        (&[Idle, Working, Idle], false),
        (&[Idle, Working, Blocked, Idle], false),
        (&[Blocked, Idle, Working, Idle], false),
        (&[Blocked, Working, Blocked, Idle], false),
        (&[Blocked, Idle, Done, Idle], false),
        (&[Error, Idle], false),
    ] {
        let status = run(words, true);
        assert_eq!(unwritten(&status), want, "{words:?}");
        assert!(!view(&status).status.asked_first, "a client was told");
    }
    // What it was before its program cleared its record, or its tab was lost, is not known.
    let mut cleared = run(&[Blocked, Idle], true);
    feed(&mut cleared, None);
    feed(&mut cleared, Some(Idle));
    let mut replaced = run(&[Blocked, Idle], true);
    lost(&mut replaced, 9);
    feed(&mut replaced, Some(Idle));
    assert_eq!([unwritten(&cleared), unwritten(&replaced)], [false, false]);
}
