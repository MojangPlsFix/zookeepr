//! The lines a note is on: what is kept of them and of the lines beside them, and where they are later. Both halves use it:
//! the app for the box that is still being written in, the core for what it keeps. Pure.

use serde::{Deserialize, Serialize};

/// How many of a note's lines are kept, and how many characters of each.
pub const MAX_CODE_LINES: usize = 50;
pub const MAX_CODE_CHARS: usize = 500;
/// How many of the lines on each side that say something tell them from others that read the same, and how many lines on
/// each side are looked at for these.
const BESIDE: usize = 3;
const REACH: usize = 8;
/// Text with fewer letters and digits (`}`, `end`, an empty line) stands in many a place: beside a line it says nothing.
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
    /// The code stood once in the whole file then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alone: bool,
}

/// A line as it is kept and compared.
#[must_use]
pub fn cut(line: &str) -> &str {
    let line = line.strip_suffix('\r').unwrap_or(line);
    line.char_indices()
        .nth(MAX_CODE_CHARS)
        .map_or(line, |(end, _)| &line[..end])
}

fn bare(line: &str) -> impl Iterator<Item = char> + '_ {
    line.chars().filter(|c| !c.is_whitespace())
}

/// Whether two lines read the same but for spacing, which a comparison may have left out.
fn alike(a: &str, b: &str) -> bool {
    a == b || bare(a).eq(bare(b))
}

fn tells(line: &str) -> bool {
    line.chars().filter(|c| c.is_alphanumeric()).take(TELLING).count() == TELLING
}

/// The first of `lines` that say enough, as far as they are known.
fn beside<'a>(lines: impl Iterator<Item = Option<&'a str>>) -> Vec<String> {
    let mut telling = 0;
    let enough = |line: &&str| {
        let more = telling < BESIDE;
        telling += usize::from(tells(line));
        more
    };
    let known = lines.take(REACH).map_while(|line| line.map(cut)).take_while(enough);
    known.map(str::to_owned).collect()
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
            alone: self.alone,
        }
    }

    /// The lines `first..=last` (from 1) of `lines`, of which those that are not known are `None`; as far as they are.
    /// `whole`: the file has no others.
    #[must_use]
    pub fn of(lines: &[Option<&str>], first: u32, last: u32, whole: bool) -> Quote {
        let (start, end) = ((first as usize).saturating_sub(1), last as usize);
        let from = |at: usize| lines.get(at..).unwrap_or_default().iter().copied();
        let kept = end.saturating_sub(start).min(MAX_CODE_LINES);
        let mut before = beside(lines.get(..start).unwrap_or_default().iter().rev().copied());
        before.reverse();
        let mut quote = Quote {
            code: from(start)
                .take(kept)
                .map_while(|line| line.map(cut))
                .map(str::to_owned)
                .collect(),
            before,
            after: beside(from(end)),
            alone: false,
        };
        quote.alone = whole && !quote.code.is_empty() && quote.places(lines, alike).nth(1).is_none();
        quote
    }

    /// Where the code reads as it did.
    fn places<'a>(
        &'a self,
        lines: &'a [Option<&'a str>],
        same: fn(&str, &str) -> bool,
    ) -> impl Iterator<Item = usize> + 'a {
        let reads = move |at: &usize| {
            let there = lines.get(*at..at + self.code.len());
            there.is_some_and(|there| {
                let mut pairs = self.code.iter().zip(there);
                pairs.all(|(kept, line)| line.is_some_and(|line| same(cut(line), kept)))
            })
        };
        (0..lines.len()).filter(reads)
    }

    /// How many of the lines beside it that say something are there around `at` in `lines`, and how many could be.
    fn company(&self, at: usize, span: usize, lines: &[Option<&str>]) -> (usize, usize) {
        let count = |kept: &mut dyn Iterator<Item = &String>, there: &mut dyn Iterator<Item = Option<&str>>| {
            let (mut found, mut known, mut same) = (0, 0, true);
            for kept in kept {
                // Before the first line and behind the last there is none; what is not shown says nothing.
                let line = there.next().unwrap_or(Some(""));
                let Some(line) = line else { break };
                same = same && alike(cut(line), kept);
                if tells(kept) {
                    known += 1;
                    found += usize::from(same);
                }
            }
            (found, known)
        };
        let up = &mut lines[..at].iter().rev().copied();
        let down = &mut lines.get(at + span..).unwrap_or_default().iter().copied();
        let (before, after) = (
            count(&mut self.before.iter().rev(), up),
            count(&mut self.after.iter(), down),
        );
        (before.0 + after.0, before.1 + after.1)
    }

    /// Whether everything beside it is there around `first..=last` in `lines`.
    #[must_use]
    pub fn is_whole(&self, first: u32, last: u32, lines: &[Option<&str>]) -> bool {
        let (found, known) = self.company(first as usize - 1, (last - first) as usize + 1, lines);
        found == known && known > 0
    }

    /// Where lines that were `first..=last` are in `lines` now; `None` when they are gone, or when it is not clear which of
    /// several they are: they are never taken for others that read alike.
    ///
    /// Where they were they still are if they read as they did, spacing aside, and anything beside them that says something
    /// does too, or it stood once in the file and still does. Elsewhere they are only where more than half of that does, and no other place has as much; or, if the
    /// code stood once in the file, where it stands once.
    #[must_use]
    pub fn find(&self, first: u32, last: u32, lines: &[Option<&str>]) -> Option<(u32, u32)> {
        if self.code.is_empty() || first == 0 || last < first {
            return None;
        }
        let (was, span) = (first as usize - 1, (last - first) as usize + 1);
        let fits = |at: &usize| at + span <= lines.len();
        let mut places: Vec<usize> = self.places(lines, <str as PartialEq>::eq).filter(fits).collect();
        if places.is_empty() {
            places.extend(self.places(lines, alike).filter(fits));
        }
        let mut here = None;
        let same = |(kept, line): (&String, &Option<&str>)| line.is_some_and(|line| alike(cut(line), kept));
        if let Some(there) = lines.get(was..was + span)
            && self.code.iter().zip(there).all(same)
        {
            here = Some(self.company(was, span, lines));
        }
        let mut best: Option<(usize, usize, usize)> = None;
        let mut tie = false;
        let mut others = 0;
        for at in places.into_iter().filter(|at| *at != was) {
            others += 1;
            let (found, known) = self.company(at, span, lines);
            match best {
                Some((_, most, _)) if found < most => {}
                Some((_, most, _)) if found == most => tie = true,
                _ => (best, tie) = (Some((at, found, known)), false),
            }
        }
        let place = |at: usize| {
            let start = u32::try_from(at + 1).ok()?;
            Some((start, start + (last - first)))
        };
        let most = best.map_or(0, |(_, found, _)| found);
        if let Some((found, known)) = here
            && found >= most
            && (found > 0 || known == 0 || self.alone && others == 0)
        {
            return place(was);
        }
        let (at, found, known) = best?;
        let clear = !tie && 2 * found > known;
        let only = self.alone && here.is_none() && others == 1;
        if clear || only { place(at) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(text: &str) -> Vec<Option<&str>> {
        text.lines().map(|line| (line != "?").then_some(line)).collect()
    }

    fn found(was: &str, (first, last): (u32, u32), now: &str) -> Option<(u32, u32)> {
        Quote::of(&known(was), first, last, true).find(first, last, &known(now))
    }

    /// The four cases of the fifth review.
    #[test]
    fn a_comment_never_goes_to_another_line_that_reads_alike() {
        let check = "fn sync() {\n  load_all();\n  Ok(())\n}\nfn check() {\n  count_failed();\n  Ok(())\n}\n";
        // A function above it: another `Ok(())` is where it was.
        let above = "fn first() {\n  begin();\n}\n\n".to_owned() + check;
        assert_eq!(found(check, (7, 7), &above), Some((11, 11)));
        let slid = "fn new() {\n  other_work();\n  more();\n  Ok(())\n}\n\nfn sync() {\n  load_all();\n  Ok(())\n}\nfn check() {\n  count_failed();\n  Ok(())\n}\n";
        assert_eq!(found(check, (3, 3), slid), Some((9, 9)));

        // The line above it changed, it did not.
        let ends = "fn one() {\n  first();\n}\nfn two() {\n  second();\n}\nfn three() {}\n";
        assert_eq!(found(ends, (6, 6), &ends.replace("second", "another")), Some((6, 6)));

        // Just this one changed; one like it is left in another function, or two.
        let returns =
            "fn one() {\n  let a = first();\n  return None;\n}\nfn two() {\n  let b = second();\n  return None;\n}\n";
        let changed = returns.replacen("return None", "return Some(a)", 1);
        assert_eq!(found(returns, (3, 3), &changed), None);
        // Its whole function goes.
        let removed: String = returns.lines().skip(4).map(|line| format!("{line}\n")).collect();
        assert_eq!(found(returns, (3, 3), &removed), None);

        // Spacing hidden: the old line is shown with the spacing of the new one, which another old line has.
        let shown = Quote {
            code: vec!["  save(it);".to_owned()],
            ..Quote::default()
        };
        assert_eq!(
            shown.find(3, 3, &known("  save(it);\nx\n    save(it);\n")),
            Some((3, 3))
        );
    }

    #[test]
    fn two_places_with_as_much_beside_them_are_none() {
        let was = "start here\ncode();\nstop here\n";
        assert_eq!(found(was, (2, 2), &format!("new\n{was}{was}")), None);
        assert_eq!(found(was, (2, 2), &format!("new\n{was}other\ncode();\n")), Some((3, 3)));
        // What says little beside it does not count.
        assert_eq!(found("{\ncode();\n}\ncode();\n", (2, 2), "x\n{\n{\ncode();\n}\n"), None);
    }

    #[test]
    fn code_that_stood_once_is_found_where_it_stands_once() {
        assert_eq!(found("a\nonly();\nb\n", (2, 2), "x\ny\nz\nonly();\n"), Some((4, 4)));
        assert_eq!(
            found("above\nonly();\nbelow\n", (2, 2), "other\nonly();\nlines\nonly();\n"),
            None
        );
        assert_eq!(found("a\nonly(1);\nb\n", (2, 2), "x\nonly(2);\n"), None);
        let part = Quote::of(&known("a\nonly();\nb"), 2, 2, false);
        assert!(!part.alone, "nobody knows what else is in the file");
        assert_eq!(part.find(2, 2, &known("x\ny\nz\nonly();")), None);
    }

    #[test]
    fn what_is_not_known_is_no_line_and_speaks_for_nothing() {
        assert_eq!(Quote::of(&known("?\nb\nc\n?\ne"), 3, 5, false).code, ["c"]);
        assert_eq!(Quote::of(&known("?\nb\nc\n?\ne"), 3, 3, false).before, ["b"]);
        assert_eq!(found("one line\n", (1, 1), "?\n?\n"), None);
        assert_eq!(Quote::default().find(1, 1, &known("a")), None);
        let quote = Quote::of(&known("above\ncode();\nbelow\nmore"), 2, 2, false);
        assert_eq!(quote.find(2, 2, &known("new\nabove\ncode();\n?\n?")), Some((3, 3)));
    }

    #[test]
    fn spacing_is_no_other_line() {
        let quote = Quote::of(&known("if x {\nreturn y;\n}\nafter it"), 2, 2, false);
        assert_eq!(
            quote.find(2, 2, &known("above\nif x {\n    return  y;\n}\n    after it")),
            Some((3, 3))
        );
    }

    #[test]
    fn a_long_range_is_kept_in_part_and_keeps_its_length() {
        let long: String = (1..=80).map(|n| format!("{n}{}\n", "é".repeat(600))).collect();
        let quote = Quote::of(&known(&long), 1, 78, true);
        assert_eq!(
            (quote.code.len(), quote.code[0].chars().count()),
            (MAX_CODE_LINES, MAX_CODE_CHARS)
        );
        assert_eq!(quote.after.len(), 2);
        assert_eq!(quote.find(1, 78, &known(&long)), Some((1, 78)));
        assert_eq!(quote.find(1, 78, &known(&format!("new\n{long}"))), Some((2, 79)));
        let short: String = long.lines().take(60).map(|line| format!("{line}\n")).collect();
        assert_eq!(quote.find(1, 78, &known(&short)), None, "the end of it is gone");
    }

    /// 50 lines that are gone from a file of 110,000: a second and more when each kept line was looked for by itself.
    #[test]
    fn a_large_file_is_gone_through_once() {
        let file: Vec<String> = (0..110_000)
            .map(|n| format!("    let value{n} = compute({n});"))
            .collect();
        let mut lines: Vec<Option<&str>> = file.iter().map(|line| Some(line.as_str())).collect();
        let quote = Quote::of(&lines, 50_000, 50_049, false);
        lines.drain(49_999..50_049);
        let start = std::time::Instant::now();
        assert_eq!(quote.find(50_000, 50_049, &lines), None);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(900),
            "{:?}",
            start.elapsed()
        );
    }
}
