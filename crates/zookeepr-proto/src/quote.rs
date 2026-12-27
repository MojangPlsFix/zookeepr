//! The lines a note is on: what is kept of them and of the lines beside them, and where they are later. Both halves use it:
//! the app for the box that is still being written in, the core for what it keeps. Pure.

use serde::{Deserialize, Serialize};

/// How many of a note's lines are kept, and how many characters of each.
pub const MAX_CODE_LINES: usize = 50;
pub const MAX_CODE_CHARS: usize = 500;
/// How many lines before and behind them tell them from others that read the same.
const BESIDE: usize = 2;
/// Text with fewer letters and digits (`}`, `end`) stands in many a place.
const TELLING: usize = 4;

/// Lines of a file as they read once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    /// Without endings; a long range only as far as is kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code: Vec<String>,
    /// The lines before it, in the order of the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    /// The lines behind the last of its range.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
}

/// A line as it is kept and compared.
#[must_use]
pub fn cut(line: &str) -> &str {
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.char_indices()
        .nth(MAX_CODE_CHARS)
        .map_or(line, |(end, _)| &line[..end])
}

/// Whether two lines read the same but for spacing, which a comparison may have left out.
fn alike(a: &str, b: &str) -> bool {
    let bare = |line: &str| line.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    a == b || bare(a) == bare(b)
}

impl Quote {
    /// Each line as it is kept.
    #[must_use]
    pub fn cut(&self) -> Quote {
        let all = |lines: &[String]| lines.iter().map(|line| cut(line).to_owned()).collect();
        Quote {
            code: all(&self.code),
            before: all(&self.before),
            after: all(&self.after),
        }
    }

    /// The lines `first..=last` (from 1) of `lines`, of which those that are not known are `None`; as far as they are.
    #[must_use]
    pub fn of(lines: &[Option<&str>], first: u32, last: u32) -> Quote {
        let (first, last) = (first as usize, last as usize);
        let line = |number: usize| lines.get(number.checked_sub(1)?).copied().flatten().map(cut);
        let run = |range: std::ops::RangeInclusive<usize>| -> Vec<String> {
            range.map_while(line).map(str::to_owned).collect()
        };
        let mut before: Vec<String> = (1..=BESIDE)
            .map_while(|up| line(first.checked_sub(up)?))
            .map(str::to_owned)
            .collect();
        before.reverse();
        Quote {
            code: run(first..=last.min(first + MAX_CODE_LINES - 1)),
            before,
            after: run(last + 1..=last + BESIDE),
        }
    }

    /// Where lines that were `first..=last` are in `lines` now, `None` when they are gone: where they read as they did, with
    /// the most of what stood beside them, and nearest to where they were. Text that stands in several places, or says too
    /// little to be known by, is only found with something of what stood beside it.
    #[must_use]
    pub fn find(&self, first: u32, last: u32, lines: &[Option<&str>]) -> Option<(u32, u32)> {
        if self.code.is_empty() {
            return None;
        }
        let was = first.saturating_sub(1) as usize;
        let span = last.saturating_sub(first) as usize + 1;
        let line = |at: usize| lines.get(at).copied().flatten().map(cut);
        let beside = |at: usize| {
            let up = (1..).zip(self.before.iter().rev());
            let up = up.take_while(|(up, kept)| at.checked_sub(*up).and_then(line) == Some(kept));
            let down = self.after.iter().enumerate();
            let down = down.take_while(|(down, kept)| line(at + span + down) == Some(kept));
            up.count() + down.count()
        };
        let reads = |at: &usize| {
            (at + span <= lines.len()) && self.code.iter().zip(*at..).all(|(kept, at)| line(at) == Some(kept))
        };
        let places: Vec<(usize, usize)> = (0..lines.len()).filter(reads).map(|at| (at, beside(at))).collect();
        let (at, known) = *places
            .iter()
            .min_by_key(|(at, known)| (std::cmp::Reverse(*known), at.abs_diff(was)))?;
        let says = self
            .code
            .iter()
            .flat_map(|line| line.chars())
            .filter(|c| c.is_alphanumeric());
        let common = places.len() > 1 || says.take(TELLING).count() < TELLING;
        if common && known == 0 && !(self.before.is_empty() && self.after.is_empty()) {
            return None;
        }
        let start = u32::try_from(at + 1).ok()?;
        Some((start, start + (last - first)))
    }

    /// [`Quote::find`], and where no line reads just like it, one that differs in spacing alone.
    #[must_use]
    pub fn find_alike(&self, first: u32, last: u32, lines: &[Option<&str>]) -> Option<(u32, u32)> {
        self.find(first, last, lines).or_else(|| {
            let at = |kept: &String| {
                let mut same = lines.iter().flatten().filter(|line| alike(cut(line), kept));
                same.next().map_or_else(|| kept.clone(), |line| cut(line).to_owned())
            };
            let bare = |kept: &[String]| kept.iter().map(at).collect::<Vec<_>>();
            let spaced = Quote {
                code: bare(&self.code),
                before: bare(&self.before),
                after: bare(&self.after),
            };
            spaced.find(first, last, lines)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(text: &str) -> Vec<Option<&str>> {
        text.lines().map(|line| (line != "?").then_some(line)).collect()
    }

    fn found(was: &str, (first, last): (u32, u32), now: &str) -> Option<(u32, u32)> {
        Quote::of(&known(was), first, last).find(first, last, &known(now))
    }

    #[test]
    fn lines_are_found_by_their_text_and_what_stands_beside_them() {
        let was = "a\nfn one() {\n  first();\n}\nfn two() {\n  second();\n}\n";
        assert_eq!(found(was, (6, 6), was), Some((6, 6)));
        // The nearest `}` is another one.
        let above = "a\nfn two() {\n  second();\n}\nfn three() {\n  third();\n}\n";
        assert_eq!(found(was, (7, 7), above), Some((4, 4)));
        assert_eq!(
            found(was, (7, 7), "x\ny\nfn three() {\n  third();\n}\n"),
            None,
            "gone, with others like it"
        );
        assert_eq!(
            found(was, (2, 4), "new\nnew\na\nfn one() {\n  first();\n}\n"),
            Some((4, 6))
        );
        assert_eq!(
            found(was, (6, 6), "quite\n  second();\nother\n"),
            Some((2, 2)),
            "it says enough"
        );
        assert_eq!(found(was, (6, 6), "  second(1);\n"), None);
        assert_eq!(found("x\ny\n", (1, 2), "x\nq\ny\n"), None, "split up");
        assert_eq!(found("x\n", (1, 1), ""), None);
        // Alone in its file it has nothing beside it.
        assert_eq!(found("}\n", (1, 1), "a\n}\n"), Some((2, 2)));
    }

    #[test]
    fn what_is_not_known_is_no_line() {
        assert_eq!(Quote::of(&known("?\nb\nc\n?\ne"), 3, 5).code, ["c"]);
        assert_eq!(Quote::of(&known("?\nb\nc\n?\ne"), 3, 3).before, ["b"]);
        assert_eq!(found("one line\n", (1, 1), "?\n?\n"), None);
        assert_eq!(Quote::default().find(1, 1, &known("a")), None);
    }

    #[test]
    fn spacing_alone_is_no_other_line_where_a_comparison_left_it_out() {
        let quote = Quote::of(&known("if x {\nreturn y;\n}"), 2, 2);
        let now = known("a\nif x {\n    return  y;\n}");
        assert_eq!(quote.find(2, 2, &now), None);
        assert_eq!(quote.find_alike(2, 2, &now), Some((3, 3)));
    }

    #[test]
    fn a_long_range_is_kept_in_part_and_keeps_its_length() {
        let long: String = (1..=80).map(|n| format!("{n}{}\n", "é".repeat(600))).collect();
        let quote = Quote::of(&known(&long), 1, 78);
        assert_eq!(
            (quote.code.len(), quote.code[0].chars().count()),
            (MAX_CODE_LINES, MAX_CODE_CHARS)
        );
        assert_eq!(quote.after.len(), 2);
        assert_eq!(quote.find(1, 78, &known(&long)), Some((1, 78)));
        let more = format!("new\n{long}");
        assert_eq!(quote.find(1, 78, &known(&more)), Some((2, 79)));
    }
}
