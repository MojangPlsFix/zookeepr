//! KEY area, M1.U10 (TEST-PLAN §11): with the terminal focused, terminal chords reach the PTY as encoded bytes and
//! trigger no app action; global chords pass to the root dispatcher; rebinding frees a chord for the terminal.

use std::collections::BTreeMap;

use gpui::{EntityInputHandler as _, KeyDownEvent, Keystroke, OperatingSystem, PlatformInput};
use zookeepr_app::{
    ui::actions,
    vm::keymap::{DEFAULT_KEYS, KeyLayout, Keymap},
};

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

/// `"edit.paste" = "none"` gives `Ctrl+V` back to the program as `^V` (0x16) instead of a paste.
#[test]
fn ac_key_04_unbound_paste_gives_ctrl_v_to_the_terminal() {
    case(
        "ac_key_04_unbound_paste_gives_ctrl_v_to_the_terminal",
        Some("AC-KEY-04"),
        "c3-main",
        "interact",
        || {
            let keys: BTreeMap<String, String> = [("edit.paste".to_string(), "none".to_string())].into();
            let (keymap, warnings) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
            assert!(warnings.is_empty(), "{warnings:?}");
            let mut t = Term::open(1.0, SMALL, keymap, false);
            t.set_clipboard("pasted");
            t.driver.keys("ctrl-v");
            assert_eq!(t.take_sent(), [b"\x16".to_vec()]);
            assert!(t.take_propagated().is_empty());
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

/// The German layout as the vendored platform keyboard mappers report it (their tests pin these): Windows names
/// `Shift+3` by its character `§`; Linux names it `section`, keeps Shift and types `§`.
fn german(linux: bool) -> KeyLayout {
    actions::key_layout(|written| {
        let arrives = match written.unparse(OperatingSystem::Linux).as_str() {
            "ctrl-shift-1" => "ctrl-!",
            "ctrl-shift-2" => "ctrl-\"",
            "ctrl-shift-3" if linux => "ctrl-shift-section->§",
            "ctrl-shift-3" => "ctrl-§",
            "ctrl-shift-4" => "ctrl-$",
            "ctrl-shift-5" => "ctrl-%",
            "ctrl-shift-0" => "ctrl-=",
            "ctrl-shift-]" => "ctrl-*",
            "ctrl-shift-[" if linux => "ctrl-{->Ü",
            "ctrl-shift-[" => "ctrl-Ü",
            _ => return written,
        };
        Keystroke::parse(arrives).expect("keystroke")
    })
}

/// A key press as the platform reports it, `prefer_character_input` set as Windows does for AltGr and dead keys;
/// true when the terminal let it through.
fn key_down(t: &mut Term, keystroke: &'static str, prefer_character_input: bool) -> bool {
    let keystroke = Keystroke::parse(keystroke).expect("keystroke");
    let window = t.driver.window;
    let result = t
        .driver
        .cx
        .update_window(window, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input,
                }),
                cx,
            )
        })
        .expect("key down");
    t.driver.cx.run_until_parked();
    result.propagate
}

/// The text the platform commits through the input handler (Windows `WM_CHAR`, an IME commit).
fn commit(t: &mut Term, text: &str) {
    t.ime(|view, window, cx| view.replace_text_in_range(None, text, window, cx));
}

/// German layout (PLAN §Keybindings, layout rule): quick launch and worktree chords follow the key's place, zoom and
/// letters its character; with the keystrokes GPUI reports on Windows and on Linux, they reach the app and never the
/// program.
#[test]
fn german_layout_chords_reach_the_app() {
    case(
        "german_layout_chords_reach_the_app",
        Some("AC-KEY-02"),
        "c3-main",
        "interact",
        || {
            for linux in [false, true] {
                let (keymap, warnings) = Keymap::defaults().with_layout(german(linux));
                assert!(warnings.is_empty(), "{warnings:?}");
                let mut t = Term::open(1.0, SMALL, keymap, false);
                let codex = if linux { "ctrl-shift-section->§" } else { "ctrl-§" };
                let prev = if linux { "ctrl-{->Ü" } else { "ctrl-Ü" };
                // Ctrl+Shift+1…5, Ctrl+Shift+] (the `+` key), the zoom chords (the `+` key, Shift+0, `-`, `0`) and
                // Ctrl+Shift+W.
                for keys in [
                    "ctrl-!",
                    "ctrl-\"",
                    codex,
                    "ctrl-$",
                    "ctrl-%",
                    "ctrl-*",
                    prev,
                    "ctrl-+",
                    "ctrl-=",
                    "ctrl--",
                    "ctrl-0",
                    "ctrl-shift-w",
                ] {
                    assert!(key_down(&mut t, keys, false), "{keys} was taken by the terminal");
                    assert!(t.take_sent().is_empty(), "{keys} reached the PTY");
                    assert_eq!(t.take_propagated().len(), 1, "{keys}");
                }
                // The US keystroke no German key sends belongs to the program.
                assert!(!key_down(&mut t, "ctrl-shift-1", false), "linux {linux}");
            }
        },
    );
}

/// German AltGr characters and dead keys reach the program as text and trigger no app action (M1.U11, the automated
/// half of the matrix; `docs/checklists/u11-dead-keys.md` is the manual one).
#[test]
fn german_altgr_and_dead_keys_reach_the_program_as_text() {
    case(
        "german_altgr_and_dead_keys_reach_the_program_as_text",
        Some("AC-KEY-03"),
        "c3-main",
        "interact",
        || {
            let (keymap, _) = Keymap::defaults().with_layout(german(false));
            let mut t = Term::open(1.0, SMALL, keymap, false);
            // Windows: AltGr is Ctrl+Alt with `prefer_character_input`; the key handler leaves it to the platform,
            // which commits the character.
            for (keys, text) in [
                ("ctrl-alt-q->@", "@"),
                ("ctrl-alt-e->€", "€"),
                ("ctrl-alt-7->{", "{"),
                ("ctrl-alt-0->}", "}"),
                ("ctrl-alt-ß->\\", "\\"),
                ("ctrl-alt-+->~", "~"),
                ("ctrl-alt-<->|", "|"),
            ] {
                assert!(key_down(&mut t, keys, true), "{keys}");
                assert!(t.take_sent().is_empty(), "{keys} was encoded as a chord");
                commit(&mut t, text);
                assert_eq!(t.take_sent(), [text.as_bytes().to_vec()], "{keys}");
            }
            // Windows dead keys: `^` waits; the next key's composed text goes through the input handler (the key
            // handler leaves it, so the platform consumes the dead key); the key after that is a key again.
            assert!(key_down(&mut t, "^->^", true));
            assert!(t.take_sent().is_empty(), "the dead key typed");
            t.driver.keys("e->ê");
            assert_eq!(t.take_sent(), ["ê".as_bytes().to_vec()]);
            t.driver.keys("e");
            assert_eq!(t.take_sent(), [b"e".to_vec()]);
            assert!(key_down(&mut t, "´->´", true));
            t.driver.keys("space->´");
            assert_eq!(t.take_sent(), ["´".as_bytes().to_vec()]);
            t.take_propagated();
            // Linux: AltGr is no modifier GPUI reports, the key is the character; composed keys carry their text.
            t.driver.keys("@ ~ | \\ { } e->€ ecircumflex->ê");
            assert!(key_down(&mut t, "dead_circumflex", false), "the dead key names no key");
            t.driver.keys("asciicircum->^");
            let typed: Vec<Vec<u8>> = ["@", "~", "|", "\\", "{", "}", "€", "ê", "^"]
                .into_iter()
                .map(|s| s.as_bytes().to_vec())
                .collect();
            assert_eq!(t.take_sent(), typed);
        },
    );
}
