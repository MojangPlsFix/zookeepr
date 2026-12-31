//! The line the user is typing in a terminal (DECISIONS "The user's line and a command's end"): begun by any key of
//! his, over only by proof, never by a key that usually empties it. Read from the bytes the app sends for his keys. Pure.
//!
//! Understood are the encodings the app can send: legacy bytes, the kitty protocol, `modifyOtherKeys`,
//! win32-input records and bracketed pastes. Mouse and focus reports and terminal answers are no typing.

use super::look::{Look, Place};

/// The end of a bracketed paste.
const PASTE_END: &[u8] = b"\x1b[201~";

/// How long a program takes at most from its first answer to keys until it has drawn them all.
const DRAWN_MS: u64 = 1_000;

/// What a key may do to a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    /// It writes.
    Text,
    /// It sends the line, unless a list, an open quote or the program itself takes it for something else.
    Enter,
    /// The bare byte, which a shell takes for the start of a longer key.
    Esc,
    /// Whatever else: nobody can say for every program what it does.
    Other,
}

/// What one input held ([`Line::read`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    last: Option<Key>,
    text: bool,
    /// Something was typed since the last Enter, and whether text was.
    typed: bool,
    behind: bool,
    /// Whether an Enter in it sent anything; `None` without one.
    pub sent: Option<bool>,
    paste: Option<u8>,
}

impl Typed {
    /// Whether a key was in it at all.
    pub fn any(&self) -> bool {
        self.last.is_some()
    }

    fn key(&mut self, key: Key) {
        if key == Key::Enter {
            self.sent = Some(self.typed || self.sent == Some(true));
        }
        self.typed = key != Key::Enter;
        self.behind = key == Key::Text || (self.behind && key != Key::Enter);
        self.text |= key == Key::Text;
        self.last = Some(key);
    }
}

/// See the module's doc.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    begun: bool,
    typed: bool,
    /// Text was typed since the last Enter.
    behind: bool,
    /// Text was typed that the screen has not shown: the program may not have read it yet, or hides it.
    unseen: bool,
    /// When the program first wrote since the last text or Enter: it answered that, unless it had not come to reading yet.
    answered: Option<u64>,
    /// Only the screen can say that the text was read: it was typed while a command ran, or by no key seen here.
    ahead: bool,
    /// The last key came while a shell's marked prompt stood: drawn anew, that is an answer.
    at_prompt: bool,
    /// When Enter was pressed, while it is the last key.
    entered: Option<u64>,
    /// The last key was a bare Esc.
    escape: bool,
    /// The prompt it was begun at.
    place: Option<Place>,
    /// Inside a bracketed paste: how much of its end marker has arrived.
    paste: Option<u8>,
}

impl Line {
    /// Whether text of his may be there.
    pub fn begun(&self) -> bool {
        self.begun
    }

    pub fn unseen(&self) -> bool {
        self.unseen
    }

    /// From when on the program has read all of it; `None` while it may not have. One that stood still writes something
    /// before it draws what was typed meanwhile (omp, after seconds): that needs [`DRAWN_MS`].
    pub fn read_at(&self) -> Option<u64> {
        if !self.unseen {
            return Some(0);
        }
        let answered = self.answered.filter(|_| !self.ahead);
        answered.map(|at| at.saturating_add(DRAWN_MS))
    }

    pub fn enter_last(&self) -> bool {
        self.entered.is_some()
    }

    /// Whether the program wrote behind an Enter that was the last key.
    pub fn answered_enter(&self) -> bool {
        self.enter_last() && self.answered.is_some()
    }

    pub fn escape(&self) -> bool {
        self.escape
    }

    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// Whether anything was typed since the last Enter.
    pub fn typed(&self) -> bool {
        self.typed
    }

    /// It is proven to be over.
    pub fn clear(&mut self) {
        *self = Line {
            paste: self.paste,
            ..Line::default()
        };
    }

    /// A command started: it took what the last Enter sent. What he typed behind that is still to be read.
    pub fn sent(&mut self) {
        if self.typed {
            self.unseen = self.behind;
            self.ahead = self.behind;
        } else {
            self.clear();
        }
    }

    /// Text of his is there that no key here typed: the app did it for him, or he did under an earlier core.
    pub fn text(&mut self) {
        self.begun = true;
        self.typed = true;
        self.behind = true;
        self.unseen = true;
        self.ahead = true;
        self.entered = None;
    }

    /// The last key came while a marked prompt stood, or not. One that did comes behind what was typed ahead, so an answer
    /// to it says that the shell read that too.
    pub fn at_prompt(&mut self, stood: bool) {
        self.at_prompt = stood;
        if stood && self.ahead {
            self.ahead = false;
            self.answered = None;
        }
    }

    /// The program wrote at `now`, behind the last key; `prompt`: its prompt was in that.
    pub fn answered(&mut self, now: u64, prompt: bool) {
        // A shell draws one before it reads what was typed ahead of it.
        if self.begun && (!prompt || self.at_prompt || self.enter_last()) {
            self.answered.get_or_insert(now);
        }
    }

    /// The input shows `look`. Where it is no input any more, the program has read what was typed there.
    pub fn shows(&mut self, look: Look) {
        self.ahead &= look != Look::Text;
        self.unseen &= self.ahead || matches!(look, Look::Empty | Look::Hint);
    }

    /// The line another core left there, or may have, while the input shows `look`: where that is empty, the program
    /// may not have come to reading it.
    pub fn restored(&mut self, look: Look) {
        self.text();
        self.ahead = look != Look::Unknown;
        self.shows(look);
    }

    /// Whether Enter was the last key, at most `within` ms before `now`.
    pub fn entered(&self, now: u64, within: u64) -> bool {
        self.entered.is_some_and(|at| now.saturating_sub(at) <= within)
    }

    /// What `bytes`, one input of his, hold behind the ones before.
    pub fn read(&self, mut bytes: &[u8]) -> Typed {
        let mut typed = Typed {
            typed: self.typed,
            behind: self.behind,
            paste: self.paste,
            ..Typed::default()
        };
        while let Some(&first) = bytes.first() {
            if let Some(matched) = typed.paste {
                typed.paste = pasted(matched, first);
                typed.key(Key::Text);
                bytes = &bytes[1..];
                continue;
            }
            let (key, used) = match first {
                0x1b => escape_sequence(bytes, &mut typed.paste),
                b'\r' => (Some(Key::Enter), 1),
                0x00..0x20 | 0x7f => (Some(Key::Other), 1),
                _ => (Some(Key::Text), 1),
            };
            if let Some(key) = key {
                typed.key(key);
            }
            bytes = &bytes[used.min(bytes.len())..];
        }
        typed
    }

    /// The program got `typed` at `now`; `place` says where a line that begins with it stands.
    pub fn take(&mut self, typed: Typed, now: u64, place: Option<Place>) {
        self.paste = typed.paste;
        let Some(last) = typed.last else {
            return;
        };
        if !self.begun {
            self.place = place;
        }
        self.begun = true;
        self.typed = typed.typed;
        self.behind = typed.behind;
        self.unseen |= typed.text;
        // Many other keys change nothing, and are answered by nothing.
        if typed.text || last == Key::Enter {
            self.answered = None;
        }
        self.entered = (last == Key::Enter).then_some(now);
        self.escape = last == Key::Esc;
    }
}

/// One byte inside a bracketed paste, `matched` bytes of the end marker before it: no newline in a paste sends.
fn pasted(matched: u8, byte: u8) -> Option<u8> {
    if PASTE_END.get(usize::from(matched)) == Some(&byte) {
        let matched = matched + 1;
        (usize::from(matched) < PASTE_END.len()).then_some(matched)
    } else {
        Some(u8::from(byte == 0x1b))
    }
}

/// The key (or report) that starts with the Esc at `bytes[0]`, and how many bytes it takes.
fn escape_sequence(bytes: &[u8], paste: &mut Option<u8>) -> (Option<Key>, usize) {
    match bytes.get(1) {
        None => (Some(Key::Esc), 1),
        Some(b'[') => csi(bytes, paste),
        Some(b'O') if bytes.len() > 2 => {
            let key = if bytes[2] == b'M' { Key::Enter } else { Key::Other };
            (Some(key), 3)
        }
        // A terminal's answer: DCS, OSC, APC, up to ST or BEL.
        Some(b'P' | b']' | b'_') => match string_end(bytes) {
            Some(end) => (None, end),
            None => (Some(Key::Other), 2),
        },
        Some(0x1b) => (Some(Key::Esc), 1),
        Some(_) => (Some(Key::Other), 2),
    }
}

fn csi(bytes: &[u8], paste: &mut Option<u8>) -> (Option<Key>, usize) {
    let body = &bytes[2..];
    let Some(end) = body.iter().position(|byte| (0x40..=0x7e).contains(byte)) else {
        return (Some(Key::Other), bytes.len());
    };
    let (params, last, used) = (&body[..end], body[end], end + 3);
    // Mouse (SGR, urxvt, X10), focus, cursor position, device attributes and mode reports.
    match (params.first(), last) {
        (Some(b'<' | b'?' | b'>'), _) => return (None, used),
        (None, b'M') => return (None, used + 3),
        (_, b'M' | b'm' | b'I' | b'O' | b'R' | b'c' | b'y' | b'n' | b't') => return (None, used),
        _ => {}
    }
    if last == b'_' {
        return (win32(params), used);
    }
    // `;`-separated, each `number[:more]`.
    let mut fields = params.split(|&byte| byte == b';');
    let (first, second, third) = (fields.next(), fields.next(), fields.next());
    // The kitty protocol reports releases.
    if second.is_some_and(|field| field.ends_with(b":3")) {
        return (None, used);
    }
    let number = |field: Option<&[u8]>| field.and_then(number);
    let mods = number(second).map_or(0, |mods| mods.saturating_sub(1));
    let key = match (last, number(first)) {
        (b'u', code) => key(code.unwrap_or(0), mods),
        (b'~', Some(27)) => key(number(third).unwrap_or(0), mods),
        (b'~', Some(200)) => {
            *paste = Some(0);
            return (None, used);
        }
        _ => Some(Key::Other),
    };
    (key, used)
}

/// The decimal number `field` starts with.
fn number(field: &[u8]) -> Option<u32> {
    let digits = field.iter().take_while(|byte| byte.is_ascii_digit());
    digits.fold(None, |value: Option<u32>, digit| {
        let digit = u32::from(digit - b'0');
        Some(value.unwrap_or(0).saturating_mul(10).saturating_add(digit))
    })
}

/// The length of the string sequence at the start of `bytes`, if its end is in there.
fn string_end(bytes: &[u8]) -> Option<usize> {
    (2..bytes.len()).find_map(|at| match bytes[at] {
        0x07 => Some(at + 1),
        0x1b if bytes.get(at + 1) == Some(&b'\\') => Some(at + 2),
        _ => None,
    })
}

/// A kitty or `modifyOtherKeys` key: its codepoint and modifier bits (Shift 1, Alt 2, Ctrl 4, Super 8).
fn key(code: u32, mods: u32) -> Option<Key> {
    let held = mods & 0x0f;
    match code {
        // Keypad Enter is 57414; a modified Enter is a new line.
        13 | 57414 if held == 0 => Some(Key::Enter),
        // Shift, Ctrl, Alt and the other modifiers by themselves.
        57441..=57454 => None,
        // Keypad digits and signs, and what is no functional key (those are in the private use area).
        57399..=57413 | 57415 | 32..=126 | 128..57344 | 63744.. if held & !1 == 0 => Some(Key::Text),
        _ => Some(Key::Other),
    }
}

/// A win32-input record `Vk;Sc;Uc;Kd;Cs;Rc`.
fn win32(params: &[u8]) -> Option<Key> {
    let mut fields = params
        .split(|&byte| byte == b';')
        .map(|field| number(field).unwrap_or(0));
    let [vk, _, unicode, down, state] = std::array::from_fn(|_| fields.next().unwrap_or(0));
    // Key up, and Shift, Ctrl and Alt by themselves.
    if down == 0 || matches!(vk, 16..=18) {
        return None;
    }
    let (ctrl, alt, shift) = (state & 0x0c != 0, state & 0x03 != 0, state & 0x10 != 0);
    Some(match (vk, unicode) {
        (13, _) if !(ctrl || alt || shift) => Key::Enter,
        // AltGr is Ctrl+Alt and types; Alt alone does not.
        (_, 32..) if unicode != 127 && (ctrl == alt || !alt) => Key::Text,
        _ => Key::Other,
    })
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
