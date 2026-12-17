//! `vm/terminal_input.rs` (M1.U10, M1.U9): key routing and the bytes keys encode to against a real mirror
//! (AC-KEY-03, AC-KEY-04, AC-TERM-10), mouse ownership, selection gestures, wheel routing, the 6 ms drain budget,
//! the grid fit, and Nerd Font icon fitting checked against the M0.B9 font fixture (AC-TERM-06).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use zookeepr_app::{
    font_files::FontFile,
    vm::{
        keymap::{Chord, DEFAULT_KEYS, Key, KeyLayout, Keymap},
        metrics::{CellMetrics, TerminalFont, ZoomStep},
        terminal_input::*,
    },
};
use zookeepr_vt::{
    CellWidth, Hooks, Rgb, Terminal,
    input::{Key as VtKey, KeyEncoder, Mods, MouseButton},
    render::{Attrs, Cell, RenderState, Underline},
    text::{Gesture, Scroll, Selection},
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn stroke(key: &str) -> Stroke<'_> {
    Stroke {
        key,
        ..Stroke::default()
    }
}

fn ctrl(s: Stroke<'_>) -> Stroke<'_> {
    Stroke { ctrl: true, ..s }
}

fn shift(s: Stroke<'_>) -> Stroke<'_> {
    Stroke { shift: true, ..s }
}

fn alt(s: Stroke<'_>) -> Stroke<'_> {
    Stroke { alt: true, ..s }
}

/// The keymap chord of a stroke, as `ui::actions::chord_from_keystroke` builds it.
fn chord(s: Stroke<'_>) -> Option<Chord> {
    (!s.super_key).then_some(())?;
    Some(Chord {
        ctrl: s.ctrl,
        shift: s.shift,
        alt: s.alt,
        key: Key::from_platform(s.key, s.key_char)?,
    })
}

fn route<'a>(keymap: &Keymap, s: Stroke<'a>) -> KeyRoute<'a> {
    route_key(keymap, chord(s), s)
}

/// The bytes the terminal view sends for `s` with a mirror that parsed `setup`: the encoding, or the control
/// alias when the encoding is empty.
fn bytes(setup: &str, s: Stroke<'_>) -> Vec<u8> {
    let mut t = Terminal::new(80, 24, Hooks::new()).expect("terminal");
    t.write(setup.as_bytes());
    let mut enc = KeyEncoder::new().expect("encoder");
    enc.set_from_terminal(&t).expect("sync");
    let mut out = Vec::new();
    let press = key_press(s).expect("key press");
    enc.encode(&press.event(), &mut out).expect("encode");
    if out.is_empty()
        && let Some(alias) = control_alias(s)
    {
        enc.encode(&alias.probe.event(), &mut out).expect("encode probe");
        out = alias_bytes(&out, &alias).to_vec();
    }
    out
}

#[test]
fn ac_key_03_terminal_chords_reach_the_pty_as_encoded_bytes() {
    let keymap = Keymap::defaults();
    let typed = |key, text| Stroke {
        key_char: Some(text),
        ..stroke(key)
    };
    let cases: [(&str, Stroke<'_>, &[u8]); 8] = [
        ("Ctrl+C", ctrl(stroke("c")), b"\x03"),
        ("Ctrl+P", ctrl(stroke("p")), b"\x10"),
        ("Alt+1", alt(typed("1", "1")), b"\x1b1"),
        ("Alt+F", alt(typed("f", "f")), b"\x1bf"),
        ("Escape", stroke("escape"), b"\x1b"),
        ("Shift+Tab", shift(stroke("tab")), b"\x1b[Z"),
        ("F5", stroke("f5"), b"\x1b[15~"),
        ("Ctrl+Shift+-", ctrl(shift(stroke("-"))), b"\x1f"),
    ];
    for (name, s, want) in cases {
        assert!(
            matches!(route(&keymap, s), KeyRoute::Pty(_)),
            "{name} must reach the terminal"
        );
        assert_eq!(bytes("", s), want, "{name}");
    }
}

#[test]
fn global_chords_stay_the_apps_and_copy_paste_are_the_terminals() {
    let keymap = Keymap::defaults();
    assert_eq!(route(&keymap, ctrl(shift(stroke("p")))), KeyRoute::App("palette.open"));
    assert_eq!(route(&keymap, ctrl(stroke("tab"))), KeyRoute::App("tab.next"));
    assert_eq!(route(&keymap, ctrl(shift(stroke("c")))), KeyRoute::Copy);
    assert_eq!(route(&keymap, ctrl(shift(stroke("v")))), KeyRoute::Paste);
    // No chord (Super, or an unknown key name) still encodes.
    let sup = Stroke {
        super_key: true,
        ..ctrl(shift(stroke("p")))
    };
    assert!(matches!(route_key(&keymap, None, sup), KeyRoute::Pty(_)));
    assert_eq!(route(&keymap, stroke("mediaplay")), KeyRoute::Ignore);
}

#[test]
fn ac_key_04_a_disabled_or_moved_binding_frees_its_chord_for_the_terminal() {
    let keys: BTreeMap<String, String> = [
        ("palette.open".to_string(), "none".to_string()),
        ("edit.copy".to_string(), "Ctrl+Shift+Y".to_string()),
    ]
    .into();
    let (keymap, warnings) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
    assert!(warnings.is_empty(), "{warnings:?}");
    // Pi (kitty keyboard protocol) receives its own Ctrl+Shift+P once `palette.open` is "none".
    let p = ctrl(shift(stroke("p")));
    assert!(matches!(route(&keymap, p), KeyRoute::Pty(_)));
    assert_eq!(bytes("\x1b[>1u", p), b"\x1b[112;6u");
    assert_eq!(route(&keymap, ctrl(shift(stroke("y")))), KeyRoute::Copy);
    assert!(matches!(route(&keymap, ctrl(shift(stroke("c")))), KeyRoute::Pty(_)));
}

/// Shift+Insert pasted `2~` in zsh (`ESC[2;2~`) in a WSL tab; it and Ctrl+Insert follow `edit.paste` / `edit.copy`.
#[test]
fn shift_insert_pastes_and_ctrl_insert_copies_while_the_actions_are_bound() {
    let keymap = Keymap::defaults();
    assert_eq!(route(&keymap, shift(stroke("insert"))), KeyRoute::Paste);
    assert_eq!(route(&keymap, ctrl(stroke("insert"))), KeyRoute::Copy);
    // Other Insert chords are the program's.
    for s in [
        stroke("insert"),
        ctrl(shift(stroke("insert"))),
        alt(shift(stroke("insert"))),
    ] {
        assert!(matches!(route(&keymap, s), KeyRoute::Pty(_)), "{s:?}");
    }
    // With `edit.paste` unbound nothing pastes; `edit.copy` keeps its alias.
    let keys: BTreeMap<String, String> = [("edit.paste".to_string(), "none".to_string())].into();
    let (keymap, _) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
    assert!(matches!(route(&keymap, shift(stroke("insert"))), KeyRoute::Pty(_)));
    assert_eq!(route(&keymap, ctrl(stroke("insert"))), KeyRoute::Copy);
}

#[test]
fn keys_follow_the_mirror_modes() {
    // Kitty disambiguation and DECCKM come from what the program set in the mirror.
    assert_eq!(bytes("\x1b[>1u", stroke("escape")), b"\x1b[27u");
    assert_eq!(bytes("\x1b[?1h", stroke("up")), b"\x1bOA");
    assert_eq!(bytes("", stroke("up")), b"\x1b[A");
}

#[test]
fn legacy_control_aliases_and_modify_other_keys() {
    for (s, want) in [
        (ctrl(stroke("[")), b"\x1b" as &[u8]),
        (ctrl(stroke("i")), b"\t"),
        (ctrl(stroke("m")), b"\r"),
        (ctrl(stroke("-")), b"\x1f"),
        (ctrl(stroke("_")), b"\x1f"),
    ] {
        assert_eq!(bytes("", s), want, "{s:?}");
    }
    // modifyOtherKeys state 2 keeps the chord instead.
    assert_eq!(bytes("\x1b[>4;2m", ctrl(stroke("["))), b"\x1b[27;5;91~");
    assert_eq!(bytes("\x1b[>4;2m", ctrl(shift(stroke("-")))), b"\x1b[27;6;95~");
    // Kitty encodes the chord itself.
    assert_eq!(bytes("\x1b[>1u", ctrl(stroke("i"))), b"\x1b[105;5u");

    let alias = control_alias(ctrl(stroke("-"))).expect("alias");
    assert_eq!(
        (alias.probe.key, alias.probe.mods, alias.probe.text),
        (VtKey::Minus, Mods::CTRL, "-")
    );
    let alias = control_alias(ctrl(shift(stroke("-")))).expect("alias");
    assert_eq!(
        (alias.probe.mods, alias.probe.text, alias.probe.unshifted),
        (Mods::CTRL | Mods::SHIFT, "_", Some('_'))
    );
    assert_eq!(control_alias(ctrl(stroke("i"))).map(|a| a.probe.key), Some(VtKey::I));
    assert_eq!(control_alias(ctrl(stroke("m"))).map(|a| a.probe.key), Some(VtKey::M));
    assert_eq!(
        control_alias(ctrl(stroke("["))).map(|a| a.probe.key),
        Some(VtKey::BracketLeft)
    );
    for s in [
        stroke("["),
        ctrl(shift(stroke("["))),
        ctrl(shift(stroke("i"))),
        ctrl(shift(stroke("m"))),
        alt(ctrl(stroke("["))),
        Stroke {
            super_key: true,
            ..ctrl(stroke("["))
        },
        ctrl(stroke("x")),
    ] {
        assert_eq!(control_alias(s), None, "{s:?}");
    }
    let alias = control_alias(ctrl(stroke("["))).expect("alias");
    assert_eq!(alias_bytes(b"\x1b[27;5;91~", &alias), b"\x1b[27;5;91~");
    assert_eq!(alias_bytes(b"\x1b[91;5u", &alias), b"\x1b");
}

#[test]
fn gpui_key_names_map_to_physical_keys() {
    assert_eq!(vt_key("space"), Some((VtKey::Space, false, Some(' '))));
    assert_eq!(vt_key("enter"), Some((VtKey::Enter, false, None)));
    assert_eq!(vt_key("pagedown"), Some((VtKey::PageDown, false, None)));
    assert_eq!(vt_key("left"), Some((VtKey::ArrowLeft, false, None)));
    assert_eq!(vt_key("f1"), Some((VtKey::F1, false, None)));
    assert_eq!(vt_key("f12"), Some((VtKey::F12, false, None)));
    assert_eq!(vt_key("f24"), Some((VtKey::F24, false, None)));
    assert_eq!(vt_key("f25"), None);
    assert_eq!(vt_key("f0"), None);
    assert_eq!(vt_key("f"), Some((VtKey::F, false, Some('f'))));
    assert_eq!(vt_key("a"), Some((VtKey::A, false, Some('a'))));
    assert_eq!(vt_key("z"), Some((VtKey::Z, false, Some('z'))));
    assert_eq!(vt_key("0"), Some((VtKey::Digit0, false, Some('0'))));
    assert_eq!(vt_key("9"), Some((VtKey::Digit9, false, Some('9'))));
    assert_eq!(vt_key("!"), Some((VtKey::Digit1, true, Some('1'))));
    assert_eq!(vt_key("?"), Some((VtKey::Slash, true, Some('/'))));
    assert_eq!(vt_key("~"), Some((VtKey::Backquote, true, Some('`'))));
    for (c, key) in [
        ("`", VtKey::Backquote),
        ("\\", VtKey::Backslash),
        ("[", VtKey::BracketLeft),
        ("]", VtKey::BracketRight),
        (",", VtKey::Comma),
        ("=", VtKey::Equal),
        ("-", VtKey::Minus),
        (".", VtKey::Period),
        ("'", VtKey::Quote),
        (";", VtKey::Semicolon),
        ("/", VtKey::Slash),
    ] {
        assert_eq!(vt_key(c).map(|k| k.0), Some(key), "{c}");
    }
    assert_eq!(vt_key("ä"), Some((VtKey::Unidentified, false, Some('ä'))));
    assert_eq!(vt_key("mediaplay"), None);
}

#[test]
fn key_press_mods_text_and_consumed() {
    // Enter's platform text is a control character: the encoder gets none.
    let enter = key_press(Stroke {
        key_char: Some("\n"),
        ..stroke("enter")
    })
    .expect("enter");
    assert_eq!((enter.key, enter.text, enter.mods), (VtKey::Enter, "", Mods::NONE));
    assert_eq!(key_press(stroke("space")).map(|k| k.text), Some(" "));

    let upper = key_press(Stroke {
        key_char: Some("A"),
        ..shift(stroke("a"))
    })
    .expect("A");
    assert_eq!(
        (upper.mods, upper.consumed, upper.text),
        (Mods::SHIFT, Mods::SHIFT, "A")
    );
    // A shifted character name carries Shift even when the platform did not report it.
    assert_eq!(key_press(stroke("!")).map(|k| k.mods), Some(Mods::SHIFT));

    let chord = key_press(Stroke {
        super_key: true,
        ..alt(ctrl(stroke("x")))
    })
    .expect("chord");
    assert_eq!(chord.mods, Mods::CTRL | Mods::ALT | Mods::SUPER);
    assert_eq!(chord.consumed, Mods::NONE);

    // AltGr text is a character; an ASCII Alt chord stays a chord.
    let altgr = key_press(Stroke {
        key_char: Some("ł"),
        ..alt(stroke("l"))
    })
    .expect("altgr");
    assert_eq!(altgr.consumed, Mods::ALT);
    let alt_l = key_press(Stroke {
        key_char: Some("l"),
        ..alt(stroke("l"))
    })
    .expect("alt-l");
    assert_eq!(alt_l.consumed, Mods::NONE);

    // A key with no name still types its text.
    let unknown = key_press(Stroke {
        key_char: Some("é"),
        ..stroke("dead_acute")
    })
    .expect("text");
    assert_eq!(
        (unknown.key, unknown.text, unknown.unshifted),
        (VtKey::Unidentified, "é", None)
    );
    assert_eq!(key_press(stroke("dead_acute")), None);
    let event = upper.event();
    assert_eq!(
        (event.key, event.mods, event.consumed_mods, event.text, event.unshifted),
        (VtKey::A, Mods::SHIFT, Mods::SHIFT, "A", Some('a'))
    );
}

/// German keystrokes in the shapes GPUI reports them (M1.U11, the automated half of the dead-key matrix): AltGr
/// characters are text and never an app chord, whatever the keymap's layout; dead keys compose.
#[test]
fn german_altgr_and_dead_keys_type_text() {
    let text = |key, key_char| Stroke {
        key_char: Some(key_char),
        ..stroke(key)
    };
    let german = KeyLayout::new([
        ('1', Chord::ctrl(Key::Char('!'))),
        ('0', Chord::ctrl(Key::Char('='))),
        (']', Chord::ctrl(Key::Char('*'))),
    ]);
    let (map, _) = Keymap::defaults().with_layout(german);

    // Windows: AltGr is Ctrl+Alt on the key's own name, with `prefer_character_input`; the input handler gets the
    // character, and the chord is no app action.
    for (key, typed) in [
        ("q", "@"),
        ("e", "€"),
        ("7", "{"),
        ("8", "["),
        ("9", "]"),
        ("0", "}"),
        ("ß", "\\"),
        ("+", "~"),
        ("<", "|"),
    ] {
        let s = alt(ctrl(text(key, typed)));
        assert_eq!(press_kind(s, true, false), Press::Text, "AltGr+{key}");
        assert_eq!(press_kind(s, true, true), Press::Text, "AltGr+{key} after a dead key");
        assert!(!matches!(route(&map, s), KeyRoute::App(_)), "AltGr+{key}");
    }
    // Windows dead keys (`^`, `´`, Shift+`´` = `` ` ``) wait for the next key, whose composed text goes to the input
    // handler too: `^` then `e` is `ê`, `^` then Space is `^`.
    for dead in [text("^", "^"), text("´", "´"), shift(text("´", "`"))] {
        assert_eq!(press_kind(dead, true, false), Press::Dead, "{dead:?}");
    }
    for composed in [
        text("e", "ê"),
        shift(text("a", "Â")),
        text("space", "^"),
        text("b", "^b"),
    ] {
        assert_eq!(press_kind(composed, false, true), Press::Text, "{composed:?}");
        assert_eq!(press_kind(composed, false, false), Press::Key, "{composed:?}");
    }
    // After a dead key, a key without text and a chord stay keys.
    let super_e = |typed| Stroke {
        super_key: true,
        ..text("e", typed)
    };
    for key in [stroke("left"), ctrl(text("c", "c")), alt(text("x", "x")), super_e("e")] {
        assert_eq!(press_kind(key, false, true), Press::Key, "{key:?}");
    }
    assert_eq!(press_kind(super_e("€"), true, false), Press::Text);

    // Linux (X11, Wayland): AltGr is no modifier GPUI reports; the key is the character it types, sent as text.
    for (s, want) in [
        (text("@", "@"), "@"),
        (text("e", "€"), "€"),
        (text("{", "{"), "{"),
        (text("[", "["), "["),
        (text("]", "]"), "]"),
        (text("}", "}"), "}"),
        (text("\\", "\\"), "\\"),
        (text("~", "~"), "~"),
        (text("|", "|"), "|"),
        (text("twosuperior", "²"), "²"),
        // Composed by GPUI: the dead key itself names no key and types nothing.
        (text("ecircumflex", "ê"), "ê"),
        (text("eacute", "é"), "é"),
        (text("asciicircum", "^"), "^"),
    ] {
        assert_eq!(press_kind(s, false, false), Press::Key, "{s:?}");
        assert!(matches!(route(&map, s), KeyRoute::Pty(_)), "{s:?}");
        assert_eq!(bytes("", s), want.as_bytes(), "{s:?}");
    }
    assert_eq!(route(&map, stroke("dead_circumflex")), KeyRoute::Ignore);
}

#[test]
fn ac_term_10_presses_belong_to_the_program_or_the_selection_never_right_click_copy() {
    use PressRoute::*;
    for (tracking, shift, button, want) in [
        (true, false, Button::Left, Program),
        (true, false, Button::Right, Program),
        (true, true, Button::Left, Select),
        (true, true, Button::Right, Ignore),
        (false, false, Button::Left, Select),
        (false, false, Button::Right, Ignore),
        (false, false, Button::Middle, Ignore),
    ] {
        assert_eq!(
            press_route(tracking, shift, button),
            want,
            "{tracking} {shift} {button:?}"
        );
    }
    assert_eq!(Button::Left.vt(), MouseButton::Left);
    assert_eq!(Button::Right.vt(), MouseButton::Right);
    assert_eq!(Button::Middle.vt(), MouseButton::Middle);
}

#[test]
fn pointer_cells_and_screen_rows() {
    let cell = (8.0, 15.0);
    assert_eq!(cell_at(0.0, 0.0, cell, (80, 24)), (0, 0));
    assert_eq!(cell_at(7.9, 14.9, cell, (80, 24)), (0, 0));
    assert_eq!(cell_at(8.0, 15.0, cell, (80, 24)), (1, 1));
    assert_eq!(cell_at(-3.0, -1.0, cell, (80, 24)), (0, 0));
    assert_eq!(cell_at(10_000.0, 10_000.0, cell, (80, 24)), (79, 23));
    assert_eq!(cell_at(5.0, 5.0, cell, (0, 0)), (0, 0));
    assert_eq!(screen_row(100, 3), 103);
    assert_eq!(screen_row(u64::MAX, 3), u32::MAX);
}

#[test]
fn selection_gestures() {
    let (drag, step) = Drag::press((3, 10), 1);
    assert_eq!(step, SelectStep::Clear);
    assert_eq!(
        drag.to((5, 11)),
        SelectStep::Select {
            gesture: Gesture::Cell,
            anchor: (3, 10),
            to: (5, 11)
        }
    );
    assert_eq!(drag.to((3, 10)), SelectStep::Clear);
    for (clicks, gesture) in [(2, Gesture::Word), (3, Gesture::Line), (300, Gesture::Line)] {
        let (drag, step) = Drag::press((3, 10), clicks);
        assert_eq!(drag.gesture, gesture);
        assert_eq!(
            step,
            SelectStep::Select {
                gesture,
                anchor: (3, 10),
                to: (3, 10)
            }
        );
    }
    assert_eq!(drag_scroll_lines(0.0, 15.0, 24), 0);
    assert_eq!(drag_scroll_lines(359.0, 15.0, 24), 0);
    assert_eq!(drag_scroll_lines(360.0, 15.0, 24), 1);
    assert_eq!(drag_scroll_lines(375.0, 15.0, 24), 2);
    assert_eq!(drag_scroll_lines(-1.0, 15.0, 24), -1);
    assert_eq!(drag_scroll_lines(-16.0, 15.0, 24), -2);
    assert_eq!(drag_scroll_lines(-1000.0, 15.0, 24), -5);
    assert_eq!(drag_scroll_lines(1000.0, 15.0, 24), 5);
}

fn sel(start: (u16, u32), end: (u16, u32), rectangle: bool) -> Selection {
    Selection { start, end, rectangle }
}

fn span(row: usize, from: usize, to: usize) -> Span {
    Span { row, from, to }
}

#[test]
fn selection_spans_in_the_viewport() {
    let grid = (10, 4);
    let forward = sel((2, 1), (4, 3), false);
    let want = vec![span(1, 2, 10), span(2, 0, 10), span(3, 0, 5)];
    assert_eq!(selection_spans(&forward, 0, grid), want);
    // Dragged up and left: the same cells.
    assert_eq!(selection_spans(&sel((4, 3), (2, 1), false), 0, grid), want);
    // Same row, right to left.
    assert_eq!(
        selection_spans(&sel((6, 2), (1, 2), false), 0, grid),
        vec![span(2, 1, 7)]
    );
    assert_eq!(
        selection_spans(&sel((6, 1), (1, 2), true), 0, grid),
        vec![span(1, 1, 7), span(2, 1, 7)]
    );
    // Scrolled: screen rows 101..=103 show as viewport rows 1..=3; rows above and below are cut.
    assert_eq!(
        selection_spans(&sel((2, 99), (4, 105), false), 100, grid),
        vec![span(0, 0, 10), span(1, 0, 10), span(2, 0, 10), span(3, 0, 10)]
    );
    assert_eq!(
        selection_spans(&sel((2, 103), (4, 104), false), 100, grid),
        vec![span(3, 2, 10)]
    );
    assert_eq!(selection_spans(&sel((0, 0), (9, 50), false), 100, grid), vec![]);
    assert_eq!(selection_spans(&sel((12, 1), (15, 1), false), 0, grid), vec![]);
    // A grid with no rows shows nothing.
    assert_eq!(selection_spans(&sel((0, 5), (3, 5), false), 5, (10, 0)), vec![]);
}

#[test]
fn wheel_lines_routes_and_buttons() {
    let mut acc = 0.0;
    assert_eq!(wheel_lines(&mut acc, Phase::Moved, 3.0, 24), 3);
    assert_eq!(wheel_lines(&mut acc, Phase::Started, 0.0, 24), 0);
    assert_eq!(acc, 0.0);
    // Touchpad fractions add up to a line.
    assert_eq!(wheel_lines(&mut acc, Phase::Moved, 0.4, 24), 0);
    assert_eq!(wheel_lines(&mut acc, Phase::Moved, 0.4, 24), 0);
    assert_eq!(wheel_lines(&mut acc, Phase::Moved, 0.4, 24), 1);
    assert_eq!(wheel_lines(&mut acc, Phase::Moved, -2.0, 24), -1);
    assert_eq!(wheel_lines(&mut acc, Phase::Ended, 5.0, 24), 0);
    // The running sum stays under a screen.
    let mut acc = 0.0;
    assert_eq!(wheel_lines(&mut acc, Phase::Moved, 30.5, 24), 30);
    assert!((acc - 6.5).abs() < 1e-4, "{acc}");

    assert_eq!(wheel_route(true, true, true), WheelRoute::Program);
    assert_eq!(wheel_route(false, true, true), WheelRoute::Arrows);
    assert_eq!(wheel_route(false, true, false), WheelRoute::Viewport);
    assert_eq!(wheel_route(false, false, true), WheelRoute::Viewport);
    assert_eq!(wheel_button(true), MouseButton::Four);
    assert_eq!(wheel_button(false), MouseButton::Five);
    assert_eq!(viewport_scroll(3), Scroll::Delta(-3));
    assert_eq!(viewport_scroll(-2), Scroll::Delta(2));
}

#[test]
fn grid_fits_the_bounds_less_padding() {
    assert_eq!(grid_size((672.0, 384.0), (16.0, 12.0), (8.0, 15.0)), (80, 24));
    assert_eq!(grid_size((671.9, 383.9), (16.0, 12.0), (8.0, 15.0)), (79, 23));
    assert_eq!(grid_size((10.0, 10.0), (16.0, 12.0), (8.0, 15.0)), (2, 1));
}

#[test]
fn strikethrough_from_the_mono_face() {
    let face = FontFile::MonoRegular.face().expect("face");
    let line = face.strikeout_metrics().expect("strikeout");
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let m = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, scale).expect("metrics");
        let em = m.size_px * m.scale / f32::from(face.units_per_em());
        let (top, thickness) = strike_line(&m).expect("strike");
        assert_eq!(thickness, (f32::from(line.thickness) * em).ceil() as u32, "@{scale}");
        assert_eq!(
            top,
            m.baseline - (f32::from(line.position) * em).round() as u32,
            "@{scale}"
        );
        assert!(top + thickness <= m.height && top < m.baseline, "@{scale}");
    }
    // A baseline beyond the cell keeps the line inside it, at the bottom; one above it, at the top.
    let m = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, 1.0).expect("metrics");
    let (top, thickness) = strike_line(&CellMetrics { baseline: 100, ..m }).expect("strike");
    assert_eq!(top + thickness, m.height);
    assert_eq!(strike_line(&CellMetrics { baseline: 0, ..m }).map(|s| s.0), Some(0));
}

#[test]
fn drain_turns_last_the_spec_pacing() {
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(repo().join("docs/ui/ui-spec.toml")).expect("ui-spec")).expect("toml");
    let ms = spec["motion"]["drain_pacing_ms"].as_integer().expect("drain_pacing_ms");
    assert_eq!(DRAIN_PACING, Duration::from_millis(ms as u64));
    let t = Instant::now();
    let turn = DrainTurn::start(t);
    assert!(turn.more(t));
    assert!(turn.more(t + DRAIN_PACING - Duration::from_micros(1)));
    assert!(!turn.more(t + DRAIN_PACING));
}

fn cell(text: &str) -> Cell {
    Cell {
        text: text.into(),
        width: CellWidth::Narrow,
        fg: Rgb::hex(0xd0d0d0),
        bg: None,
        attrs: Attrs::default(),
        underline: Underline::None,
        underline_color: None,
    }
}

fn row(texts: &[&str]) -> Vec<Cell> {
    texts.iter().map(|t| cell(t)).collect()
}

/// Box drawing, blocks, braille and powerline (`ui::sprites::is_sprite`'s ranges).
fn sprite(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| matches!(c as u32, 0x2500..=0x259F | 0x2800..=0x28FF | 0xE0B0..=0xE0BF))
}

const CLAUDE: &str = "\u{EC82}";

#[test]
fn icon_cells_one_when_followed_two_when_spaced() {
    assert_eq!(icon_cells(&row(&[CLAUDE, "|"]), 0, sprite), Some(1));
    assert_eq!(icon_cells(&row(&[CLAUDE, " "]), 0, sprite), Some(2));
    assert_eq!(icon_cells(&row(&[CLAUDE, ""]), 0, sprite), Some(2));
    assert_eq!(icon_cells(&row(&["a", CLAUDE]), 1, sprite), Some(2));
    let mut wide = row(&[CLAUDE, "|"]);
    wide[0].width = CellWidth::Wide;
    assert_eq!(icon_cells(&wide, 0, sprite), Some(2));
    // Powerline is a sprite, `a` and a cluster are text, U+10FFFD is not in the symbols font.
    assert_eq!(icon_cells(&row(&["\u{E0B0}", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&["a", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&["\u{EC82}\u{EC81}", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&["\u{10FFFD}", " "]), 0, sprite), None);
    assert_eq!(icon_cells(&row(&[]), 0, sprite), None);
}

#[test]
fn text_runs_split_around_icons() {
    let plain = row(&["a", "b"]);
    assert_eq!(
        split_run(&plain, 0, "ab", false, sprite),
        vec![RunPiece::Text { x: 0, range: 0..2 }]
    );
    let r = row(&["x", "a", CLAUDE, "|", "b"]);
    let text = format!("a{CLAUDE}|b");
    assert_eq!(
        split_run(&r, 1, &text, false, sprite),
        vec![
            RunPiece::Text { x: 1, range: 0..1 },
            RunPiece::Icon {
                x: 2,
                c: '\u{EC82}',
                cells: 1
            },
            RunPiece::Text { x: 3, range: 4..6 },
        ]
    );
    // An icon at the end of a run, before a blank, gets two cells.
    let r = row(&["a", CLAUDE, " "]);
    assert_eq!(
        split_run(&r, 0, &format!("a{CLAUDE}"), false, sprite),
        vec![
            RunPiece::Text { x: 0, range: 0..1 },
            RunPiece::Icon {
                x: 1,
                c: '\u{EC82}',
                cells: 2
            },
        ]
    );
    // An icon first, then text; and text the cells do not hold stays one text piece from where they differ.
    let r = row(&[CLAUDE, "|"]);
    assert_eq!(
        split_run(&r, 0, &format!("{CLAUDE}|z"), false, sprite),
        vec![
            RunPiece::Icon {
                x: 0,
                c: '\u{EC82}',
                cells: 1
            },
            RunPiece::Text { x: 1, range: 3..5 },
        ]
    );
    let r = row(&[CLAUDE]);
    assert_eq!(
        split_run(&r, 0, &format!("{CLAUDE}z"), false, sprite),
        vec![
            RunPiece::Icon {
                x: 0,
                c: '\u{EC82}',
                cells: 2
            },
            RunPiece::Text { x: 1, range: 3..4 },
        ]
    );
}

/// Claude Code's `[✔]`: the heavy check mark JetBrains Mono lacks is its own piece, one cell wide as the VT says;
/// the brackets around it stay text.
#[test]
fn text_runs_split_around_graphemes_the_mono_font_lacks() {
    let r = row(&["[", "\u{2714}", "]", "a"]);
    let text = "[\u{2714}]a";
    let fallback = RunPiece::Fallback {
        x: 1,
        range: 1..4,
        cells: 1,
    };
    assert_eq!(
        split_run(&r, 0, text, false, sprite),
        vec![
            RunPiece::Text { x: 0, range: 0..1 },
            fallback.clone(),
            RunPiece::Text { x: 2, range: 4..6 },
        ]
    );
    assert_eq!(
        split_run(&r, 0, text, true, sprite)[1],
        fallback,
        "the italic face lacks it too"
    );
    // A wide emoji fits its two cells; VS16 asks for emoji presentation even of a character the font has.
    let mut wide = row(&["\u{1F600}", ""]);
    wide[0].width = CellWidth::Wide;
    assert_eq!(fallback_cells(&wide, 0, false, sprite), Some(2));
    assert_eq!(fallback_cells(&row(&["#\u{FE0F}"]), 0, false, sprite), Some(1));
    // Letters, sprites, icons and empty cells are not fallback glyphs.
    for text in ["a", "é", "\u{2500}", CLAUDE, ""] {
        assert_eq!(fallback_cells(&row(&[text]), 0, false, sprite), None, "{text:?}");
    }
}

#[test]
fn fallback_glyphs_shrink_to_their_cells_never_grow() {
    // An 8×17 cell with its baseline 13 px down (JetBrains Mono at 13 px).
    let cell = (8, 17);
    // Fits as is.
    assert_eq!(fallback_shrink(8.0, 12.0, 3.0, 1, cell, 13), 1.0);
    // An advance of 16 px into one cell, or two.
    assert_eq!(fallback_shrink(16.0, 12.0, 3.0, 1, cell, 13), 0.5);
    assert_eq!(fallback_shrink(16.0, 12.0, 3.0, 2, cell, 13), 1.0);
    // A tall ascent or a deep descent shrinks it under the baseline.
    assert_eq!(fallback_shrink(6.0, 26.0, 3.0, 1, cell, 13), 0.5);
    assert_eq!(fallback_shrink(6.0, 12.0, 8.0, 1, cell, 13), 0.5);
}

/// The device-px box `fit` puts the outline of `c` in, from the first cell's left edge and top.
fn ink_box(c: char, fit: IconFit, scale: f32) -> (f32, f32, f32, f32) {
    let face = FontFile::Icons.face().expect("icons");
    let b = face
        .glyph_bounding_box(face.glyph_index(c).expect("glyph"))
        .expect("outline");
    let s = fit.size * scale / f32::from(face.units_per_em());
    let (x, y) = (fit.x * scale, fit.baseline * scale);
    (
        x + f32::from(b.x_min) * s,
        y - f32::from(b.y_max) * s,
        x + f32::from(b.x_max) * s,
        y - f32::from(b.y_min) * s,
    )
}

#[derive(serde::Deserialize)]
struct Manifest {
    grid: Grid,
    scale: Vec<ScaleRow>,
    glyph: Vec<Glyph>,
}

#[derive(serde::Deserialize)]
struct Grid {
    cols: u16,
    rows: u16,
}

#[derive(serde::Deserialize)]
struct ScaleRow {
    scale: f32,
}

#[derive(serde::Deserialize)]
struct Glyph {
    id: String,
    cp: u32,
    render: String,
    row: usize,
    col: usize,
    cells: usize,
}

fn fixture_dir() -> PathBuf {
    repo().join("crates/zookeepr-testkit/fixtures/fonts")
}

fn manifest() -> Manifest {
    let text = std::fs::read_to_string(fixture_dir().join("manifest.toml")).expect("manifest");
    toml::from_str(&text).expect("parse manifest")
}

#[test]
fn ac_term_06_font_fixture_icons_fit_their_cells_at_every_scale() {
    let m = manifest();
    let mut term = Terminal::new(m.grid.cols, m.grid.rows, Hooks::new()).expect("terminal");
    term.write(&std::fs::read(fixture_dir().join("font-fixture.vt")).expect("fixture vt"));
    let frame = RenderState::new()
        .expect("render state")
        .render(&mut term, Instant::now())
        .expect("frame");
    let mut icons = 0;
    for g in &m.glyph {
        let cells = &frame.rows[g.row - 1].cells;
        let c = char::from_u32(g.cp).expect("codepoint");
        assert_eq!(cells[g.col - 1].text, c.to_string(), "{}: replayed cell", g.id);
        let fitted = icon_cells(cells, g.col - 1, sprite);
        if g.render != "icon-fit" {
            assert_eq!(fitted, None, "{}: sprites are not fitted", g.id);
            continue;
        }
        icons += 1;
        assert_eq!(fitted, Some(g.cells), "{}: cells", g.id);
        for s in &m.scale {
            let cm = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, s.scale).expect("metrics");
            let fit = fit_icon(c, g.cells, (cm.advance, cm.height), s.scale).expect("fit");
            let (x0, y0, x1, y1) = ink_box(c, fit, s.scale);
            let (w, h) = ((cm.advance as usize * g.cells) as f32, cm.height as f32);
            let eps = 1e-3;
            assert!(
                x0 >= ICON_INSET - eps
                    && y0 >= ICON_INSET - eps
                    && x1 <= w - ICON_INSET + eps
                    && y1 <= h - ICON_INSET + eps,
                "{} @{}: ink {:?} outside {w}x{h}",
                g.id,
                s.scale,
                (x0, y0, x1, y1)
            );
            // Centred in its box, and as large as the box allows on at least one axis share.
            assert!(
                ((x0 - 0.0) - (w - x1)).abs() < 0.01,
                "{} @{}: not centred across",
                g.id,
                s.scale
            );
            assert!(
                ((y0 - 0.0) - (h - y1)).abs() < 0.01,
                "{} @{}: not centred down",
                g.id,
                s.scale
            );
            let filled = ((x1 - x0) / (w * if g.cells > 1 { 0.75 } else { 0.9 }).min(w - 2.0))
                .max((y1 - y0) / (h * 0.72).min(h - 2.0));
            assert!((filled - 1.0).abs() < 0.01, "{} @{}: fills {filled}", g.id, s.scale);
        }
    }
    assert_eq!(icons, 22);
}

#[test]
fn two_cells_fit_a_larger_icon_than_one() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let cm = CellMetrics::terminal(TerminalFont::DEFAULT, ZoomStep::DEFAULT, scale).expect("metrics");
        let one = fit_icon('\u{EC82}', 1, (cm.advance, cm.height), scale).expect("fit");
        let two = fit_icon('\u{EC82}', 2, (cm.advance, cm.height), scale).expect("fit");
        assert!(two.size > one.size, "@{scale}: {} <= {}", two.size, one.size);
    }
    assert_eq!(fit_icon('a', 1, (8, 15), 1.0), None);
}

/// Ink width and height of `c` fitted into `cells` cells of `cell` device px at scale 1.
fn ink_size(c: char, cells: usize, cell: (u32, u32)) -> (f32, f32) {
    let fit = fit_icon(c, cells, cell, 1.0).expect("fit");
    let (x0, y0, x1, y1) = ink_box(c, fit, 1.0);
    (x1 - x0, y1 - y0)
}

#[test]
fn icon_fit_shares_and_inset_bind_where_they_are_smallest() {
    let c = '\u{EC82}';
    let near = |got: f32, want: f32, what: &str| assert!((got - want).abs() < 0.01, "{what}: {got} != {want}");
    // Narrow tall cells: the width share binds, 3/4 of two cells and 9/10 of one.
    near(ink_size(c, 2, (10, 60)).0, 15.0, "two cells, width share");
    near(ink_size(c, 1, (30, 90)).0, 27.0, "one cell, width share");
    // …unless the 1 px inset on each side is tighter.
    near(ink_size(c, 1, (10, 60)).0, 8.0, "one cell, inset");
    // Wide short cells: the height share binds, then the inset.
    near(ink_size(c, 1, (60, 15)).1, 10.8, "height share");
    near(ink_size(c, 1, (60, 6)).1, 4.0, "height inset");
}

/// The release the terminal view sends on key-up: nothing in legacy mode; in win32-input mode (ConPTY's 9001) a
/// key-up record, without which the console host reads `dd` as `ddd`.
#[test]
fn key_release_encodes_a_record_only_in_win32_input_mode() {
    let press = key_press(Stroke {
        key: "d",
        key_char: Some("d"),
        ..Stroke::default()
    })
    .expect("key press");
    let encode = |setup: &str, event: zookeepr_vt::input::KeyEvent<'_>| {
        let mut t = Terminal::new(80, 24, Hooks::new()).expect("terminal");
        t.write(setup.as_bytes());
        let mut enc = KeyEncoder::new().expect("encoder");
        enc.set_from_terminal(&t).expect("sync");
        let mut out = Vec::new();
        enc.encode(&event, &mut out).expect("encode");
        String::from_utf8(out).expect("utf-8")
    };
    assert_eq!(encode("", press.event()), "d");
    assert_eq!(encode("", press.release()), "", "legacy mode sends no release");
    let down = encode("\x1b[?9001h", press.event());
    let up = encode("\x1b[?9001h", press.release());
    let fields = |record: &str| -> Vec<String> {
        record
            .strip_prefix("\x1b[")
            .and_then(|r| r.strip_suffix('_'))
            .unwrap_or_else(|| panic!("not a win32 record: {record:?}"))
            .split(';')
            .map(str::to_owned)
            .collect()
    };
    let (down, up) = (fields(&down), fields(&up));
    assert_eq!(down[3], "1", "the press is a key-down record: {down:?}");
    assert_eq!(up[3], "0", "the release is a key-up record: {up:?}");
    assert_eq!(down[0], up[0], "the same virtual key");
}
