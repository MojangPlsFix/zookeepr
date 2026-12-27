//! What a program is answered.

use std::borrow::Cow;

use super::Io;
use super::command::Keys;

/// Whom an answer is about, as the program named it.
pub(super) struct Subject {
    pub id: u32,
    pub number: u32,
    pub placement: u32,
    pub quiet: u32,
}

impl Subject {
    pub fn of(keys: &Keys) -> Subject {
        Subject {
            id: keys.get(b'i'),
            number: keys.get(b'I'),
            placement: keys.get(b'p'),
            quiet: keys.get(b'q'),
        }
    }

    /// Answers the program, unless it wants none or could not tell whom the answer is about.
    pub fn answer(&self, result: Result<(), &str>, io: &mut Io<'_>) {
        let wanted = match result {
            Ok(()) => self.quiet == 0,
            Err(_) => self.quiet < 2,
        };
        if !wanted || (self.id == 0 && self.number == 0) {
            return;
        }
        let mut keys = Vec::new();
        for (key, value) in [("i", self.id), ("I", self.number), ("p", self.placement)] {
            if value > 0 {
                keys.push(format!("{key}={value}"));
            }
        }
        let text = result.err().unwrap_or("OK");
        (io.reply)(format!("\x1b_G{};{text}\x1b\\", keys.join(",")).as_bytes());
    }
}

/// `answer` as the program's terminal takes it in: a `console_host` (ConPTY) drops the strings of the protocol that come
/// as text, so it gets them key by key (its win32-input-mode, which it asks every terminal for).
pub fn typed(answer: &[u8], console_host: bool) -> Cow<'_, [u8]> {
    if !console_host {
        return Cow::Borrowed(answer);
    }
    let key = |byte: &u8| format!("\x1b[0;0;{byte};1;0;1_\x1b[0;0;{byte};0;0;1_");
    Cow::Owned(answer.iter().map(key).collect::<String>().into_bytes())
}
