use zookeepr_vt::Hooks;

use super::*;
use crate::term::look::Look;

const T0: u64 = 1_000_000;

fn screen(bytes: &str) -> Terminal {
    let mut vt = Terminal::new(40, 8, Hooks::new()).unwrap();
    vt.write(bytes.as_bytes());
    vt
}

fn composer(around: &Around) -> Look {
    let rest: String = around.rest.iter().map(|cell| cell.text.as_str()).collect();
    match around.before.strip_prefix("> ") {
        Some("") if rest.is_empty() => Look::Empty,
        Some("") if rest == "hint" => Look::Hint,
        Some(_) => Look::Text,
        None => Look::Unknown,
    }
}

/// The user's `keys` at `now`, read by `reads` on the screen `vt`.
fn types(signals: &Signals, reads: Reads, vt: &Terminal, keys: &[u8], now: u64) {
    let mut state = signals.lock();
    state.reads(reads);
    let typed = state.line.read(keys);
    let begins = !state.line.begun();
    state.typed(typed, begins.then_some(vt), now);
}

/// The program answers with `bytes`.
fn draws(signals: &Signals, vt: &mut Terminal, bytes: &str, now: u64) {
    vt.write(bytes.as_bytes());
    signals.output(vt, bytes.as_bytes(), now);
}

fn held(signals: &Signals, vt: &Terminal, now: u64) -> bool {
    signals.lock().line_in_the_way(vt, Sender::Message, now)
}

const AGENT: Reads = Reads::Agent(Some(composer));

#[test]
fn an_agents_line_ends_once_its_composer_was_empty_for_a_while() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().works();
    assert!(!held(&signals, &vt, T0), "nothing was typed");
    types(&signals, AGENT, &vt, b"hi", T0);
    // It is slow: the composer still shows nothing of what he typed.
    assert!(held(&signals, &vt, T0 + 60_000));
    draws(&signals, &mut vt, "hi", T0 + 60_000);
    types(&signals, AGENT, &vt, b"\x03", T0 + 60_000);
    assert!(held(&signals, &vt, T0 + 90_000), "it stands there");
    draws(&signals, &mut vt, "\x1b[2D\x1b[K", T0 + 60_100);
    assert!(held(&signals, &vt, T0 + 60_000 + QUIET_MS - 1));
    assert_eq!(signals.lock().line_due(&vt), Some(T0 + 60_000 + QUIET_MS));
    // An agent at work draws all the time.
    draws(&signals, &mut vt, "", T0 + 60_000 + QUIET_MS);
    assert!(!held(&signals, &vt, T0 + 60_000 + QUIET_MS));
    assert!(!signals.begun());
}

/// An agent that stood still for a while writes something before it draws what he typed meanwhile.
#[test]
fn the_first_answer_shows_not_all_of_the_line_yet() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    types(&signals, AGENT, &vt, b"half", T0);
    let back = T0 + 8_000;
    draws(&signals, &mut vt, "\x1b[?2004h", back);
    assert!(held(&signals, &vt, back));
    draws(&signals, &mut vt, "half", back + 20);
    assert!(held(&signals, &vt, back + 60_000));
}

/// The app sends his own text by a click: he types no more.
#[test]
fn his_own_message_waits_for_no_quiet_time() {
    let (signals, vt) = (Signals::default(), screen("> "));
    types(&signals, AGENT, &vt, b"\x1b[A\x1b[B", T0);
    assert!(
        signals.lock().line_in_the_way(&screen("> x"), Sender::User, T0),
        "text of his"
    );
    assert!(!signals.lock().line_in_the_way(&vt, Sender::User, T0));
}

/// Where nobody knows the composer, the turn that Enter began proves that the line went.
#[test]
fn a_turn_behind_enter_ends_the_line() {
    let unknown = Reads::Agent(None);
    for (keys, begins, over) in [
        (&b"hi\r"[..], T0 + TURN_MS, true),
        (b"hi\r", T0 + TURN_MS + 1, false),
        (b"hi", T0, false),
        (b"hi\rmore", T0, false),
    ] {
        let (signals, vt) = (Signals::default(), screen("? "));
        types(&signals, unknown, &vt, keys, T0);
        assert!(held(&signals, &vt, T0 + 60_000), "{keys:?}");
        assert_eq!(signals.turn_began(begins), over, "{keys:?}");
        assert_eq!(held(&signals, &vt, T0 + 60_000), !over, "{keys:?}");
    }
}

/// An agent puts a queued message back by itself: that is his. What a command typed there is not.
#[test]
fn text_that_an_agent_put_back_holds() {
    let (signals, vt) = (Signals::default(), screen("> queued"));
    signals.lock().reads(AGENT);
    assert!(held(&signals, &vt, T0));
    signals.lock().typed_for = true;
    assert!(!held(&signals, &vt, T0));
}

/// A message to an agent that is still starting may stay in its input: the next one does not wait for it. Once the agent
/// took what a command typed, text there is the user's again; a menu holds either way.
#[test]
fn what_a_command_typed_is_not_the_users_until_it_was_taken() {
    let sent = |vt: &Terminal| {
        let signals = Signals::default();
        signals.lock().reads(AGENT);
        signals.lock().works();
        assert!(!held(&signals, vt, T0));
        let message = signals.lock().message(vt);
        signals.lock().message = message;
        signals.lock().typed_for = true;
        signals
    };
    let mut vt = screen("Starting");
    let signals = sent(&vt);
    draws(&signals, &mut vt, "\r\n> hello", T0);
    assert!(!held(&signals, &vt, T0));
    draws(&signals, &mut vt, "\r\nPick one:", T0);
    assert!(held(&signals, &vt, T0));
    signals.turn_began(T0);
    draws(&signals, &mut vt, "\r\n> his", T0);
    assert!(held(&signals, &vt, T0));

    let mut vt = screen("> ");
    let signals = sent(&vt);
    draws(&signals, &mut vt, "hello", T0);
    assert!(!held(&signals, &vt, T0));
    draws(&signals, &mut vt, "\x1b[5D\x1b[K", T0);
    draws(&signals, &mut vt, "stashed", T0);
    assert!(held(&signals, &vt, T0), "the agent put it back");
}

/// Where an agent's composer is known, a menu or a pager in its place reads no message. One that never looked as
/// expected is another version: nobody typed there, so messages go in. A hint may be the agent's.
#[test]
fn what_took_the_place_of_a_known_composer_holds() {
    let (signals, mut vt) = (Signals::default(), screen("Pick one:"));
    signals.lock().reads(AGENT);
    signals.lock().works();
    assert!(!held(&signals, &vt, T0), "never seen");
    draws(&signals, &mut vt, "\r\n> ", T0);
    assert!(!held(&signals, &vt, T0));
    draws(&signals, &mut vt, "\r\nPick one:", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    assert!(!signals.lock().line_in_the_way(&vt, Sender::Keys, T0), "keys pick one");
    draws(&signals, &mut vt, "\r\n> hint\x1b[4D", T0);
    assert!(!held(&signals, &vt, T0));
    draws(&signals, &mut vt, "\r\nPick one:", T0);
    assert!(held(&signals, &vt, T0));
    // Another program may show no composer at all.
    signals.mark(Mark::OutputStart, T0);
    assert!(!held(&signals, &vt, T0));
}

/// A question before the first composer is the user's: a message would answer it. A menu he opened later holds as before.
#[test]
fn a_question_of_a_starting_agent_takes_no_message() {
    let question = "Trust this folder?\r\n\u{276f} 1. Yes\r\n  2. No\r\nenter to select, esc to cancel";
    let (signals, mut vt) = (Signals::default(), screen(question));
    assert!(!signals.lock().asks(&vt), "no agent reads there");
    signals.lock().reads(AGENT);
    assert!(signals.lock().asks(&vt));
    signals.lock().reads(Reads::Agent(None));
    assert!(signals.lock().asks(&vt));
    signals.lock().reads(AGENT);
    draws(&signals, &mut vt, "\x1b[2J\x1b[H> ", T0);
    assert!(!signals.lock().asks(&vt));
    assert!(!signals.lock().starts(&vt, T0 + STOOD_MS));
    draws(&signals, &mut vt, &format!("\x1b[2J\x1b[H{question}"), T0);
    assert!(signals.lock().asks(&vt), "it still took no turn");
    types(&signals, AGENT, &vt, b"/model\r", T0);
    assert!(!signals.lock().asks(&vt) && held(&signals, &vt, T0), "a menu of his");
}

/// Pi trusted a folder by what was typed before it asked, and Claude ended (tried, 2026-12-30).
#[test]
fn a_message_waits_until_the_agent_has_started() {
    let starts = |signals: &Signals, vt: &Terminal, now| signals.lock().starts(vt, now);
    let (signals, mut vt) = (Signals::default(), screen(""));
    signals.lock().reads(AGENT);
    draws(&signals, &mut vt, "\x1b[c", T0);
    assert!(starts(&signals, &vt, T0 + 60_000), "it has drawn nothing yet");
    assert_eq!(signals.lock().line_due(&vt), None);
    draws(&signals, &mut vt, "Loading", T0);
    assert!(starts(&signals, &vt, T0 + START_MS - 1));
    assert_eq!(signals.lock().line_due(&vt), Some(T0 + START_MS));
    // Codex draws its composer first, and 50 ms later its question.
    draws(&signals, &mut vt, "\r\n> ", T0 + 10);
    assert!(starts(&signals, &vt, T0 + 10));
    draws(&signals, &mut vt, "\r\n\u{276f} 1. Yes\r\n  2. No\r\n", T0 + 60);
    assert!(signals.lock().asks(&vt) && starts(&signals, &vt, T0 + 60 + STOOD_MS));
    // It counts once it has stood, though the agent writes something else meanwhile.
    let stands = T0 + 7_000;
    draws(&signals, &mut vt, "\x1b[2J\x1b[H> ", stands);
    draws(&signals, &mut vt, "\x1b7\x1b[5;1Htip\x1b8", stands + 500);
    assert_eq!(signals.lock().line_due(&vt), Some(stands + STOOD_MS));
    assert!(starts(&signals, &vt, stands + STOOD_MS - 1) && !starts(&signals, &vt, stands + STOOD_MS));
    // Of one with a composer that zookeepr does not know, that it is still, or takes a turn.
    let (signals, mut vt) = (Signals::default(), screen(""));
    signals.lock().reads(AGENT);
    draws(&signals, &mut vt, "Ask me", T0);
    assert!(!starts(&signals, &vt, T0 + START_MS));
    draws(&signals, &mut vt, "Working", T0 + START_MS);
    assert!(!starts(&signals, &vt, T0 + START_MS), "it stays started");
    signals.mark(Mark::OutputStart, T0 + START_MS);
    assert!(starts(&signals, &vt, T0 + START_MS), "another one");
    // One question may follow another: that it asks is no turn.
    signals.turn_began(T0 + START_MS);
    assert!(starts(&signals, &vt, T0 + START_MS));
    signals.lock().works();
    assert!(!starts(&signals, &vt, T0 + START_MS));
    // Those before this core, and programs that are none.
    let signals = Signals::default();
    signals.restore(&vt, AGENT, Some(false), false);
    assert!(!starts(&signals, &vt, T0));
    assert!(!starts(&Signals::default(), &vt, T0));
}

/// The text of a message and its Enter are two keys, and each is looked at right before it goes.
#[test]
fn no_part_of_a_message_goes_to_a_question() {
    const QUESTION: &str = "\x1b[2J\x1b[HTrust this folder?\r\n\u{276f} 1. Yes\r\n  2. No\r\n";
    let may = |signals: &Signals, vt: &Terminal, late| {
        let mut state = signals.lock();
        (state.may(vt, false, late), state.may(vt, true, late))
    };
    let known = |bytes: &str| {
        let (signals, vt) = (Signals::default(), screen(bytes));
        signals.lock().reads(AGENT);
        signals.lock().works();
        signals.lock().enters(&vt, "hello");
        assert!(!held(&signals, &vt, T0));
        (signals, vt)
    };
    let (signals, mut vt) = known("> ");
    // Its text is not there yet: the Enter waits for it, for a while.
    assert_eq!(may(&signals, &vt, false), (May::Go, May::Later));
    assert_eq!(may(&signals, &vt, true), (May::Go, May::Go));
    draws(&signals, &mut vt, "hello", T0);
    assert_eq!(may(&signals, &vt, false), (May::Go, May::Go));
    // Half a frame, or none of the composer, may be followed by the rest.
    draws(&signals, &mut vt, "\x1b[?2026h\x1b[2J", T0);
    assert_eq!(may(&signals, &vt, false), (May::Later, May::Later));
    draws(&signals, &mut vt, "\x1b[?2026l", T0);
    assert_eq!(may(&signals, &vt, false), (May::Later, May::Later));
    assert_eq!(may(&signals, &vt, true), (May::Stop, May::Stop));
    // Before its first turn, a question stops it at once.
    let signals = Signals::default();
    signals.lock().reads(AGENT);
    draws(&signals, &mut vt, "\x1b[H> ", T0);
    assert!(!signals.lock().starts(&vt, T0 + STOOD_MS));
    draws(&signals, &mut vt, QUESTION, T0 + STOOD_MS);
    assert_eq!(may(&signals, &vt, false), (May::Stop, May::Stop));
    // Where the composer is not known only a question does, and none after a turn or his word.
    for past in [false, true] {
        let signals = Signals::default();
        signals.lock().reads(Reads::Agent(None));
        draws(&signals, &mut vt, "\x1b[2J\x1b[HAsk me", T0);
        assert_eq!(may(&signals, &vt, false), (May::Go, May::Go));
        if past {
            signals.lock().line_empty(&vt, T0);
        }
        draws(&signals, &mut vt, QUESTION, T0);
        let want = if past { May::Go } else { May::Stop };
        assert_eq!(may(&signals, &vt, false), (want, want));
        assert_eq!(signals.lock().asks(&vt), !past);
    }
    // What is no agent has no composer.
    assert_eq!(may(&Signals::default(), &vt, false), (May::Go, May::Go));
}

/// Between the start and the end of a frame the screen shows neither the last one nor the next.
#[test]
fn half_a_frame_proves_nothing() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    types(&signals, AGENT, &vt, b"hi\x01", T0);
    draws(&signals, &mut vt, "hi", T0);
    draws(&signals, &mut vt, "\x1b[?2026h\r\x1b[K> ", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    draws(&signals, &mut vt, "\x1b[?2026l", T0);
    assert!(!held(&signals, &vt, T0 + 60_000));
}

#[test]
fn an_agent_took_a_message_once_it_left_the_composer() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    let message = signals.lock().message(&vt);
    assert_eq!(message, Some(Message::Typed));
    signals.lock().message = message;
    draws(&signals, &mut vt, "", T0);
    assert_eq!(signals.lock().message, Some(Message::Typed), "not seen yet");
    draws(&signals, &mut vt, "hello", T0);
    assert_eq!(signals.lock().message, Some(Message::Shown));
    draws(&signals, &mut vt, "\x1b[5D\x1b[K", T0);
    assert_eq!(signals.lock().message, Some(Message::Taken));
    // Behind text that stood there, nobody can tell.
    assert_eq!(signals.lock().message(&screen("> old")), None);
}

/// What was shown and is not to be seen any more may have been taken or not.
#[test]
fn a_message_stands_only_where_text_is_seen() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    signals.lock().message = Some(Message::Typed);
    signals.lock().works();
    let fate = |vt: &Terminal| signals.lock().fate(vt, false);
    signals.lock().enters(&vt, "hello you");
    assert_eq!(fate(&vt), Some(Fate::Unseen));
    assert_eq!(fate(&screen("said: hello\r\n you\r\n> ")), Some(Fate::Elsewhere));
    draws(&signals, &mut vt, "hello you", T0);
    assert_eq!(fate(&vt), Some(Fate::Stands));
    draws(&signals, &mut vt, "\r\nUpdating…", T0);
    assert_eq!(signals.lock().message, Some(Message::Shown));
    assert_eq!(fate(&vt), Some(Fate::Gone));
}

/// Codex takes a message while it still starts, asks whether it may trust the folder, and has the text back in its composer
/// after that.
#[test]
fn a_first_question_behind_a_message_is_told() {
    let (signals, vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    assert_eq!(signals.lock().fate(&vt, true), None, "none is followed");
    signals.lock().message = Some(Message::Taken);
    assert!(signals.lock().is_first());
    assert_eq!(signals.lock().fate(&vt, false), Some(Fate::Taken));
    assert_eq!(signals.lock().fate(&vt, true), Some(Fate::Asked));
    let question = screen("\u{276f} 1. Yes\r\n  2. No\r\n");
    assert_eq!(signals.lock().fate(&question, false), Some(Fate::Asked));
    signals.lock().works();
    assert!(!signals.lock().is_first());
    assert_eq!(signals.lock().fate(&vt, true), Some(Fate::Taken));
}

/// A shell reads what comes behind a bare Esc as the rest of one key.
#[test]
fn a_bare_escape_is_followed_by_no_message() {
    let (signals, vt) = (Signals::default(), screen("$ "));
    types(&signals, Reads::Program, &vt, b"\x1b", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    types(&signals, Reads::Program, &vt, b"\x7f", T0 + 60_000);
    assert!(held(&signals, &vt, T0 + 60_000 + QUIET_MS - 1));
    assert!(!held(&signals, &vt, T0 + 60_000 + QUIET_MS));
}

/// A program that still prints may be about to draw the rest of a prompt.
#[test]
fn a_programs_prompt_counts_once_its_output_rests() {
    let (signals, mut vt) = (Signals::default(), screen("$ "));
    types(&signals, Reads::Program, &vt, b"ls\r", T0);
    draws(&signals, &mut vt, "ls\r\n", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    draws(&signals, &mut vt, "$ ", T0 + 60_000);
    assert!(held(&signals, &vt, T0 + 60_000 + QUIET_MS - 1));
    assert!(!held(&signals, &vt, T0 + 60_000 + QUIET_MS));
}

/// Behind his Enter the prompt may name another directory, or be another shell's behind a password. While it has not
/// answered the Enter, or he typed on, it is none.
#[test]
fn another_prompt_behind_enter_ends_the_line() {
    for (prompt, keys, answer, over) in [
        ("me@srv:~$ ", "cd sub\r", "cd sub\r\nme@srv:~/sub$ ", true),
        ("me@srv's password: ", "secret\r", "\r\nWelcome\r\nme@srv:~$ ", true),
        // What is typed blind is nowhere to be seen.
        ("me@srv's password: ", "secret", "", false),
        (
            "me@srv's password: ",
            "secret\r",
            "\r\nPermission denied\r\nme@srv's password: ",
            false,
        ),
        ("me@srv:~$ ", "for\r", "for\r\n> ", false),
        ("me@srv:~$ ", "cd sub\rls", "cd sub\r\nme@srv:~/sub$ ", false),
    ] {
        let (signals, mut vt) = (Signals::default(), screen(prompt));
        types(&signals, Reads::Program, &vt, keys.as_bytes(), T0);
        assert!(held(&signals, &vt, T0 + 60_000), "{keys:?}: before it answers");
        draws(&signals, &mut vt, answer, T0);
        assert_eq!(held(&signals, &vt, T0 + 60_000), !over, "{keys:?} {answer:?}");
    }
}

/// Alpha 6 left the rows without marks: the shell that nothing runs in is at its prompt.
#[test]
fn a_shell_of_an_earlier_core_is_at_its_prompt() {
    let marked = "\x1b]133;A\x07$ \x1b]133;B\x07";
    let cases = [
        ("$ ", true, true),
        ("$ sleep 9\r\n", false, false),
        (marked, false, true),
        (&format!("{marked}x\r\n\x1b]133;C\x07out\r\n"), true, false),
    ];
    for (bytes, shell_waits, idle) in cases {
        let signals = Signals::default();
        signals.restore(&screen(bytes), Reads::Program, None, shell_waits);
        assert_eq!(signals.lock().commands.at_prompt(), idle, "{bytes:?}");
        assert!(!signals.begun(), "{bytes:?}");
    }
    for (left, begun) in [(None, true), (Some(true), true), (Some(false), false)] {
        let signals = Signals::default();
        signals.restore(&screen(&format!("{marked}half")), Reads::Program, left, true);
        assert_eq!(
            signals.begun(),
            begun,
            "{left:?}: a core that crashed left no word of it"
        );
    }
}

/// A core that did not know, or crashed, says nothing of a draft in an agent's composer: only an empty one has none.
#[test]
fn an_agents_draft_without_a_word_of_it_is_the_users() {
    for (bytes, begun) in [
        ("> ", false),
        ("> half", true),
        ("> hint\x1b[4D", true),
        ("Pick one:", true),
    ] {
        let signals = Signals::default();
        signals.restore(&screen(bytes), AGENT, None, false);
        assert_eq!(signals.begun(), begun, "{bytes:?}");
        let signals = Signals::default();
        signals.restore(&screen(bytes), AGENT, Some(false), false);
        assert!(!signals.begun(), "{bytes:?}: the core before saw all his keys");
    }
    // Behind the question the composer comes back empty: there was none.
    let (signals, mut vt) = (Signals::default(), screen("Pick one:"));
    signals.restore(&vt, AGENT, None, false);
    assert!(held(&signals, &vt, T0));
    draws(&signals, &mut vt, "\r\n> ", T0);
    assert!(!held(&signals, &vt, T0));
}

/// The core before said that a line of his is there: a composer that shows none is not believed.
#[test]
fn a_line_taken_over_is_there_until_it_was_seen_to_go() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.restore(&vt, AGENT, Some(true), false);
    assert!(held(&signals, &vt, T0));
    draws(&signals, &mut vt, "half", T0);
    draws(&signals, &mut vt, "\x1b[4D\x1b[K", T0);
    assert!(!held(&signals, &vt, T0));
}

/// At a prompt a shell marked, its marks say what is typed text: wherever the cursor is, and though the prompt changed.
#[test]
fn a_marked_input_area_is_believed() {
    let (signals, mut vt) = (Signals::default(), screen("\x1b]133;A\x07$ \x1b]133;B\x07"));
    signals.mark(Mark::PromptStart, T0);
    signals.mark(Mark::InputStart, T0);
    types(&signals, Reads::Program, &vt, b"half\x01", T0);
    draws(&signals, &mut vt, "half\x1b[4D", T0);
    assert!(held(&signals, &vt, T0 + 60_000), "behind the cursor");
    draws(&signals, &mut vt, "\r\n\x1b]133;A\x07other $ \x1b]133;B\x07", T0);
    assert!(!held(&signals, &vt, T0 + 60_000));
    // The marks of a shell that is not at its prompt are old ones.
    types(&signals, Reads::Program, &vt, b"x\r", T0);
    signals.mark(Mark::OutputStart, T0);
    assert!(!signals.begun(), "a command took the line");
    types(&signals, Reads::Program, &vt, b"y", T0);
    assert!(held(&signals, &vt, T0 + 60_000), "a command runs");
    // A shell inside it marks no input.
    signals.mark(Mark::PromptStart, T0);
    assert!(held(&signals, &vt, T0 + 60_000));
}

/// A shell that loads plugins, or looks for a completion, reads nothing behind its prompt: what he types is not there
/// yet, and the prompt itself is no answer to what he typed before it.
#[test]
fn a_marked_prompt_that_reads_nothing_yet_is_not_believed() {
    let prompt = "\x1b]133;A\x07$ \x1b]133;B\x07";
    let draws_prompt = |signals: &Signals, vt: &mut Terminal| {
        signals.mark(Mark::PromptStart, T0);
        signals.mark(Mark::InputStart, T0);
        draws(signals, vt, &format!("\r\n{prompt}"), T0);
    };
    let (signals, mut vt) = (Signals::default(), screen(""));
    types(&signals, Reads::Program, &vt, b"half", T0);
    draws_prompt(&signals, &mut vt);
    assert!(held(&signals, &vt, T0 + 60_000));
    types(&signals, Reads::Program, &vt, b"text", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    // It took them, and he took them back, all in one piece of output.
    types(&signals, Reads::Program, &vt, b"\x15", T0);
    draws(&signals, &mut vt, "halftext\x1b[8D\x1b[K", T0);
    assert!(!held(&signals, &vt, T0 + 60_000));
    // Behind his Enter a prompt is one, whatever became of the line.
    types(&signals, Reads::Program, &vt, b"#\r", T0);
    draws_prompt(&signals, &mut vt);
    assert!(!held(&signals, &vt, T0 + 60_000));
}

/// Typed ahead, and never shown: thrown away at the next prompt it is gone.
#[test]
fn a_line_typed_ahead_goes_with_ctrl_c() {
    let prompt = "\x1b]133;A\x07$ \x1b]133;B\x07";
    let (signals, mut vt) = (Signals::default(), screen(prompt));
    let prompts = || {
        signals.mark(Mark::PromptStart, T0);
        signals.mark(Mark::InputStart, T0);
    };
    prompts();
    types(&signals, Reads::Program, &vt, b"sleep 1\rhalf", T0);
    signals.mark(Mark::OutputStart, T0);
    draws(&signals, &mut vt, "sleep 1\r\n", T0);
    signals.mark(Mark::CommandEnd { exit_code: Some(0) }, T0);
    prompts();
    draws(&signals, &mut vt, prompt, T0);
    assert!(held(&signals, &vt, T0 + 60_000), "it may draw it yet");
    types(&signals, Reads::Program, &vt, b"\x03", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    prompts();
    draws(&signals, &mut vt, &format!("^C\r\n{prompt}"), T0);
    assert!(!held(&signals, &vt, T0 + 60_000));
}

fn waits_for(signals: &Arc<Signals>, vt: &Terminal, text: &str) -> Watching {
    signals.watch_text(vt, text, T0)
}

fn sends(signals: &Signals, vt: &mut Terminal, text: &str) {
    let mut state = signals.lock();
    state.commands.submitted(T0, true);
    state.enters(vt, text);
}

/// `terminal wait --for` finds what the last send wrote, not what stood there before: whatever stands behind the line
/// that was sent, and wherever the screen went.
#[test]
fn a_text_from_before_the_send_does_not_count() {
    let old = "$ make\r\nDone\r\n$ ";
    for (echo, after, found) in [
        // With a prompt on the right, a clock in it.
        ("make\x1b[33G12:01:07\r\n", "", false),
        ("make\x1b[33G12:01:07\r\n", "Done\r\n$ ", true),
        ("\x1b[H\x1b[2Jmake\r\n", "", false),
        ("\x1b[H\x1b[2Jmake\r\n", "Done", true),
        ("make\r\n", "\x1b[?1049h\x1b[Hmenu", false),
        ("make\r\n", "\x1b[?1049h\x1b[HDone", true),
        // Drawn with moves of the cursor, and scrolled away in one go.
        ("make\r\n", "D\x1b[2Ce\x1b[3Don", true),
        ("make\r\n", &format!("Done{}", "\r\n".repeat(30)), true),
    ] {
        for early in [true, false] {
            let (signals, mut vt) = (Arc::new(Signals::default()), screen(old));
            sends(&signals, &mut vt, "make");
            let begun = early.then(|| waits_for(&signals, &vt, "Done"));
            draws(&signals, &mut vt, echo, T0);
            draws(&signals, &mut vt, after, T0);
            let wait = begun.unwrap_or_else(|| waits_for(&signals, &vt, "Done"));
            assert_eq!(wait.found(), found, "{echo:?} {after:?}, early {early}");
        }
    }
}

/// The text waited for may be all that was sent: shown back it does not count, said by the program it does, also where the
/// line that was sent has scrolled away.
#[test]
fn what_was_sent_counts_once_the_program_says_it() {
    let rows = "\r\n".repeat(20);
    let (signals, mut vt) = (Arc::new(Signals::default()), screen("$ "));
    sends(&signals, &mut vt, "Done");
    let wait = waits_for(&signals, &vt, "Done");
    draws(&signals, &mut vt, "Done\r\n", T0);
    draws(&signals, &mut vt, &rows, T0);
    assert!(!wait.found());
    draws(&signals, &mut vt, "Done\r\n", T0);
    assert!(wait.found());
    // What was sent, said by the program behind the text waited for.
    let (signals, mut vt) = (Arc::new(Signals::default()), screen("$ "));
    sends(&signals, &mut vt, "make # Done");
    let wait = waits_for(&signals, &vt, "Done");
    draws(&signals, &mut vt, "make # Done\r\n", T0);
    draws(&signals, &mut vt, &rows, T0);
    assert!(!wait.found());
    draws(&signals, &mut vt, "Done: make # Done\r\n", T0);
    assert!(wait.found());
}

/// Before the command starts, a shell may show an old one behind what was typed (fish, zsh with autosuggestions).
#[test]
fn a_shells_suggestion_is_no_output() {
    let prompt = "\x1b]133;A\x07$ \x1b]133;B\x07";
    let (signals, mut vt) = (Arc::new(Signals::default()), screen(prompt));
    let mark = |mark| signals.mark(mark, T0);
    mark(Mark::PromptStart);
    mark(Mark::InputStart);
    mark(Mark::OutputStart);
    mark(Mark::CommandEnd { exit_code: Some(0) });
    mark(Mark::PromptStart);
    mark(Mark::InputStart);
    sends(&signals, &mut vt, "make");
    draws(&signals, &mut vt, "make\x1b[2m && echo Done\x1b[0m\x1b[13D", T0);
    let wait = waits_for(&signals, &vt, "Done");
    assert_eq!(wait.look(&vt, T0), None);
    draws(&signals, &mut vt, "\x1b[K\r\n", T0);
    assert!(!wait.found());
    mark(Mark::OutputStart);
    draws(&signals, &mut vt, "\x1b]133;C\x07cc\r\n", T0);
    assert!(!wait.found());
    draws(&signals, &mut vt, "Done\r\n", T0);
    assert!(wait.found());
}

/// cmd never says that a command starts: a moment behind the Enter its screen counts.
#[test]
fn a_shell_that_marks_no_start_is_waited_for_a_moment() {
    let (signals, mut vt) = (Arc::new(Signals::default()), screen("C:\\>"));
    signals.mark(Mark::PromptStart, T0);
    signals.mark(Mark::InputStart, T0);
    sends(&signals, &mut vt, "run");
    draws(&signals, &mut vt, "run\r\nready\r\n", T0);
    let wait = waits_for(&signals, &vt, "ready");
    let again = wait.look(&vt, T0).unwrap();
    assert!(!wait.found() && again > T0);
    assert_eq!(wait.look(&vt, again), None);
    assert!(wait.found());
}

/// A shell that swallowed the Ctrl+C behind his Esc still takes a message for commands: that his line is empty is no
/// longer believed, and the key is pressed again. Once he types, his word does again.
#[test]
fn a_swallowed_ctrl_c_is_pressed_again() {
    let prompt = "\x1b]133;A\x07$ \x1b]133;B\x07";
    let (signals, mut vt) = (Signals::default(), screen(prompt));
    signals.mark(Mark::PromptStart, T0);
    signals.mark(Mark::InputStart, T0);
    types(&signals, Reads::Program, &vt, b"\x1b", T0);
    let says = |vt: &Terminal| signals.lock().line_empty(vt, T0);
    assert_eq!(says(&vt), Some(&b"\x03"[..]));
    draws(&signals, &mut vt, "^C\x1b[2D", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    assert_eq!(says(&vt), Some(&b"\x03"[..]));
    assert!(held(&signals, &vt, T0 + 60_000));
    draws(&signals, &mut vt, &format!("\r\n{prompt}"), T0);
    assert!(!held(&signals, &vt, T0 + 60_000));

    types(&signals, Reads::Program, &vt, b"\x1b", T0);
    assert_eq!(says(&vt), Some(&b"\x03"[..]));
    types(&signals, Reads::Program, &vt, b"x", T0);
    draws(&signals, &mut vt, "x", T0);
    assert_eq!(says(&vt), Some(&b""[..]));
}

#[test]
fn the_user_says_that_nothing_is_there() {
    let (signals, vt) = (Signals::default(), screen("> half"));
    types(&signals, AGENT, &vt, b"half", T0);
    assert!(held(&signals, &vt, T0 + 60_000));
    assert!(signals.lock().line_empty(&vt, T0).is_some());
    assert!(!held(&signals, &vt, T0), "whatever the screen shows");
}

/// AC-NOTIF-23: a prompt drawn anew behind its mark, or one on the right, is no part of what the shell says it runs; nor
/// does the mark that a prompt theme writes beside it begin another command.
#[test]
fn a_shell_that_says_its_command_is_believed() {
    let drawn = "\x1b]133;A\x07\x1b]133;B\x07T> KEY=hidden make  12:00\r\n\x1b]133;C\x07";
    let (signals, mut vt) = (Arc::new(Signals::default()), screen(drawn));
    let mark = |mark, at| signals.mark(mark, at);
    mark(Mark::PromptStart, T0);
    mark(Mark::InputStart, T0);
    mark(Mark::OutputStart, T0);
    draws(&signals, &mut vt, "a\r\n", T0);
    mark(Mark::OutputStart, T0 + 1);
    signals.runs("KEY=hidden make");
    draws(&signals, &mut vt, "b\r\n", T0);
    mark(Mark::OutputStart, T0 + 2);
    mark(Mark::CommandEnd { exit_code: Some(0) }, T0 + 60_000);
    let ran = signals.ran().unwrap();
    assert_eq!((ran.command.as_deref(), ran.ms), (Some("make"), 60_000));
}
