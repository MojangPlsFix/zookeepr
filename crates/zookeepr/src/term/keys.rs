//! `terminal send-key`: key names such as `ctrl+c`, `esc` or `shift+up`, encoded by the terminal's own modes
//! (DECCKM, the kitty protocol, `modifyOtherKeys`, win32-input) with the encoder the app uses for the user's keys.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_vt::Terminal;
use zookeepr_vt::input::{Key, KeyAction, KeyEncoder, KeyEvent, Mods};

/// The most keys of one request.
pub const MAX_KEYS: usize = 64;

/// One named key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    key: Key,
    mods: Mods,
    /// The character it types, when it is one.
    typed: Option<char>,
}

/// What the keys of one request do to the line the user may be typing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    /// An unmodified Enter is among them: it sends what is in the line.
    pub submits: bool,
    /// Ctrl+C or Ctrl+U is among them.
    pub clears: bool,
}

const NAMED: [(&str, Key); 22] = [
    ("enter", Key::Enter),
    ("return", Key::Enter),
    ("esc", Key::Escape),
    ("escape", Key::Escape),
    ("tab", Key::Tab),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("del", Key::Delete),
    ("insert", Key::Insert),
    ("ins", Key::Insert),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pgup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("pgdn", Key::PageDown),
    ("up", Key::ArrowUp),
    ("down", Key::ArrowDown),
    ("left", Key::ArrowLeft),
    ("right", Key::ArrowRight),
    ("page-up", Key::PageUp),
    ("page-down", Key::PageDown),
];

const F_KEYS: [Key; 24] = [
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
    Key::F13,
    Key::F14,
    Key::F15,
    Key::F16,
    Key::F17,
    Key::F18,
    Key::F19,
    Key::F20,
    Key::F21,
    Key::F22,
    Key::F23,
    Key::F24,
];

const LETTERS: [Key; 26] = [
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::H,
    Key::I,
    Key::J,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::O,
    Key::P,
    Key::Q,
    Key::R,
    Key::S,
    Key::T,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
];

const DIGITS: [Key; 10] = [
    Key::Digit0,
    Key::Digit1,
    Key::Digit2,
    Key::Digit3,
    Key::Digit4,
    Key::Digit5,
    Key::Digit6,
    Key::Digit7,
    Key::Digit8,
    Key::Digit9,
];

fn unknown(name: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::BadRequest, format!("unknown key {name}")).with_hint(
        "names: enter esc tab space backspace delete insert home end pageup pagedown up down left right f1…f24 or \
         one character, each with ctrl+ alt+ shift+ before it",
    )
}

/// The key `name` means. Names and modifiers ignore case; a single character keeps it.
pub fn parse(name: &str) -> Result<Press, ErrorBody> {
    // `+` itself is a key: `ctrl++`.
    let (before, last) = match name.strip_suffix("++") {
        Some(before) => (before, "+"),
        None if name == "+" => ("", name),
        None => name.rsplit_once('+').unwrap_or(("", name)),
    };
    let mut mods = Mods::NONE;
    for word in before.split('+').filter(|_| !before.is_empty()) {
        mods = mods
            | match word.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Mods::CTRL,
                "alt" | "meta" => Mods::ALT,
                "shift" => Mods::SHIFT,
                _ => return Err(unknown(name)),
            };
    }
    let lower = last.to_ascii_lowercase();
    let named = NAMED.iter().find(|(n, _)| *n == lower).map(|&(_, key)| key);
    let function = lower
        .strip_prefix('f')
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| F_KEYS.get(n.checked_sub(1)?).copied());
    if let Some(key) = named.or(function) {
        return Ok(Press { key, mods, typed: None });
    }
    let mut chars = last.chars();
    let typed = match (lower.as_str(), chars.next(), chars.next()) {
        ("space", ..) => ' ',
        (_, Some(c), None) if !c.is_control() => c,
        _ => return Err(unknown(name)),
    };
    let key = match typed.to_ascii_lowercase() {
        c @ 'a'..='z' => LETTERS[usize::from(c as u8 - b'a')],
        c @ '0'..='9' => DIGITS[usize::from(c as u8 - b'0')],
        ' ' => Key::Space,
        _ => Key::Unidentified,
    };
    // `Y` is Shift+y; `Ctrl+C` is Ctrl+c.
    if typed.is_ascii_uppercase() && mods == Mods::NONE {
        mods = mods | Mods::SHIFT;
    }
    Ok(Press {
        key,
        mods,
        typed: Some(typed),
    })
}

pub fn parse_all(names: &[String]) -> Result<Vec<Press>, ErrorBody> {
    if names.is_empty() || names.len() > MAX_KEYS {
        return Err(ErrorBody::bad_request(format!("send-key takes 1 to {MAX_KEYS} keys")));
    }
    names.iter().map(|name| parse(name)).collect()
}

pub fn effect(presses: &[Press]) -> Effect {
    Effect {
        // Ctrl+J is the line feed a shell takes for Enter.
        submits: presses.iter().any(|p| match p.key {
            Key::Enter => p.mods == Mods::NONE,
            key => key == Key::J && p.mods == Mods::CTRL,
        }),
        clears: presses
            .iter()
            .any(|p| p.mods == Mods::CTRL && matches!(p.key, Key::C | Key::U)),
    }
}

/// The bytes of `presses` in `vt`'s modes, in the parts the program must read one after the other: an Enter comes
/// by itself, or a program that takes a burst of input for a paste would not send; so does what follows a bare
/// Esc, or the two would read as Alt and that key.
pub fn encode(vt: &Terminal, presses: &[Press]) -> Result<Vec<Vec<u8>>, ErrorBody> {
    let internal = |err: zookeepr_vt::Error| ErrorBody::new(ErrorCode::Internal, err.to_string());
    let mut encoder = KeyEncoder::new().map_err(internal)?;
    encoder.set_from_terminal(vt).map_err(internal)?;
    let mut parts: Vec<Vec<u8>> = vec![Vec::new()];
    let mut escaped = false;
    for press in presses {
        let mut text = [0; 4];
        let mut event = KeyEvent {
            mods: press.mods,
            ..KeyEvent::press(press.key)
        };
        if let Some(typed) = press.typed {
            event.unshifted = Some(typed.to_ascii_lowercase());
            // Ctrl makes a control code of the key itself; else it types its character.
            if !press.mods.contains(Mods::CTRL) {
                let typed = if press.mods.contains(Mods::SHIFT) {
                    event.consumed_mods = Mods::SHIFT;
                    typed.to_ascii_uppercase()
                } else {
                    typed
                };
                event.text = typed.encode_utf8(&mut text);
            }
        }
        let mut bytes = Vec::new();
        encoder.encode(&event, &mut bytes).map_err(internal)?;
        if bytes.is_empty() {
            return Err(ErrorBody::bad_request(
                "this terminal has no encoding for one of the keys",
            ));
        }
        // Win32-input mode and the kitty protocol report the release; the others encode nothing for it.
        encoder
            .encode(
                &KeyEvent {
                    action: KeyAction::Release,
                    ..event
                },
                &mut bytes,
            )
            .map_err(internal)?;
        let lone = bytes == b"\x1b";
        match parts.last_mut() {
            Some(part) if part.is_empty() || !(escaped || press.key == Key::Enter) => part.append(&mut bytes),
            _ => parts.push(bytes),
        }
        escaped = lone;
    }
    Ok(parts)
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
