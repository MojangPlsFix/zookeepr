//! KEY area, M1.U10 (TEST-PLAN §11): with the terminal focused, terminal chords reach the PTY as encoded bytes and
//! trigger no app action; global chords pass to the root dispatcher; rebinding frees a chord for the terminal.

use std::collections::BTreeMap;

use zookeepr_app::vm::keymap::{DEFAULT_KEYS, Keymap};

use crate::{
    harness::case,
    term_view::{SMALL, Term, open},
};

#[test]
fn ac_key_03_terminal_chords_reach_the_pty_and_trigger_no_app_action() {
    case(
        "ac_key_03_terminal_chords_reach_the_pty_and_trigger_no_app_action",
        Some("AC-KEY-03"),
        "c3-main",
        "interact",
        || {
            let mut t = open();
            for (keys, want) in [
                ("ctrl-c", b"\x03" as &[u8]),
                ("ctrl-p", b"\x10"),
                ("alt-1", b"\x1b1"),
                ("alt-f", b"\x1bf"),
                ("escape", b"\x1b"),
                ("shift-tab", b"\x1b[Z"),
                ("f5", b"\x1b[15~"),
                ("ctrl-shift--", b"\x1f"),
            ] {
                t.driver.keys(keys);
                assert_eq!(t.take_sent(), [want.to_vec()], "{keys}");
                assert!(t.take_propagated().is_empty(), "{keys} reached the app");
            }
        },
    );
}

#[test]
fn global_chords_pass_to_the_root_dispatcher() {
    case(
        "global_chords_pass_to_the_root_dispatcher",
        Some("AC-KEY-02"),
        "c3-main",
        "interact",
        || {
            let mut t = open();
            t.driver.keys("ctrl-shift-p ctrl-tab ctrl-shift-b");
            assert!(t.take_sent().is_empty(), "a global chord reached the PTY");
            assert_eq!(t.take_propagated(), ["ctrl-shift-p", "ctrl-tab", "ctrl-shift-b"]);
        },
    );
}

/// The zoom chords are app-global (D29 exception): they never reach the program; `Ctrl+Shift+-` still does.
#[test]
fn zoom_chords_never_reach_the_terminal() {
    case(
        "zoom_chords_never_reach_the_terminal",
        Some("AC-KEY-02"),
        "c3-main",
        "interact",
        || {
            let mut t = open();
            t.driver.keys("ctrl-= ctrl-+ ctrl-- ctrl-0");
            assert!(t.take_sent().is_empty(), "a zoom chord reached the PTY");
            assert_eq!(t.take_propagated(), ["ctrl-=", "ctrl-+", "ctrl--", "ctrl-0"]);
            t.driver.keys("ctrl-shift--");
            assert_eq!(t.take_sent(), [b"\x1f".to_vec()]);
            assert!(t.take_propagated().is_empty());
        },
    );
}

/// `"zoom.out" = "none"` gives `Ctrl+-` back to the program; the other zoom chords stay the app's.
#[test]
fn ac_key_04_unbound_zoom_out_gives_ctrl_minus_to_the_terminal() {
    case(
        "ac_key_04_unbound_zoom_out_gives_ctrl_minus_to_the_terminal",
        Some("AC-KEY-04"),
        "c3-main",
        "interact",
        || {
            let keys: BTreeMap<String, String> = [("zoom.out".to_string(), "none".to_string())].into();
            let (keymap, warnings) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
            assert!(warnings.is_empty(), "{warnings:?}");
            let mut t = Term::open(1.0, SMALL, keymap, false);
            t.driver.keys("ctrl--");
            assert_eq!(t.take_sent(), [b"\x1f".to_vec()]);
            assert!(t.take_propagated().is_empty());
            t.driver.keys("ctrl-=");
            assert!(t.take_sent().is_empty());
            assert_eq!(t.take_propagated(), ["ctrl-="]);
        },
    );
}

#[test]
fn ac_key_04_rebinding_to_none_gives_the_chord_to_the_terminal() {
    case(
        "ac_key_04_rebinding_to_none_gives_the_chord_to_the_terminal",
        Some("AC-KEY-04"),
        "c3-main",
        "interact",
        || {
            let keys: BTreeMap<String, String> = [
                ("palette.open".to_string(), "none".to_string()),
                ("sidebar.toggle".to_string(), "Ctrl+Shift+K".to_string()),
            ]
            .into();
            let (keymap, warnings) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
            assert!(warnings.is_empty(), "{warnings:?}");
            let mut t = Term::open(1.0, SMALL, keymap, false);
            // Pi negotiates the kitty keyboard protocol and gets its Ctrl+Shift+P.
            t.feed("\x1b[>1u");
            t.driver.keys("ctrl-shift-p");
            assert_eq!(t.take_sent(), [b"\x1b[112;6u".to_vec()]);
            assert!(t.take_propagated().is_empty());
            // The moved action's new chord is global, its old one belongs to the terminal.
            t.driver.keys("ctrl-shift-k");
            assert!(t.take_sent().is_empty());
            assert_eq!(t.take_propagated(), ["ctrl-shift-k"]);
            t.driver.keys("ctrl-shift-b");
            assert_eq!(t.take_sent(), [b"\x1b[98;6u".to_vec()]);
        },
    );
}

#[test]
fn ac_key_05_list_keys_go_to_the_focused_terminal() {
    case(
        "ac_key_05_list_keys_go_to_the_focused_terminal",
        Some("AC-KEY-05"),
        "c3-main",
        "interact",
        || {
            let mut t = open();
            t.driver.keys("up down enter escape");
            assert_eq!(
                t.take_sent(),
                [b"\x1b[A".to_vec(), b"\x1b[B".to_vec(), b"\r".to_vec(), b"\x1b".to_vec()]
            );
            assert!(t.take_propagated().is_empty());
            // DECCKM from the program switches the arrows to SS3.
            t.feed("\x1b[?1h");
            t.driver.keys("up");
            assert_eq!(t.take_sent(), [b"\x1bOA".to_vec()]);
        },
    );
}
