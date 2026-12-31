//! What becomes of a message on its way into an agent.

use super::*;

/// The text of a message and its Enter are two keys, and each is looked at right before it goes.
#[test]
fn no_part_of_a_message_goes_to_a_question() {
    const QUESTION: &str = "\x1b[2J\x1b[HTrust this folder?\r\n\u{276f} 1. Yes\r\n  2. No\r\n";
    let after = |signals: &Signals, vt: &Terminal, waited| {
        let mut state = signals.lock();
        (state.may(vt, false, waited), state.may(vt, true, waited))
    };
    let may = |signals: &Signals, vt: &Terminal, late: bool| {
        after(signals, vt, Duration::from_secs(if late { 8 } else { 0 }))
    };
    let known = |bytes: &str| {
        let (signals, vt) = (Signals::default(), screen(bytes));
        signals.lock().reads(AGENT);
        signals.lock().works();
        signals.lock().enters(&vt, "hello", T0);
        assert!(!held(&signals, &vt, T0));
        (signals, vt)
    };
    let (signals, mut vt) = known("> ");
    // Its text is not there yet: the Enter waits for it, for a while.
    assert_eq!(may(&signals, &vt, false), (May::Go, May::Later));
    let nearly = Duration::from_millis(7_999);
    assert_eq!(after(&signals, &vt, nearly), (May::Go, May::Later));
    assert_eq!(may(&signals, &vt, true), (May::Go, May::Go));
    draws(&signals, &mut vt, "hello", T0);
    assert_eq!(may(&signals, &vt, false), (May::Go, May::Go));
    // Half a frame, or none of the composer, may be followed by the rest.
    draws(&signals, &mut vt, "\x1b[?2026h\x1b[2J", T0);
    assert_eq!(may(&signals, &vt, false), (May::Later, May::Later));
    draws(&signals, &mut vt, "\x1b[?2026l", T0);
    assert_eq!(may(&signals, &vt, false), (May::Later, May::Later));
    let nearly = Duration::from_millis(999);
    assert_eq!(after(&signals, &vt, nearly), (May::Later, May::Later));
    let late = Duration::from_secs(1);
    assert_eq!(after(&signals, &vt, late), (May::Stop, May::Stop));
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

/// In a low window a long text leaves only itself of the composer: that is where the Enter belongs.
#[test]
fn a_text_that_fills_the_window_gets_its_enter() {
    let text = "one two three four five";
    for (shown, may) in [
        ("two three four five", May::Go),
        ("two three four\r\n  five", May::Go),
        ("two three four fi\r\nve", May::Go),
        ("something else", May::Later),
        ("two three four fiv", May::Later),
        ("Trust this?\r\n\u{276f} 1. Yes\r\n  2. No\r\nfour five", May::Stop),
    ] {
        let signals = Signals::default();
        let mut vt = screen("> ");
        signals.lock().reads(AGENT);
        assert!(!signals.lock().starts(&vt, T0));
        signals.lock().enters(&vt, text, T0);
        draws(&signals, &mut vt, &format!("\x1b[2J\x1b[H{shown}"), T0);
        assert_eq!(signals.lock().may(&vt, true, Duration::ZERO), may, "{shown:?}");
        assert_ne!(
            signals.lock().may(&vt, false, Duration::ZERO),
            May::Go,
            "{shown:?}: the text itself"
        );
    }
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
    signals.lock().enters(&vt, "hello you", T0);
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

/// A message whose text stays in the composer keeps the next one back only until its sender has heard of it. Then whoever comes
/// hears what stands there, and an Enter that was pressed for it frees the way.
#[test]
fn a_text_that_stands_blocks_nobody_for_long() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    signals.lock().works();
    signals.lock().message = Some(Message::Typed);
    signals.lock().typed_for = true;
    signals.lock().enters(&vt, "read @it", T0);
    let refused = |vt: &Terminal, now| signals.lock().refuses(vt, now, true, Some(Sender::Message));
    assert_eq!(refused(&vt, T0), Some(control::pending_refusal()), "not seen yet");
    draws(&signals, &mut vt, "read @it", T0);
    assert_eq!(refused(&vt, T0), Some(control::pending_refusal()));
    assert!(signals.lock().line_due(&vt).is_some());
    assert!(signals.lock().stands_alone(&vt), "it gets a second Enter");
    signals.lock().was_told();
    assert_eq!(refused(&vt, T0), Some(control::standing_refusal("read @it")));
    assert_eq!(signals.lock().line_due(&vt), None);
    draws(&signals, &mut vt, "\r\x1b[K> ", T0);
    assert_eq!(refused(&vt, T0), None);
    // Text that he typed behind it is his, and no Enter is pressed for him.
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    signals.lock().works();
    signals.lock().message = Some(Message::Typed);
    signals.lock().enters(&vt, "read", T0);
    draws(&signals, &mut vt, "read", T0);
    types(&signals, AGENT, &vt, b"x", T0);
    draws(&signals, &mut vt, "x", T0);
    assert!(!signals.lock().stands_alone(&vt));
}

/// The next sender hears how the text that stands begins; one that is told whole has no `…` behind it.
#[test]
fn what_stands_is_told_by_its_beginning() {
    let told = |text: &str| control::standing_refusal(text).message;
    assert!(told("read\n @it").ends_with(": \"read @it\""), "{}", told("read\n @it"));
    assert!(told(&"ab".repeat(40)).ends_with(&format!(": \"{}…\"", "ab".repeat(30))));
    assert!(told("").ends_with("as one"));
}

/// The turn of the message before is reported behind the one that got no Enter: its text is still a command's, and Enter sends
/// it off.
#[test]
fn a_late_turn_is_not_that_of_a_message_without_enter() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    signals.lock().works();
    signals.lock().enters(&vt, "second", T0);
    signals.lock().stopped(true);
    signals.turn_began(T0);
    draws(&signals, &mut vt, "second", T0);
    let refused = |signals: &Signals, sender| signals.lock().refuses(&vt, T0, true, Some(sender));
    assert_eq!(
        refused(&signals, Sender::Message),
        Some(control::standing_refusal("second"))
    );
    assert_eq!(refused(&signals, Sender::Keys), None);
}

/// Keys that a command presses for a text that stands take a moment to be read: the next message waits for that, and is not
/// told of a text that is on its way out.
#[test]
fn keys_for_a_text_that_stands_are_waited_for() {
    let (signals, mut vt) = (Signals::default(), screen("> "));
    signals.lock().reads(AGENT);
    signals.lock().works();
    signals.lock().enters(&vt, "/nosuch", T0);
    signals.lock().stopped(true);
    draws(&signals, &mut vt, "/nosuch", T0);
    let refused = |vt: &Terminal, now| signals.lock().refuses(vt, now, true, Some(Sender::Message));
    let later = T0 + 60_000;
    assert_eq!(refused(&vt, later), Some(control::standing_refusal("/nosuch")));
    signals.lock().keyed(later);
    assert_eq!(refused(&vt, later), Some(control::pending_refusal()));
    // Codex does not know the command, and keeps it.
    assert_eq!(refused(&vt, later + 60_000), Some(control::standing_refusal("/nosuch")));
    signals.lock().keyed(later + 60_000);
    draws(&signals, &mut vt, "\r\x1b[K> ", later + 60_000);
    assert_eq!(refused(&vt, later + 60_000), None);
}
