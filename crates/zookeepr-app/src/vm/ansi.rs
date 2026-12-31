//! A text with terminal colour codes (`ESC [ … m`, ECMA-48 SGR), read into the text without them and the colours of each
//! line. Every other escape sequence is dropped and nothing of one is acted on. Colours carry over to the next line, as in a
//! terminal; no sequence goes past the end of its line, so the lines stay the lines.

use std::ops::Range;

const ESC: char = '\u{1b}';
const BEL: char = '\u{7}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// Of the terminal's palette: 16 of its own, then the cube and the greys of 256.
    Index(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Colour>,
    pub bg: Option<Colour>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Text and background change places.
    pub reverse: bool,
}

/// The stretches of one line that are not as text is, by the bytes of the line without codes.
pub type Spans = Vec<(Range<u32>, Style)>;

/// `text` without its escape sequences, each line with `\n` behind it, and the colours of each line.
pub fn read(text: &str) -> (String, Vec<Spans>) {
    let mut clean = String::with_capacity(text.len());
    let mut lines = Vec::new();
    let mut style = Style::default();
    for line in text.lines() {
        let start = clean.len();
        let mut spans = Spans::new();
        let mut rest = line;
        loop {
            let end = rest.find(ESC).unwrap_or(rest.len());
            if end > 0 {
                let from = (clean.len() - start) as u32;
                clean.push_str(&rest[..end]);
                let to = (clean.len() - start) as u32;
                if style != Style::default() {
                    match spans.last_mut() {
                        Some((range, last)) if range.end == from && *last == style => range.end = to,
                        _ => spans.push((from..to, style)),
                    }
                }
            }
            if end == rest.len() {
                break;
            }
            rest = escape(&rest[end + 1..], &mut style);
        }
        clean.push('\n');
        lines.push(spans);
    }
    (clean, lines)
}

/// What follows the sequence that begins `after` its `ESC`; a colour code changes `style`.
fn escape<'a>(after: &'a str, style: &mut Style) -> &'a str {
    let mut chars = after.chars();
    match chars.next() {
        // Control sequences: parameters, intermediates, then the byte that says what it is.
        Some('[') => {
            let body = chars.as_str();
            let params = body.find(|c| !('0'..='?').contains(&c)).unwrap_or(body.len());
            let rest = &body[params..];
            let between = rest.find(|c| !(' '..='/').contains(&c)).unwrap_or(rest.len());
            let mut last = rest[between..].chars();
            match last.next() {
                Some(end @ '@'..='~') => {
                    let params = &body[..params];
                    // With a private mark or an intermediate it is something else than a colour.
                    if end == 'm' && between == 0 && !params.starts_with(['<', '=', '>', '?']) {
                        select(params, style);
                    }
                    last.as_str()
                }
                _ => &rest[between..],
            }
        }
        // Strings: a title, a link, a picture, up to their end; one that has none takes the rest of the line.
        Some(kind @ (']' | 'P' | 'X' | '^' | '_')) => {
            let body = chars.as_str();
            // Not past the first end: a line may have a hundred thousand of them.
            let ends = body.match_indices([ESC, BEL]).find_map(|(at, end)| {
                let ended = end.starts_with(ESC) && body[at + 1..].starts_with('\\');
                let belled = end.starts_with(BEL) && kind == ']';
                (ended || belled).then_some(at + 1 + usize::from(ended))
            });
            ends.map_or("", |after| &body[after..])
        }
        // A character set and the like: intermediates, then one byte.
        Some(' '..='/') => {
            let body = chars.as_str();
            let end = body.find(|c| !(' '..='/').contains(&c)).unwrap_or(body.len());
            let mut last = body[end..].chars();
            match last.next() {
                Some('0'..='~') => last.as_str(),
                _ => &body[end..],
            }
        }
        Some('0'..='~') => chars.as_str(),
        _ => after,
    }
}

/// The parameters of one `ESC [ … m`.
fn select(params: &str, style: &mut Style) {
    let mut groups = params.split(';');
    let number = |text: &str| text.parse::<u32>().unwrap_or(0);
    while let Some(group) = groups.next() {
        let mut parts = group.split(':');
        let code = number(parts.next().unwrap_or_default());
        match code {
            0 => *style = Style::default(),
            1 => style.bold = true,
            2 => style.dim = true,
            3 => style.italic = true,
            23 => style.italic = false,
            4 => style.underline = parts.next() != Some("0"),
            21 => style.underline = true,
            7 => style.reverse = true,
            9 => style.strike = true,
            22 => (style.bold, style.dim) = (false, false),
            24 => style.underline = false,
            27 => style.reverse = false,
            29 => style.strike = false,
            30..=37 => style.fg = Some(Colour::Index((code - 30) as u8)),
            40..=47 => style.bg = Some(Colour::Index((code - 40) as u8)),
            90..=97 => style.fg = Some(Colour::Index((code - 90 + 8) as u8)),
            100..=107 => style.bg = Some(Colour::Index((code - 100 + 8) as u8)),
            39 => style.fg = None,
            49 => style.bg = None,
            38 | 48 | 58 => {
                // `38:5:n` and `38:2::r:g:b` in one group, `38;5;n` and `38;2;r;g;b` in several.
                let inside: Vec<&str> = parts.collect();
                let colour = if inside.is_empty() {
                    match groups.next().map(number) {
                        Some(5) => groups.next().map(|n| Colour::Index(number(n) as u8)),
                        Some(2) => {
                            let mut next = || groups.next().map_or(0, number) as u8;
                            Some(Colour::Rgb(next(), next(), next()))
                        }
                        _ => None,
                    }
                } else {
                    match (number(inside[0]), inside.len()) {
                        (5, 2..) => Some(Colour::Index(number(inside[1]) as u8)),
                        (2, 4..) => {
                            let last = |back: usize| number(inside[inside.len() - back]) as u8;
                            Some(Colour::Rgb(last(3), last(2), last(1)))
                        }
                        _ => None,
                    }
                };
                match code {
                    38 => style.fg = colour,
                    48 => style.bg = colour,
                    // The colour of underlines is read over.
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fg(index: u8) -> Style {
        Style {
            fg: Some(Colour::Index(index)),
            ..Style::default()
        }
    }

    #[test]
    fn colours_are_taken_out_and_carry_over_lines() {
        let (text, lines) = read("\u{1b}[31mred \u{1b}[1mbold\u{1b}[0m plain\n\u{1b}[32mgreen\nstill\u{1b}[m\n");
        assert_eq!(text, "red bold plain\ngreen\nstill\n");
        let bold = Style { bold: true, ..fg(1) };
        assert_eq!(
            lines,
            [
                vec![(0..4, fg(1)), (4..8, bold)],
                vec![(0..5, fg(2))],
                vec![(0..5, fg(2))]
            ]
        );
    }

    #[test]
    fn colours_of_256_and_of_red_green_and_blue() {
        let (text, lines) = read("\u{1b}[38;5;208;48:2::1:2:3ma\u{1b}[39;49;38;2;9;8;7mb\u{1b}[48:5:17mc");
        assert_eq!(text, "abc\n");
        let spans: Vec<(Option<Colour>, Option<Colour>)> = lines[0].iter().map(|(_, s)| (s.fg, s.bg)).collect();
        assert_eq!(
            spans,
            [
                (Some(Colour::Index(208)), Some(Colour::Rgb(1, 2, 3))),
                (Some(Colour::Rgb(9, 8, 7)), None),
                (Some(Colour::Rgb(9, 8, 7)), Some(Colour::Index(17))),
            ]
        );
    }

    /// Cursor moves, titles, links, pictures, clipboard writes and broken sequences: nothing of them stays.
    #[test]
    fn every_other_sequence_is_dropped() {
        let text = "a\u{1b}[2J\u{1b}[?25l\u{1b}[10;3Hb\u{1b}]0;title\u{7}c\u{1b}]8;;http://x\u{1b}\\d\u{1b}]8;;\u{1b}\\\
\u{1b}]52;c;aGk=\u{7}e\u{1b}Pq#0\u{1b}\\f\u{1b}(Bg\u{1b}7h\u{1b}[>4;2mi\u{1b}]never ends\njk\u{1b}[31\nl\u{1b}";
        let (clean, lines) = read(text);
        assert_eq!(clean, "abcdefghi\njk\nl\n");
        assert!(lines.iter().all(Vec::is_empty), "{lines:?}");
    }

    /// AC-FILES-49: as long as the line, not as its square: this one took minutes.
    #[test]
    fn a_long_line_of_titles_is_read_at_once() {
        let started = std::time::Instant::now();
        let (clean, _) = read(&"\u{1b}]0;t\u{7}a".repeat(300_000));
        assert_eq!(clean.len(), 300_001);
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }

    #[test]
    fn a_sequence_that_is_no_colour_leaves_what_follows_it() {
        let (clean, lines) = read("\u{1b}[1$mx\u{1b}[éy\u{1b}é");
        assert_eq!(clean, "xéyé\n");
        assert!(lines[0].is_empty());
    }
}
