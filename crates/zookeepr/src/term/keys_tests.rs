use super::*;

fn terminal(modes: &str) -> Terminal {
    let mut vt = Terminal::new(80, 24, zookeepr_vt::Hooks::new()).expect("a terminal");
    vt.write(modes.as_bytes());
    vt
}

fn bytes(vt: &Terminal, names: &[&str]) -> Vec<Vec<u8>> {
    let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    encode(vt, &parse_all(&names).expect("keys")).unwrap_or_else(|err| panic!("{names:?}: {err:?}"))
}

fn one(vt: &Terminal, name: &str) -> String {
    String::from_utf8(bytes(vt, &[name]).concat()).expect("utf-8")
}

#[test]
fn legacy_encodings() {
    let vt = terminal("");
    for (name, expected) in [
        ("ctrl+c", "\x03"),
        ("Ctrl+C", "\x03"),
        ("ctrl+d", "\x04"),
        ("ctrl+u", "\x15"),
        ("ctrl+l", "\x0c"),
        ("esc", "\x1b"),
        ("enter", "\r"),
        ("tab", "\t"),
        ("shift+tab", "\x1b[Z"),
        ("backspace", "\x7f"),
        ("up", "\x1b[A"),
        ("down", "\x1b[B"),
        ("left", "\x1b[D"),
        ("right", "\x1b[C"),
        ("home", "\x1b[H"),
        ("end", "\x1b[F"),
        ("pageup", "\x1b[5~"),
        ("pgdn", "\x1b[6~"),
        ("delete", "\x1b[3~"),
        ("f1", "\x1bOP"),
        ("f5", "\x1b[15~"),
        ("ctrl+up", "\x1b[1;5A"),
        ("alt+x", "\x1bx"),
        ("y", "y"),
        ("Y", "Y"),
        ("shift+y", "Y"),
        ("1", "1"),
        ("/", "/"),
        ("space", " "),
        ("+", "+"),
    ] {
        assert_eq!(one(&vt, name), expected, "{name}");
    }
}

#[test]
fn the_terminals_modes_decide() {
    // DECCKM: cursor keys as SS3.
    assert_eq!(one(&terminal("\x1b[?1h"), "up"), "\x1bOA");
    // The kitty protocol: Ctrl+C and Esc are reports of their own.
    let kitty = terminal("\x1b[>1u");
    assert_eq!(one(&kitty, "ctrl+c"), "\x1b[99;5u");
    assert_eq!(one(&kitty, "esc"), "\x1b[27u");
    // Win32-input mode, as ConPTY sets it: a key down and a key up record.
    let win32 = one(&terminal("\x1b[?9001h"), "enter");
    let records: Vec<&str> = win32.split_inclusive('_').collect();
    assert_eq!(records.len(), 2, "{win32:?}");
    assert!(
        records[0].starts_with("\x1b[13;") && records[0].contains(";13;1;"),
        "{win32:?}"
    );
    assert!(records[1].contains(";13;0;"), "{win32:?}");
}

#[test]
fn enter_and_what_follows_a_bare_escape_are_read_by_themselves() {
    let vt = terminal("");
    assert_eq!(bytes(&vt, &["y", "enter"]), [b"y".to_vec(), b"\r".to_vec()]);
    assert_eq!(bytes(&vt, &["enter", "up"]), [b"\r\x1b[A".to_vec()]);
    assert_eq!(bytes(&vt, &["esc", "x", "y"]), [b"\x1b".to_vec(), b"xy".to_vec()]);
    assert_eq!(bytes(&vt, &["down", "down"]), [b"\x1b[B\x1b[B".to_vec()]);
}

#[test]
fn names_that_are_no_keys() {
    for name in ["", "ctlr+c", "hyper+x", "f0", "f25", "ctrl+", "enterr", "ab"] {
        assert_eq!(
            parse(name).map(|_| ()).map_err(|e| e.code),
            Err(ErrorCode::BadRequest),
            "{name:?}"
        );
    }
    assert!(parse_all(&[]).is_err());
    assert!(parse_all(&vec!["a".to_owned(); MAX_KEYS + 1]).is_err());
}

#[test]
fn only_a_plain_enter_sends_the_line() {
    let effect_of = |names: &[&str]| effect(&names.iter().map(|n| parse(n).expect("a key")).collect::<Vec<_>>());
    assert!(effect_of(&["a", "enter"]).submits);
    assert!(!effect_of(&["shift+enter", "up"]).submits);
    assert!(effect_of(&["ctrl+c"]).clears && effect_of(&["ctrl+u"]).clears);
    assert_eq!(effect_of(&["c", "ctrl+d"]), Effect::default());
}
