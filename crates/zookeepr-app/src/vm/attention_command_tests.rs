//! The notice of a long command (AC-NOTIF-23), and which notices the user wants (AC-NOTIF-24).

use super::tests::{UBUNTU, attention, c3, facts, notifier, notify};
use super::*;
use crate::vm::config::{Notify as Wanted, Show};

const TAB: &str = "t_updateuiplan";

fn ended(command: Option<&str>, ms: u64, code: Option<i32>) -> CommandEnded {
    CommandEnded {
        terminal: TAB.parse().expect("terminal id"),
        command: command.map(str::to_owned),
        ms,
        code,
    }
}

#[test]
fn a_command_says_what_it_was_how_long_and_how_it_went() {
    let all = c3();
    for (event, title, body) in [
        (
            ended(Some("npm run build"), 252_000, Some(0)),
            "✓ npm run build",
            "Worked, took 4 min 12 s",
        ),
        (
            ended(Some("cargo test"), 30_999, Some(101)),
            "✗ cargo test",
            "Failed after 30 s",
        ),
        (ended(Some("make"), 3_600_000, None), "make", "Ended after 1 h 0 min"),
        (ended(None, 60_000, Some(0)), "✓ A command", "Worked, took 1 min 0 s"),
        (
            ended(Some(" \u{202e} "), 60_000, Some(0)),
            "✓ A command",
            "Worked, took 1 min 0 s",
        ),
    ] {
        let toast = notifier()
            .on_command(UBUNTU, &event, facts(Some(&all[0]), 0))
            .expect("a toast");
        assert_eq!((toast.title.as_str(), toast.body.as_str()), (title, body));
        assert_eq!(toast.attribution, Some(attribution(&all[0], false)));
        assert_eq!(
            toast.kind,
            Kind::Command {
                failed: event.code == Some(101)
            }
        );
        assert_eq!(toast.kind.name(), "command");
        assert!(!toast.silent);
    }
    let long = ended(Some(&"x".repeat(200)), 60_000, Some(0));
    let toast = notifier().on_command(UBUNTU, &long, facts(None, 0)).expect("a toast");
    assert_eq!(toast.title, format!("✓ {}…", "x".repeat(COMMAND_MAX - 1)));
}

#[test]
fn a_command_keeps_the_limits_of_the_others() {
    let all = c3();
    let event = ended(Some("make"), 60_000, Some(0));
    let mut n = notifier();
    let watched = Facts {
        watched: true,
        ..facts(Some(&all[0]), 0)
    };
    assert_eq!(n.on_command(UBUNTU, &event, watched), None);
    let off = Facts {
        enabled: false,
        ..facts(Some(&all[0]), 0)
    };
    assert_eq!(n.on_command(UBUNTU, &event, off), None);
    let sounds = Facts {
        sounds: true,
        ..facts(Some(&all[0]), 0)
    };
    let first = n.on_command(UBUNTU, &event, sounds).expect("a toast");
    assert!(first.silent, "zookeepr's own sound plays");
    assert_eq!(
        n.on_command(UBUNTU, &event, facts(Some(&all[0]), RATE_LIMIT_MS - 1)),
        None
    );
    assert!(
        n.on_command(UBUNTU, &event, facts(Some(&all[0]), RATE_LIMIT_MS))
            .is_some()
    );
    // Only the look at the tab answers it.
    let blocked = attention(TAB, AttentionReason::Blocked);
    assert!(
        n.on_attention(UBUNTU, &blocked, facts(Some(&all[0]), 3 * RATE_LIMIT_MS))
            .is_some()
    );

    // A server's events have a budget of their own.
    let mut n = notifier();
    let shown = (0..100)
        .filter(|at| {
            let mut event = event.clone();
            event.terminal = format!("t_{at}").parse().expect("terminal id");
            let facts = Facts {
                server: Some("nas"),
                ..facts(None, 0)
            };
            n.on_command("ssh:nas", &event, facts).is_some()
        })
        .count();
    assert_eq!(shown, crate::vm::trust::NOTIFY_BURST as usize);
}

/// AC-NOTIF-24: each kind has its switch, and the one of all of them ends the rest.
#[test]
fn the_user_chooses_what_notifies() {
    let command = |code| Kind::of_command(&ended(None, 0, code));
    assert_eq!(command(None), command(Some(0)));
    let kinds = [
        Kind::of(AttentionReason::Blocked),
        Kind::of(AttentionReason::Unknown),
        Kind::of(AttentionReason::Done),
        Kind::of(AttentionReason::Error),
        command(Some(0)),
        command(Some(1)),
        Kind::Notify,
    ];
    let wants = |set: fn(&mut Wanted)| {
        let mut wanted = Wanted::default();
        set(&mut wanted);
        kinds.map(|kind| u8::from(wanted.wants(kind)))
    };
    assert_eq!(wants(|_| {}), [1; 7]);
    assert_eq!(wants(|w| w.asks = false), [0, 0, 1, 1, 1, 1, 1]);
    assert_eq!(wants(|w| w.done = false), [1, 1, 0, 1, 1, 1, 1]);
    assert_eq!(wants(|w| w.failed = false), [1, 1, 1, 0, 1, 1, 1]);
    assert_eq!(wants(|w| w.commands = false), [1, 1, 1, 1, 0, 0, 1]);
    assert_eq!(wants(|w| w.show = Show::Off), [0; 7]);
}

/// With zookeepr's sounds on every toast is silent.
#[test]
fn a_toast_is_silent_while_zookeepr_plays() {
    let all = c3();
    let sounds = Facts {
        sounds: true,
        ..facts(Some(&all[0]), 0)
    };
    let blocked = attention(TAB, AttentionReason::Blocked);
    assert!(
        notifier()
            .on_attention(UBUNTU, &blocked, sounds)
            .is_some_and(|toast| toast.silent)
    );
    let said = notify(Some(TAB), None, "x");
    assert!(
        notifier()
            .on_notify(UBUNTU, &said, sounds)
            .is_some_and(|toast| toast.silent)
    );
}
