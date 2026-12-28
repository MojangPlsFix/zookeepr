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
    around.behind("> ", around.rest.is_empty())
}

/// The user's `keys` at `now`, read by `reads` on the screen `vt`.
fn types(signals: &Signals, reads: Reads, vt: &Terminal, keys: &[u8], now: u64) {
    let mut state = signals.lock();
    state.reads = reads;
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
    signals.lock().line_in_the_way(vt, false, now)
}

const AGENT: Reads = Reads::Agent(Some(composer));

#[test]
fn an_agents_line_ends_once_its_composer_was_empty_for_a_while() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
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

/// The app sends his own text by a click: he types no more.
#[test]
fn his_own_message_waits_for_no_quiet_time() {
    let (signals, vt) = (Signals::default(), screen("> "));
    types(&signals, AGENT, &vt, b"\x1b[A\x1b[B", T0);
    assert!(signals.lock().line_in_the_way(&screen("> x"), true, T0), "text of his");
    assert!(!signals.lock().line_in_the_way(&vt, true, T0));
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
    signals.lock().reads = AGENT;
    assert!(held(&signals, &vt, T0));
    signals.lock().typed_for = true;
    assert!(!held(&signals, &vt, T0));
}

#[test]
fn an_agent_took_a_message_once_it_left_the_composer() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads = AGENT;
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
        signals.restore(&screen(bytes), Reads::Program, false, shell_waits);
        assert_eq!(signals.lock().commands.at_prompt(), idle, "{bytes:?}");
        assert!(!signals.begun(), "{bytes:?}");
    }
    let signals = Signals::default();
    signals.restore(&screen(&format!("{marked}half")), Reads::Program, false, true);
    assert!(signals.begun(), "a core that crashed left no word of it");
}

/// The core before said that a line of his is there: a composer that shows none is not believed.
#[test]
fn a_line_taken_over_is_there_until_it_was_seen_to_go() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.restore(&vt, AGENT, true, false);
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
