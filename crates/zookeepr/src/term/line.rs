//! Whether the user has an unfinished line in a terminal (DECISIONS "What we take from Rex, Pi roam and Herdr"):
//! decided from the bytes the app sends for his keys, never from the screen. Pure.
//!
//! Understood are the encodings the app can send: legacy bytes, the kitty protocol, `modifyOtherKeys`,
//! win32-input records and bracketed pastes. Mouse and focus reports and terminal answers are no typing.
//!
//! Two things hold at once. A line with his text in it stays unfinished: a glued message cannot be taken back. A line
//! he did not type into is empty, however he looked around in it: so a key makes an empty line unfinished only where
//! it can put text into an empty one, which differs between a shell and each agent's composer ([`Composer`]).

/// Which keys can put text into the program's input while it is empty, beside those that can everywhere (Up and the
/// history search, yank, undo, a paste).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Composer {
    /// A shell's prompt: completion, and the Alt and control keys that search, fill or expand.
    pub shell: bool,
    /// Enter does not end the line: it is a shell's marked prompt, where only the command starting (`C`) does.
    pub keeps: bool,
    /// Tab takes a suggested prompt, or opens a list that another Tab takes from.
    pub tab: bool,
    /// Right takes a suggested prompt.
    pub right: bool,
}

impl Composer {
    /// A shell, or any program that is no agent. Its suggestions show only behind typed text.
    pub const SHELL: Composer = Composer {
        shell: true,
        keeps: false,
        tab: true,
        right: false,
    };

    /// An agent's composer; see the fields.
    pub const fn agent(tab: bool, right: bool) -> Composer {
        Composer {
            shell: false,
            keeps: false,
            tab,
            right,
        }
    }

    /// The composer of the harness `name` shows as; `None`: no agent runs there.
    pub fn of(name: Option<&str>) -> Composer {
        let Some(name) = name else {
            return Composer::SHELL;
        };
        crate::agent::harness::ALL
            .iter()
            .map(|harness| harness.spec())
            .find(|spec| spec.key == name)
            // One nothing is known about: the doubtful case.
            .map_or(Composer::agent(true, true), |spec| spec.composer)
    }

    fn resolve(self, edit: Edit) -> Edit {
        let fills = match edit {
            Edit::Tab => self.tab,
            Edit::Right => self.right,
            Edit::Shell => self.shell,
            _ => return edit,
        };
        if fills { Edit::Recall } else { Edit::Grow }
    }
}

/// The end of a bracketed paste.
const PASTE_END: &[u8] = b"\x1b[201~";

/// What one key does to the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    /// Printable text of this many characters.
    Text(u32),
    /// `\`: Enter right behind it goes on with the line in a shell and in an agent's composer.
    Backslash,
    /// Enter: the line was sent.
    Submit,
    /// Shift+Enter, Alt+Enter, Ctrl+J: the input goes on in another line.
    Newline,
    /// Ctrl+C: the line was thrown away.
    Clear,
    /// Ctrl+U: as Ctrl+C where the input is one line; of several it takes one only.
    Kill,
    /// Esc: twice in a row throws the line away, as agents do.
    Escape,
    Backspace,
    /// History, yank, undo, an image from the clipboard: the line may hold text nobody here counts, however empty it
    /// was.
    Recall,
    /// Down, End, a key that completes or expands: it can only add to text that is there.
    Grow,
    /// Tab, Right, and the keys that fill only a shell's line: [`Recall`](Edit::Recall) or [`Grow`](Edit::Grow) by the
    /// [`Composer`].
    Tab,
    Right,
    Shell,
    /// The cursor left the end: backspaces no longer say when the line is empty.
    Left,
    /// Any other key.
    Other,
}

/// The line the user is typing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// Characters typed and not taken back.
    chars: u32,
    /// It holds something that is not counted.
    blind: bool,
    /// The last key was Esc.
    escape: bool,
    /// The last key was `\`.
    backslash: bool,
    /// The input holds several lines.
    lines: bool,
    /// Inside a bracketed paste: how much of its end marker has arrived.
    paste: Option<u8>,
}

impl Line {
    /// Whether something is in it that Enter would send.
    pub fn unfinished(&self) -> bool {
        self.chars > 0 || self.blind
    }

    /// The line is empty again: sent or thrown away.
    pub fn clear(&mut self) {
        *self = Line::default();
    }

    /// The line holds something that nobody counted.
    pub fn unknown(&mut self) {
        self.blind = true;
    }

    /// Text put into the line without Enter.
    pub fn text(&mut self, chars: usize) {
        self.apply(Edit::Text(u32::try_from(chars).unwrap_or(u32::MAX)), Composer::SHELL);
    }

    /// Takes the bytes of one input of the user's; `Some` when it sent the line, saying whether there was anything in
    /// it.
    pub fn typed(&mut self, mut bytes: &[u8], composer: Composer) -> Option<bool> {
        let mut submitted = None;
        while let Some((&first, rest)) = bytes.split_first() {
            if let Some(matched) = self.paste {
                self.pasted(matched, first);
                bytes = rest;
                continue;
            }
            let (edit, used) = match first {
                0x1b => self.escape_sequence(bytes),
                b'\r' => (Some(Edit::Submit), 1),
                b'\n' => (Some(Edit::Newline), 1),
                0x03 => (Some(Edit::Clear), 1),
                0x15 => (Some(Edit::Kill), 1),
                0x7f => (Some(Edit::Backspace), 1),
                0x01 | 0x02 => (Some(Edit::Left), 1),
                // Ctrl+P, Ctrl+R, Ctrl+S (history, a stashed prompt); Ctrl+V (an image); Ctrl+Y (yank); Ctrl+_ (undo).
                0x10 | 0x12 | 0x13 | 0x16 | 0x19 | 0x1f => (Some(Edit::Recall), 1),
                // Ctrl+E and Ctrl+F (accept a suggestion), Ctrl+N.
                0x05 | 0x06 | 0x0e => (Some(Edit::Grow), 1),
                0x09 => (Some(Edit::Tab), 1),
                // Ctrl+O (a shell's history; an agent shows more) and Ctrl+X (the start of longer keys).
                0x0f | 0x18 => (Some(Edit::Shell), 1),
                0x00..0x20 => (Some(Edit::Other), 1),
                // A character's later bytes add nothing.
                0x80..0xc0 => (None, 1),
                b'\\' => (Some(Edit::Backslash), 1),
                _ => (Some(Edit::Text(1)), 1),
            };
            if let Some(edit) = edit {
                let held = self.unfinished();
                if self.apply(composer.resolve(edit), composer) {
                    submitted = Some(held || submitted == Some(true));
                }
            }
            bytes = &bytes[used.min(bytes.len())..];
        }
        submitted
    }

    fn apply(&mut self, edit: Edit, composer: Composer) -> bool {
        let escaped = std::mem::replace(&mut self.escape, edit == Edit::Escape);
        let continued = std::mem::replace(&mut self.backslash, edit == Edit::Backslash);
        match edit {
            Edit::Text(chars) => self.chars = self.chars.saturating_add(chars),
            Edit::Backslash => self.chars = self.chars.saturating_add(1),
            // A line that goes on: what is in it is no longer what was counted.
            Edit::Submit if continued && !composer.keeps => self.blind = true,
            Edit::Submit if composer.keeps => return true,
            Edit::Submit | Edit::Clear => {
                self.clear();
                return edit == Edit::Submit;
            }
            Edit::Kill if !self.lines => self.clear(),
            Edit::Newline => self.lines |= self.unfinished(),
            // Only the composers throw their input away so; in a shell it stays on the line.
            Edit::Escape if escaped && !composer.shell => self.clear(),
            Edit::Backspace if !self.blind => self.chars = self.chars.saturating_sub(1),
            Edit::Recall => self.blind = true,
            Edit::Grow => self.blind = self.unfinished(),
            Edit::Left => self.blind |= self.chars > 0,
            // Resolved by the composer before.
            Edit::Tab | Edit::Right | Edit::Shell => {}
            Edit::Kill | Edit::Escape | Edit::Backspace | Edit::Other => {}
        }
        false
    }

    /// One byte inside a bracketed paste, `matched` bytes of the end marker before it: no newline in a paste sends.
    fn pasted(&mut self, matched: u8, byte: u8) {
        if PASTE_END.get(usize::from(matched)) == Some(&byte) {
            let matched = matched + 1;
            self.paste = (usize::from(matched) < PASTE_END.len()).then_some(matched);
        } else if byte == 0x1b {
            self.paste = Some(1);
        } else {
            self.paste = Some(0);
            self.lines |= matches!(byte, b'\r' | b'\n');
            if !matches!(byte, 0x80..0xc0) {
                self.apply(Edit::Text(1), Composer::SHELL);
            }
        }
    }

    /// The key (or report) that starts with the Esc at `bytes[0]`, and how many bytes it takes.
    fn escape_sequence(&mut self, bytes: &[u8]) -> (Option<Edit>, usize) {
        match bytes.get(1) {
            None => (Some(Edit::Escape), 1),
            Some(0x1b) => (Some(Edit::Escape), 1),
            Some(b'[') if bytes.len() > 2 => self.csi(bytes),
            Some(b'O') if bytes.len() > 2 => {
                let edit = match bytes[2] {
                    b'A' => Edit::Recall,
                    b'C' => Edit::Right,
                    b'B' | b'F' => Edit::Grow,
                    b'D' | b'H' => Edit::Left,
                    b'M' => Edit::Submit,
                    _ => Edit::Other,
                };
                (Some(edit), 3)
            }
            // A terminal's answer: DCS, OSC, APC, up to ST or BEL.
            Some(b'P' | b']' | b'_') => match string_end(bytes) {
                Some(end) => (None, end),
                None => (Some(Edit::Other), 2),
            },
            // Alt+B moves a word back.
            Some(b'b') => (Some(Edit::Left), 2),
            // Alt+Enter is a new line; Alt+Backspace and Alt+D take out. None sends the line or empties it.
            Some(b'\r' | b'\n') => (Some(Edit::Newline), 2),
            Some(b'd' | 0x7f | 0x08) => (Some(Edit::Other), 2),
            // Alt+V pastes an image into an agent's composer.
            Some(b'v') => (Some(Edit::Recall), 2),
            // Every other Alt key may fill a shell's line: history, completion, expansion. In an agent's it at most
            // adds to what is there.
            Some(_) => (Some(Edit::Shell), 2),
        }
    }

    fn csi(&mut self, bytes: &[u8]) -> (Option<Edit>, usize) {
        let body = &bytes[2..];
        let Some(end) = body.iter().position(|byte| (0x40..=0x7e).contains(byte)) else {
            return (Some(Edit::Other), bytes.len());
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
        let edit = match last {
            b'u' => key(number(first).unwrap_or(0), mods),
            b'~' => match number(first) {
                Some(27) => key(number(third).unwrap_or(0), mods),
                Some(200) => {
                    self.paste = Some(0);
                    return (None, used);
                }
                Some(1 | 7) => Edit::Left,
                // End; Page Up searches a shell's history.
                Some(4 | 6 | 8) => Edit::Grow,
                Some(5) => Edit::Shell,
                _ => Edit::Other,
            },
            b'A' => Edit::Recall,
            b'C' => Edit::Right,
            b'B' | b'F' => Edit::Grow,
            b'D' | b'H' => Edit::Left,
            _ => Edit::Other,
        };
        (Some(edit), used)
    }
}

/// The decimal number `field` starts with.
fn number(field: &[u8]) -> Option<u32> {
    let digits = field.iter().take_while(|byte| byte.is_ascii_digit());
    let mut value = None;
    for digit in digits {
        value = Some(
            value
                .unwrap_or(0_u32)
                .saturating_mul(10)
                .saturating_add(u32::from(digit - b'0')),
        );
    }
    value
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
fn key(code: u32, mods: u32) -> Edit {
    let held = mods & 0x0f;
    let ctrl = held & 4 != 0;
    match code {
        // Keypad Enter is 57414; a modified Enter is a new line in the composer.
        13 | 57414 if held == 0 => Edit::Submit,
        13 | 57414 => Edit::Newline,
        27 if held == 0 => Edit::Escape,
        127 if held == 0 => Edit::Backspace,
        // Tab; Shift+Tab is an agent's mode key.
        9 if held == 0 => Edit::Tab,
        _ if ctrl => match char::from_u32(code) {
            Some('c') => Edit::Clear,
            Some('u') => Edit::Kill,
            Some('j') => Edit::Newline,
            Some('p' | 'r' | 's' | 'v' | 'y' | '_' | '/') => Edit::Recall,
            Some('e' | 'f' | 'n') => Edit::Grow,
            Some('o' | 'x') => Edit::Shell,
            Some('a' | 'b') => Edit::Left,
            _ => Edit::Other,
        },
        // Keypad digits and signs.
        57399..=57413 | 57415 if held & !1 == 0 => Edit::Text(1),
        // Kitty's other functional keys and the modifiers themselves are in the private use area.
        92 if held == 0 => Edit::Backslash,
        32..57344 | 63744.. if held & !1 == 0 => Edit::Text(1),
        // Alt, as in the legacy bytes.
        98 if held == 2 => Edit::Left,
        118 if held == 2 => Edit::Recall,
        32..57344 if held & 2 != 0 && code != 100 && code != 127 => Edit::Shell,
        _ => Edit::Other,
    }
}

/// A win32-input record `Vk;Sc;Uc;Kd;Cs;Rc`.
fn win32(params: &[u8]) -> Option<Edit> {
    let mut fields = params
        .split(|&byte| byte == b';')
        .map(|field| number(field).unwrap_or(0));
    let [vk, _, unicode, down, state, repeat] = std::array::from_fn(|_| fields.next().unwrap_or(0));
    // Key up, and Shift, Ctrl and Alt by themselves.
    if down == 0 || matches!(vk, 16..=18) {
        return None;
    }
    let (ctrl, alt, shift) = (state & 0x0c != 0, state & 0x03 != 0, state & 0x10 != 0);
    Some(match (vk, unicode) {
        (13, _) if !(ctrl || alt || shift) => Edit::Submit,
        (13, _) => Edit::Newline,
        (27, _) => Edit::Escape,
        (8, _) if !(ctrl || alt) => Edit::Backspace,
        // Tab (not Shift+Tab), Right, Page Up, End and Page Down.
        (9, _) if !(ctrl || alt || shift) => Edit::Tab,
        (39, _) => Edit::Right,
        (33, _) => Edit::Shell,
        (34 | 35, _) => Edit::Grow,
        (36 | 37, _) => Edit::Left,
        (38, _) => Edit::Recall,
        (40, _) => Edit::Grow,
        (_, 3) => Edit::Clear,
        (_, 21) => Edit::Kill,
        (_, 10) => Edit::Newline,
        (_, 16 | 18 | 19 | 22 | 25 | 31) => Edit::Recall,
        (_, 5 | 6 | 14) => Edit::Grow,
        (_, 15 | 24) => Edit::Shell,
        (_, 1 | 2) => Edit::Left,
        // The second half of a surrogate pair adds nothing.
        (_, 0xdc00..=0xdfff) => return None,
        // AltGr is Ctrl+Alt and types; Alt alone does not.
        (_, 92) if ctrl == alt => Edit::Backslash,
        (_, 32..) if unicode != 127 && (ctrl == alt || !alt) => Edit::Text(repeat.max(1)),
        // Alt without Ctrl.
        (_, 98) if alt => Edit::Left,
        (_, 118) if alt && !ctrl => Edit::Recall,
        (_, 32..) if alt && !ctrl && unicode != 100 && unicode != 127 => Edit::Shell,
        _ => Edit::Other,
    })
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
