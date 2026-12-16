use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, BlockKind, Completion, Reason, Shown, Word};
use zookeepr_proto::msg::AppView;

use super::{Event, MSG_MAX, Report, apply, sanitize, shown, view, watched};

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
    for word in words {
        for completion in completions {
            for unseen in [false, true] {
                let status = AgentStatus {
                    word,
                    completion,
                    completion_gen: 4,
                    seen_gen: if unseen { 3 } else { 4 },
                    ..AgentStatus::default()
                };
                let want = match word {
                    None => None,
                    Some(Word::Working) => Some(Shown::Working),
                    Some(Word::Blocked) => Some(Shown::Blocked),
                    Some(Word::Error) if unseen => Some(Shown::Blocked),
                    Some(Word::Done) if unseen => Some(Shown::Done),
                    Some(Word::Idle) if unseen && completion == Some(Completion::IdleAfterWorking) => Some(Shown::Done),
                    Some(_) => Some(Shown::Idle),
                };
                assert_eq!(shown(&status), want, "{word:?} {completion:?} unseen={unseen}");
                let row = view(&status);
                assert_eq!(row.state, want);
                assert_eq!(row.error, unseen && word == Some(Word::Error), "{word:?}");
                assert_eq!(row.seen, !unseen);
                assert_eq!(row.status, status);
            }
        }
    }
}

#[test]
fn watched_needs_the_terminal_visible_in_a_focused_window() {
    let (t, other) = (TerminalId::from_u32(1), TerminalId::from_u32(2));
    let view = |visible, focused, shown: Option<&TerminalId>| AppView {
        visible,
        focused,
        selected_project: None,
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
