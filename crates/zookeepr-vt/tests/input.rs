//! Input encoders (M1.T3): key (legacy, kitty, modifyOtherKeys, win32-input), mouse, focus and paste (AC-VT-25).
#![cfg(any(target_os = "linux", target_os = "windows"))]

use zookeepr_vt::input::*;
use zookeepr_vt::{Hooks, Terminal};

/// A terminal that has parsed `setup`, as the app's mirror would.
fn mirror(setup: &str) -> Terminal {
    let mut t = Terminal::new(80, 24, Hooks::new()).unwrap();
    t.write(setup.as_bytes());
    t
}

fn text_key(key: Key, mods: Mods, text: &'static str, unshifted: char) -> KeyEvent<'static> {
    KeyEvent {
        mods,
        text,
        unshifted: Some(unshifted),
        ..KeyEvent::press(key)
    }
}

fn a() -> KeyEvent<'static> {
    text_key(Key::A, Mods::NONE, "a", 'a')
}

fn bare(key: Key, mods: Mods) -> KeyEvent<'static> {
    KeyEvent {
        mods,
        ..KeyEvent::press(key)
    }
}

/// What the key encoder emits for each event, after syncing with `setup` parsed by a fresh mirror.
fn keys(setup: &str, events: &[KeyEvent<'_>]) -> Vec<Vec<u8>> {
    let t = mirror(setup);
    let mut enc = KeyEncoder::new().unwrap();
    enc.set_from_terminal(&t).unwrap();
    events
        .iter()
        .map(|e| {
            let mut out = Vec::new();
            let n = enc.encode(e, &mut out).unwrap();
            assert_eq!(n, out.len());
            out
        })
        .collect()
}

fn key1(setup: &str, event: KeyEvent<'_>) -> Vec<u8> {
    keys(setup, &[event]).remove(0)
}

#[test]
fn legacy_keys() {
    let ctrl_c = text_key(Key::C, Mods::CTRL, "", 'c');
    let release_a = KeyEvent {
        action: KeyAction::Release,
        ..a()
    };
    let got = keys(
        "",
        &[
            a(),
            ctrl_c,
            bare(Key::ArrowUp, Mods::NONE),
            bare(Key::Enter, Mods::NONE),
            bare(Key::Backspace, Mods::NONE),
            bare(Key::Escape, Mods::NONE),
            bare(Key::F1, Mods::NONE),
            bare(Key::Tab, Mods::SHIFT),
            text_key(Key::A, Mods::ALT, "a", 'a'),
            bare(Key::ArrowUp, Mods::CTRL),
            release_a,
        ],
    );
    let want: [&[u8]; 11] = [
        b"a",
        b"\x03",
        b"\x1b[A",
        b"\r",
        b"\x7f",
        b"\x1b",
        b"\x1bOP",
        b"\x1b[Z",
        b"\x1ba",
        b"\x1b[1;5A",
        b"",
    ];
    assert_eq!(got, want);
}

#[test]
fn cursor_key_application_mode_follows_the_mirror() {
    let t = &mut mirror("");
    let mut enc = KeyEncoder::new().unwrap();
    let up = bare(Key::ArrowUp, Mods::NONE);
    let mut out = Vec::new();
    enc.set_from_terminal(t).unwrap();
    enc.encode(&up, &mut out).unwrap();
    t.write(b"\x1b[?1h");
    enc.set_from_terminal(t).unwrap();
    enc.encode(&up, &mut out).unwrap();
    t.write(b"\x1b[?1l");
    enc.set_from_terminal(t).unwrap();
    enc.encode(&up, &mut out).unwrap();
    assert_eq!(out, b"\x1b[A\x1bOA\x1b[A");
}

#[test]
fn kitty_disambiguate() {
    let got = keys(
        "\x1b[>1u",
        &[
            a(),
            bare(Key::Escape, Mods::NONE),
            text_key(Key::C, Mods::CTRL, "", 'c'),
            bare(Key::Tab, Mods::SHIFT),
            text_key(Key::A, Mods::ALT, "a", 'a'),
            bare(Key::ArrowUp, Mods::CTRL),
        ],
    );
    let want: [&[u8]; 6] = [
        b"a",
        b"\x1b[27u",
        b"\x1b[99;5u",
        b"\x1b[9;2u",
        b"\x1b[97;3u",
        b"\x1b[1;5A",
    ];
    assert_eq!(got, want);
}

#[test]
fn kitty_report_events_and_all_keys() {
    // Flags 11 = disambiguate + report events + report all keys as escape codes.
    let release_a = KeyEvent {
        action: KeyAction::Release,
        ..a()
    };
    let repeat_a = KeyEvent {
        action: KeyAction::Repeat,
        ..a()
    };
    let got = keys(
        "\x1b[>11u",
        &[
            a(),
            release_a,
            repeat_a,
            bare(Key::Enter, Mods::NONE),
            bare(Key::ArrowUp, Mods::NONE),
        ],
    );
    let want: [&[u8]; 5] = [
        b"\x1b[97u",
        b"\x1b[97;1:3u",
        b"\x1b[97;1:2u",
        b"\x1b[13u",
        b"\x1b[1;1:1A",
    ];
    assert_eq!(got, want);
}

#[test]
fn modify_other_keys_state_2() {
    let got = keys(
        "\x1b[>4;2m",
        &[
            text_key(Key::Comma, Mods::CTRL, ",", ','),
            text_key(Key::A, Mods::CTRL, "a", 'a'),
            text_key(Key::A, Mods::CTRL | Mods::SHIFT, "A", 'a'),
            bare(Key::Tab, Mods::SHIFT),
            a(),
        ],
    );
    let want: [&[u8]; 5] = [
        b"\x1b[27;5;44~",
        b"\x1b[27;5;97~",
        b"\x1b[27;6;65~",
        b"\x1b[27;2;9~",
        b"a",
    ];
    assert_eq!(got, want);
    // Without the mode, the same key is encoded as CSI u instead.
    assert_eq!(key1("", text_key(Key::Comma, Mods::CTRL, ",", ',')), b"\x1b[44;5u");
}

/// A win32-input record: `CSI` then six numeric fields separated by `;`, then `_`.
fn win32_fields(seq: &[u8]) -> Option<Vec<u32>> {
    let body = seq.strip_prefix(b"\x1b[")?.strip_suffix(b"_")?;
    let fields: Vec<u32> = std::str::from_utf8(body)
        .ok()?
        .split(';')
        .map(|f| f.parse().ok())
        .collect::<Option<_>>()?;
    (fields.len() == 6).then_some(fields)
}

#[test]
fn mode_9001_encoder_reapplied_and_painted() {
    let mut t = mirror("");
    let mut enc = KeyEncoder::new().unwrap();
    let mut out = Vec::new();

    // Mode off: the plain byte.
    enc.set_from_terminal(&t).unwrap();
    enc.encode(&a(), &mut out).unwrap();
    assert_eq!(out, b"a");

    // `ESC[?9001h`: one `set_from_terminal` is enough, because it reapplies the win32 option itself (libghostty's
    // own call resets it to false).
    t.write(b"\x1b[?9001h");
    enc.set_from_terminal(&t).unwrap();
    out.clear();
    enc.encode(&a(), &mut out).unwrap();
    let fields =
        win32_fields(&out).unwrap_or_else(|| panic!("not a win32-input record: {:?}", out.escape_ascii().to_string()));
    // Vk 'A', scan code 0x1e, character 'a', key down, no modifiers, repeat 1.
    assert_eq!(fields, [65, 30, 97, 1, 0, 1]);

    // Another sync with the mode still set keeps it set.
    enc.set_from_terminal(&t).unwrap();
    out.clear();
    enc.encode(&a(), &mut out).unwrap();
    assert!(win32_fields(&out).is_some());

    // `ESC[?9001l`: back to `a`.
    t.write(b"\x1b[?9001l");
    enc.set_from_terminal(&t).unwrap();
    out.clear();
    enc.encode(&a(), &mut out).unwrap();
    assert_eq!(out, b"a");

    // A fresh mirror that has only parsed the mode (what a paint of a daemon terminal with 9001 set replays)
    // encodes win32-input before any further live byte.
    let fresh = mirror("\x1b[?9001h");
    let mut enc = KeyEncoder::new().unwrap();
    enc.set_from_terminal(&fresh).unwrap();
    out.clear();
    enc.encode(&a(), &mut out).unwrap();
    assert_eq!(win32_fields(&out).unwrap(), [65, 30, 97, 1, 0, 1]);
}

#[test]
fn win32_records_for_release_modifiers_and_given_scan_data() {
    let release = KeyEvent {
        action: KeyAction::Release,
        ..a()
    };
    let slash = KeyEvent {
        win32: Some(Win32Key {
            virtual_key: 0xBF,
            scan_code: 0x35,
            extended: false,
            unicode_char: Some(u16::from(b'/')),
        }),
        ..text_key(Key::Slash, Mods::NONE, "/", '/')
    };
    let got = keys(
        "\x1b[?9001h",
        &[
            release,
            text_key(Key::C, Mods::CTRL, "", 'c'),
            bare(Key::ArrowUp, Mods::NONE),
            slash,
        ],
    );
    let fields: Vec<_> = got.iter().map(|g| win32_fields(g).unwrap()).collect();
    assert_eq!(fields[0], [65, 30, 97, 0, 0, 1], "key up has Kd 0");
    assert_eq!(fields[1][4], 0x08, "Ctrl is LEFT_CTRL_PRESSED");
    assert_eq!(fields[2][..2], [38, 72], "up arrow is VK_UP, scan 0x48");
    assert_eq!(fields[2][4], 0x100, "arrows carry ENHANCED_KEY");
    assert_eq!(fields[3], [0xBF, 0x35, 47, 1, 0, 1], "explicit Win32Key wins");
}

#[test]
fn kitty_flags_take_precedence_over_win32_input() {
    let got = keys("\x1b[?9001h\x1b[>1u", &[bare(Key::Escape, Mods::NONE)]);
    assert_eq!(got[0], b"\x1b[27u");
}

#[test]
fn win32_rejects_out_of_range_codes() {
    let t = mirror("\x1b[?9001h");
    let mut enc = KeyEncoder::new().unwrap();
    enc.set_from_terminal(&t).unwrap();
    let bad = KeyEvent {
        win32: Some(Win32Key {
            virtual_key: 0x100,
            ..Win32Key::default()
        }),
        ..a()
    };
    let mut out = Vec::new();
    let err = enc.encode(&bad, &mut out).unwrap_err();
    assert_eq!(err.op(), "ghostty_key_event_set_win32");
    assert!(out.is_empty());
    // The encoder stays usable.
    enc.encode(&a(), &mut out).unwrap();
    assert!(win32_fields(&out).is_some());
}

#[test]
fn composing_and_modifier_only_keys_encode_nothing() {
    let composing = KeyEvent { composing: true, ..a() };
    let got = keys("", &[composing, bare(Key::ShiftLeft, Mods::SHIFT)]);
    assert_eq!(got, [b"" as &[u8], b""]);
}

#[test]
fn text_longer_than_the_stack_buffer_is_encoded_whole() {
    // The text of one key event (e.g. an IME commit) can exceed the 128-byte first attempt.
    let text = "é".repeat(300);
    let event = KeyEvent { text: &text, ..a() };
    let t = mirror("");
    let mut enc = KeyEncoder::new().unwrap();
    enc.set_from_terminal(&t).unwrap();
    let mut out = b"keep".to_vec();
    let n = enc.encode(&event, &mut out).unwrap();
    assert_eq!(n, text.len());
    assert_eq!(&out[..4], b"keep");
    assert_eq!(&out[4..], text.as_bytes());
    // The event no longer refers to that text.
    out.clear();
    enc.encode(&bare(Key::Enter, Mods::NONE), &mut out).unwrap();
    assert_eq!(out, b"\r");
}

// ---- mouse ----

/// 800×480 surface, 10×20 px cells, 4 px left and 2 px top padding.
const GEOMETRY: MouseGeometry = MouseGeometry {
    screen_width: 800,
    screen_height: 480,
    cell_width: 10,
    cell_height: 20,
    padding_top: 2,
    padding_bottom: 0,
    padding_left: 4,
    padding_right: 0,
};

fn mouse(action: MouseAction, button: Option<MouseButton>, x: f32, y: f32) -> MouseEvent {
    MouseEvent {
        action,
        button,
        mods: Mods::NONE,
        x,
        y,
    }
}

fn press(button: MouseButton, x: f32, y: f32) -> MouseEvent {
    mouse(MouseAction::Press, Some(button), x, y)
}

fn motion(x: f32, y: f32) -> MouseEvent {
    mouse(MouseAction::Motion, None, x, y)
}

/// A mouse encoder synced with `setup` and `GEOMETRY`.
fn mouse_encoder(setup: &str) -> MouseEncoder {
    let t = mirror(setup);
    let mut enc = MouseEncoder::new().unwrap();
    enc.set_from_terminal(&t).unwrap();
    enc.set_geometry(&GEOMETRY).unwrap();
    enc
}

fn mouse_bytes(enc: &mut MouseEncoder, event: MouseEvent) -> Vec<u8> {
    let mut out = Vec::new();
    let n = enc.encode(&event, &mut out).unwrap();
    assert_eq!(n, out.len());
    out
}

#[test]
fn mouse_sgr_at_pixel_positions() {
    let mut enc = mouse_encoder("\x1b[?1000h\x1b[?1006h");
    // (39, 47): x - 4 padding = 35 → column 3; y - 2 = 45 → row 2; SGR is 1-based.
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Left, 39.0, 47.0)),
        b"\x1b[<0;4;3M"
    );
    assert_eq!(
        mouse_bytes(
            &mut enc,
            mouse(MouseAction::Release, Some(MouseButton::Left), 39.0, 47.0)
        ),
        b"\x1b[<0;4;3m"
    );
    // The first pixel of the grid, and the last pixel of cell (0,0): the same cell.
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Left, 4.0, 2.0)),
        b"\x1b[<0;1;1M"
    );
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Left, 13.9, 21.9)),
        b"\x1b[<0;1;1M"
    );
    // One pixel further crosses into the next cell in each axis.
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Left, 14.0, 22.0)),
        b"\x1b[<0;2;2M"
    );
    // Button codes and modifiers: right = 2, shift +4; wheel up = 64.
    let shift_right = MouseEvent {
        mods: Mods::SHIFT,
        ..press(MouseButton::Right, 4.0, 2.0)
    };
    assert_eq!(mouse_bytes(&mut enc, shift_right), b"\x1b[<6;1;1M");
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Four, 100.0, 100.0)),
        b"\x1b[<64;10;5M"
    );
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Five, 100.0, 100.0)),
        b"\x1b[<65;10;5M"
    );
}

#[test]
fn mouse_sgr_pixels_reports_pixels_inside_the_padding() {
    let mut enc = mouse_encoder("\x1b[?1003h\x1b[?1016h");
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Left, 39.0, 47.0)),
        b"\x1b[<0;35;45M"
    );
    // Pixel reports are not deduplicated by cell: every motion is written.
    assert_eq!(mouse_bytes(&mut enc, motion(100.0, 100.0)), b"\x1b[<35;96;98M");
    assert_eq!(mouse_bytes(&mut enc, motion(101.0, 100.0)), b"\x1b[<35;97;98M");
}

#[test]
fn mouse_x10_default_format() {
    let mut enc = mouse_encoder("\x1b[?1000h");
    // ESC [ M, then button + 32, column + 33, row + 33.
    assert_eq!(
        mouse_bytes(&mut enc, press(MouseButton::Left, 39.0, 47.0)),
        b"\x1b[M $#"
    );
}

#[test]
fn mouse_motion_is_reported_only_on_entering_a_new_cell() {
    let mut enc = mouse_encoder("\x1b[?1003h\x1b[?1006h");
    assert_eq!(mouse_bytes(&mut enc, motion(100.0, 100.0)), b"\x1b[<35;10;5M");
    assert_eq!(mouse_bytes(&mut enc, motion(101.0, 101.0)), b"");
    assert_eq!(mouse_bytes(&mut enc, motion(120.0, 101.0)), b"\x1b[<35;12;5M");
    // `reset` forgets the cell.
    enc.reset().unwrap();
    assert_eq!(mouse_bytes(&mut enc, motion(121.0, 101.0)), b"\x1b[<35;12;5M");
}

#[test]
fn mouse_tracking_mode_decides_what_is_reported() {
    // No tracking: nothing, whatever the event.
    let mut off = mouse_encoder("\x1b[?1006h");
    assert_eq!(mouse_bytes(&mut off, press(MouseButton::Left, 39.0, 47.0)), b"");

    // Normal tracking (1000): no motion at all.
    let mut normal = mouse_encoder("\x1b[?1000h\x1b[?1006h");
    assert_eq!(mouse_bytes(&mut normal, motion(100.0, 100.0)), b"");

    // Button tracking (1002): bare motion is not reported; a drag is, once the app says a button is held.
    let mut button = mouse_encoder("\x1b[?1002h\x1b[?1006h");
    assert_eq!(mouse_bytes(&mut button, motion(100.0, 100.0)), b"");
    button.set_any_button_pressed(true).unwrap();
    let drag = mouse(MouseAction::Motion, Some(MouseButton::Left), 100.0, 100.0);
    assert_eq!(mouse_bytes(&mut button, drag), b"\x1b[<32;10;5M");
}

#[test]
fn mouse_geometry_needs_a_cell_size() {
    let mut enc = MouseEncoder::new().unwrap();
    let bad = MouseGeometry {
        cell_width: 0,
        ..GEOMETRY
    };
    assert_eq!(
        enc.set_geometry(&bad).unwrap_err().op(),
        "ghostty_mouse_encoder_set(SIZE)"
    );
    enc.set_geometry(&GEOMETRY).unwrap();
}

// ---- focus ----

#[test]
fn focus_in_and_out() {
    let mut out = Vec::new();
    assert_eq!(encode_focus(FocusEvent::Gained, &mut out).unwrap(), 3);
    assert_eq!(encode_focus(FocusEvent::Lost, &mut out).unwrap(), 3);
    assert_eq!(out, b"\x1b[I\x1b[O");
}

#[test]
fn focus_and_paste_modes_are_read_from_the_mirror() {
    let t = mirror("");
    assert_eq!(
        (t.mode(FOCUS_REPORTING), t.mode(BRACKETED_PASTE)),
        (Ok(false), Ok(false))
    );
    let t = mirror("\x1b[?1004h\x1b[?2004h");
    assert_eq!((t.mode(FOCUS_REPORTING), t.mode(BRACKETED_PASTE)), (Ok(true), Ok(true)));
}

// ---- paste ----

fn paste(text: &[u8], bracketed: bool, allow_unsafe: bool) -> Result<Vec<u8>, PasteError> {
    let mut data = text.to_vec();
    let mut out = Vec::new();
    encode_paste(&mut data, bracketed, allow_unsafe, &mut out).map(|n| {
        assert_eq!(n, out.len());
        out
    })
}

#[test]
fn bracketed_paste_wraps_and_keeps_newlines() {
    assert_eq!(paste(b"hello", true, false).unwrap(), b"\x1b[200~hello\x1b[201~");
    // Inside the brackets a newline cannot run a command, so a multi-line paste is safe and untouched.
    assert_eq!(
        paste(b"a\nb\r\nc", true, false).unwrap(),
        b"\x1b[200~a\nb\r\nc\x1b[201~"
    );
    assert_eq!(paste(b"", true, false).unwrap(), b"\x1b[200~\x1b[201~");
}

#[test]
fn unbracketed_paste_turns_newlines_into_returns_only_when_allowed() {
    assert_eq!(paste(b"ls -la", false, false).unwrap(), b"ls -la");
    assert_eq!(paste(b"", false, false).unwrap(), b"");
    // A newline would run the line: refused, nothing written…
    assert_eq!(paste(b"rm -rf x\n", false, false), Err(PasteError::Unsafe));
    assert_eq!(paste(b"a\rb", false, false), Err(PasteError::Unsafe));
    // …until the caller has confirmed with the user.
    assert_eq!(paste(b"a\nb\n", false, true).unwrap(), b"a\rb\r");
}

#[test]
fn paste_containing_the_bracket_terminator_is_unsafe() {
    let evil = b"x\x1b[201~rm -rf /\n";
    assert!(!paste_is_safe(evil, true));
    assert!(!paste_is_safe(evil, false));
    let mut out = Vec::new();
    assert_eq!(
        encode_paste(&mut evil.to_vec(), true, false, &mut out),
        Err(PasteError::Unsafe)
    );
    assert!(out.is_empty(), "a refused paste writes nothing");
    // Confirmed anyway: the ESC is neutralised, so the terminator cannot close the bracket early.
    assert_eq!(paste(evil, true, true).unwrap(), b"\x1b[200~x [201~rm -rf /\n\x1b[201~");
}

#[test]
fn paste_safety_rule_depends_on_the_bracket() {
    assert!(paste_is_safe(b"plain text", false));
    assert!(paste_is_safe(b"plain text", true));
    assert!(!paste_is_safe(b"two\nlines", false));
    assert!(!paste_is_safe(b"cr\rhere", false));
    assert!(paste_is_safe(b"two\nlines", true));
    // Other escape sequences and a lone ESC are not the terminator.
    assert!(paste_is_safe(b"\x1b[200~ \x1b[201 \x1b[31m \x1b", true));
    // A terminator split across an earlier ESC is still found.
    assert!(!paste_is_safe(b"\x1b\x1b\x1b[201~", true));
    assert!(!paste_is_safe(b"\x1b[201~", true));
}

#[test]
fn paste_replaces_control_bytes_with_spaces() {
    assert_eq!(
        paste(b"a\x00b\x1b[31mc\x7fd", true, false).unwrap(),
        b"\x1b[200~a b [31mc d\x1b[201~"
    );
}

#[test]
fn large_paste_is_encoded_whole() {
    let text: Vec<u8> = (0..300_000).map(|i| b'a' + (i % 26) as u8).collect();
    let out = paste(&text, true, false).unwrap();
    assert_eq!(out.len(), text.len() + 12);
    assert_eq!(&out[..6], b"\x1b[200~");
    assert_eq!(&out[6..6 + text.len()], &text[..]);
    assert_eq!(&out[out.len() - 6..], b"\x1b[201~");
}
