//! A line of code as it is drawn, how a place in it is one in the line, and the word at one.

use std::ops::Range;

use zookeepr_proto::text::hidden;

/// Lines are read as this many columns at most: one that is longer (a minified file) would stall the window.
pub const COLUMNS_MAX: usize = 4_000;
/// No character of a line that begins at this byte or behind it is drawn.
pub const BYTES_MAX: usize = 4 * COLUMNS_MAX;
const TAB: usize = 4;

/// How many columns `c` takes: two for the characters of East Asia and emoji.
fn width(c: char) -> usize {
    1 + usize::from(
        matches!(u32::from(c), 0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff
        | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1f300..=0x1faff | 0x20000..=0x3fffd),
    )
}

/// The columns `text` takes, [`COLUMNS_MAX`] at most.
pub fn columns(text: &str) -> u32 {
    let mut columns = 0;
    for c in text.chars() {
        columns += if c == '\t' { TAB - columns % TAB } else { width(c) };
        if columns >= COLUMNS_MAX {
            return COLUMNS_MAX as u32;
        }
    }
    columns as u32
}

/// A line as it is drawn: tabs as spaces, and every character that would hide or turn the text around in sight.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    pub text: String,
    /// Where the two differ from here on: a byte of the line and its place in `text`.
    at: Vec<(u32, u32)>,
}

impl Drawn {
    pub fn of(line: &str) -> Drawn {
        let mut drawn = Drawn {
            text: String::with_capacity(line.len().min(BYTES_MAX)),
            at: Vec::new(),
        };
        let mut column = 0;
        for (byte, c) in line.char_indices() {
            if column >= COLUMNS_MAX {
                drawn.text.push('…');
                break;
            }
            let shown = match c {
                '\t' => None,
                c if c.is_ascii_control() => char::from_u32(if c == '\x7f' { 0x2421 } else { 0x2400 + u32::from(c) }),
                c if c.is_control() || hidden(c) => Some(char::REPLACEMENT_CHARACTER),
                c => {
                    drawn.text.push(c);
                    column += width(c);
                    continue;
                }
            };
            drawn.at.push((byte as u32, drawn.text.len() as u32));
            match shown {
                Some(shown) => {
                    drawn.text.push(shown);
                    column += 1;
                }
                None => {
                    let spaces = TAB - column % TAB;
                    drawn.text.extend(std::iter::repeat_n(' ', spaces));
                    column += spaces;
                }
            }
            drawn.at.push(((byte + c.len_utf8()) as u32, drawn.text.len() as u32));
        }
        drawn
    }

    /// The place in the drawn text of byte `byte` of the line.
    pub fn place(&self, byte: usize) -> usize {
        let next = self.at.partition_point(|(from, _)| *from as usize <= byte);
        let (from, to) = next.checked_sub(1).map_or((0, 0), |at| self.at[at]);
        let end = self.at.get(next).map_or(self.text.len(), |(_, to)| *to as usize);
        (to as usize + byte - from as usize).min(end)
    }

    /// The byte of the line at place `place` of the drawn text; inside of a tab, its beginning or end, whichever is nearer.
    pub fn byte(&self, place: usize) -> usize {
        let next = self.at.partition_point(|(_, to)| *to as usize <= place);
        let (from, to) = next.checked_sub(1).map_or((0, 0), |at| self.at[at]);
        let byte = from as usize + place - to as usize;
        match self.at.get(next) {
            // An odd entry closes what the one before it opened.
            Some((after, end)) if next % 2 == 1 => {
                let half = (*end - to).div_ceil(2) as usize;
                if place - to as usize >= half {
                    *after as usize
                } else {
                    from as usize
                }
            }
            Some((after, _)) => byte.min(*after as usize),
            None => byte,
        }
    }
}

/// The word of `text` at byte `at`, or the spacing or the signs between two.
pub fn word_at(text: &str, at: usize) -> Range<usize> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let of = text[at..].chars().next();
    let same = |c: char| of.is_some_and(|of| word(of) == word(c) && of.is_whitespace() == c.is_whitespace());
    let before = text[..at].char_indices().rev().take_while(|(_, c)| same(*c)).last();
    let after = text[at..].char_indices().take_while(|(_, c)| same(*c)).last();
    before.map_or(at, |(at, _)| at)..after.map_or(at, |(to, c)| at + to + c.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What would hide or turn code around is seen, and a place on the screen leads to the byte it shows.
    #[test]
    fn a_drawn_line_hides_nothing_and_keeps_its_places() {
        let line = "\ta\u{202e}b\x07é\t.";
        let drawn = Drawn::of(line);
        assert_eq!(drawn.text, "    a\u{fffd}b␇é   .");
        for (byte, _) in line.char_indices().chain([(line.len(), ' ')]) {
            assert_eq!(drawn.byte(drawn.place(byte)), byte, "{byte}");
        }
        assert_eq!(
            (drawn.byte(1), drawn.byte(3)),
            (0, 1),
            "a tab is left or right of the pointer"
        );
        assert_eq!(Drawn::of("\x07\t.").text, "␇   .");
        let plain = Drawn::of("let x = 1;");
        assert_eq!(
            (plain.place(4), plain.byte(4), plain.text.as_str()),
            (4, 4, "let x = 1;")
        );
        let long = Drawn::of(&"x".repeat(1 << 20));
        assert_eq!(long.text.chars().count(), COLUMNS_MAX + 1);
    }
}
