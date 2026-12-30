//! What makes the lines of a [`Doc`] easier to read: the colours of its code and the words that changed. Slow: on a
//! background thread, once per file.

use std::ops::Range;

use zookeepr_proto::files::LineKind;

use super::doc::Doc;
use super::{tree, words};
use crate::vm::ansi::{self, Style};
use crate::vm::syntax::{CODE_MAX, Ink, LINE_MAX, Syntax, weight};

/// Spans of each line, one after another.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spans<T> {
    /// `starts[i]..starts[i + 1]` are the spans of line `i`.
    starts: Vec<u32>,
    spans: Vec<(Range<u32>, T)>,
}

impl<T> Default for Spans<T> {
    fn default() -> Self {
        Self {
            starts: Vec::new(),
            spans: Vec::new(),
        }
    }
}

impl<T> Spans<T> {
    fn of(lines: Vec<Vec<(Range<u32>, T)>>) -> Self {
        let mut all = Self {
            starts: Vec::with_capacity(lines.len() + 1),
            spans: Vec::new(),
        };
        all.starts.push(0);
        for line in lines {
            all.spans.extend(line);
            all.starts.push(all.spans.len() as u32);
        }
        all
    }

    fn line(&self, at: u32) -> &[(Range<u32>, T)] {
        match (self.starts.get(at as usize), self.starts.get(at as usize + 1)) {
            (Some(start), Some(end)) => &self.spans[*start as usize..*end as usize],
            _ => &[],
        }
    }
}

/// The dress of a [`Doc`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dress {
    inks: Spans<Ink>,
    words: Spans<()>,
    /// The colours a terminal's codes gave the lines; instead of the inks.
    styles: Spans<Style>,
}

impl Dress {
    pub fn inks(&self, line: u32) -> &[(Range<u32>, Ink)] {
        self.inks.line(line)
    }

    pub fn words(&self, line: u32) -> impl Iterator<Item = &Range<u32>> {
        self.words.line(line).iter().map(|(range, ())| range)
    }

    pub fn styles(&self, line: u32) -> &[(Range<u32>, Style)] {
        self.styles.line(line)
    }

    /// `doc` without its terminal codes, in their colours; `None` when it has none.
    pub fn coloured(doc: &Doc) -> Option<(Doc, Dress)> {
        if !doc.whole().contains('\u{1b}') {
            return None;
        }
        let (text, lines) = ansi::read(doc.whole());
        let dress = Dress {
            styles: Spans::of(lines),
            ..Dress::default()
        };
        Some((Doc::plain(&text, doc.more), dress))
    }

    /// The dress of `doc`, the file `path`.
    pub fn of(path: &str, doc: &Doc) -> Dress {
        Dress {
            inks: Spans::of(inks(path, doc)),
            words: Spans::of(changed_words(doc)),
            ..Dress::default()
        }
    }
}

fn changed_words(doc: &Doc) -> Vec<Vec<(Range<u32>, ())>> {
    let mut lines = vec![Vec::new(); doc.lines.len()];
    for (at, line) in doc.lines.iter().enumerate() {
        let Some(new) = line.pair.filter(|_| line.kind == LineKind::Removed) else {
            continue;
        };
        let (old, new_text) = (doc.text(at as u32), doc.text(new));
        if old.len().max(new_text.len()) > LINE_MAX {
            continue;
        }
        let runs = |runs: Vec<Range<u32>>| runs.into_iter().map(|run| (run, ())).collect();
        let (removed, added) = words::changed(old, new_text);
        lines[at] = runs(removed);
        lines[new as usize] = runs(added);
    }
    lines
}

/// Each run of lines is read on its own, the lines before and those after the change apart: what is open at the end of one
/// must not colour the other.
fn inks(path: &str, doc: &Doc) -> Vec<Vec<(Range<u32>, Ink)>> {
    let mut lines = vec![Vec::new(); doc.lines.len()];
    let size: usize = (0..doc.lines.len() as u32).map(|line| weight(doc.text(line))).sum();
    let Some(syntax) = Syntax::of_file(tree::name(path)).filter(|_| size <= CODE_MAX) else {
        return lines;
    };
    for run in doc.runs() {
        for (own, other) in [
            (LineKind::Added, LineKind::Removed),
            (LineKind::Removed, LineKind::Added),
        ] {
            // What is the same on both sides has its colours from the new one.
            let old = own == LineKind::Removed;
            if old && !doc.lines[run.clone()].iter().any(|line| line.kind == own) {
                continue;
            }
            let side = run.clone().filter(|at| doc.lines[*at].kind != other);
            let inks = syntax.inks(side.clone().map(|at| doc.text(at as u32)));
            for (at, spans) in side.zip(inks) {
                if !old || doc.lines[at].kind == own {
                    lines[at] = spans;
                }
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::doc::tests::diff;
    use super::*;

    /// `word=ink` of every coloured piece of `line`.
    fn colours(path: &str, text: &str) -> Vec<String> {
        let doc = Doc::plain(text, false);
        let dress = Dress::of(path, &doc);
        let of = |line: u32| {
            let text = doc.text(line).to_owned();
            let name = move |(range, ink): &(Range<u32>, Ink)| {
                format!("{}={ink:?}", &text[range.start as usize..range.end as usize])
            };
            dress.inks(line).iter().map(name).collect::<Vec<_>>()
        };
        (0..doc.lines.len() as u32).flat_map(of).collect()
    }

    /// The languages a user has most, whatever set they come from; every one of [`langs`] compiles.
    #[test]
    fn common_languages_have_colours() {
        for (path, text, want) in [
            (
                "a.rs",
                "// x\nlet s = \"a\"; // y",
                vec!["// x=Comment", "let=Keyword", "\"a\"=Text", "// y=Comment"],
            ),
            (
                "src/Cart.tsx",
                "import { useCart } from './useCart';",
                vec!["import=Keyword", "from=Keyword", "'./useCart'=Text"],
            ),
            (
                "a.ts",
                "const n: number = 0.1; /* b",
                vec!["const=Keyword", "number=Type", "0.1=Constant", "/* b=Comment"],
            ),
            (
                "Cargo.toml",
                "[a.b]\nx = \"y\" # z",
                vec!["[a.b]=Type", "\"y\"=Text", "# z=Comment"],
            ),
            ("x/Dockerfile", "FROM a:1", vec!["FROM=Keyword"]),
            ("b.ps1", "if ($true) { }", vec!["if=Keyword", "$true=Constant"]),
            ("B.kt", "val x = null", vec!["val=Keyword", "null=Constant"]),
            ("notes.unknown", "let x = 1;", vec![]),
        ] {
            let got = colours(path, text);
            let missing: Vec<_> = want.iter().filter(|want| !got.contains(&(**want).to_owned())).collect();
            assert!(
                missing.is_empty() && got.is_empty() == want.is_empty(),
                "{path}: {missing:?} not in {got:?}"
            );
        }
        for (name, text) in crate::vm::syntax::samples() {
            assert!(!colours(name, text).is_empty(), "{name}");
        }
    }

    #[test]
    fn code_in_a_template_string_is_code() {
        let got = colours("a.ts", "`a ${b ? 1 : 'c'} d`");
        assert_eq!(got, ["`a =Text", "1=Constant", "'c'=Text", " d`=Text"]);
        let got = colours("a.tsx", "return <p>Your cart is {empty('x')}</p>;");
        assert_eq!(got, ["return=Keyword", "empty=Name", "'x'=Text"]);
    }

    /// A comment that is open at the end of the removed lines or of a hunk does not reach the lines after it.
    #[test]
    fn sides_and_hunks_do_not_colour_each_other() {
        let text = "@@ 1 1\n-/* open\n+let a = 1;\n let b = 2;\n@@ 90 90\n+let c = 3;";
        let doc = Doc::compared(&diff("a.rs", text), 1);
        let dress = Dress::of("a.rs", &doc);
        let first = |line: u32| dress.inks(line).first().map(|(_, ink)| *ink);
        assert_eq!(
            [first(0), first(1), first(2), first(3)],
            [
                Some(Ink::Comment),
                Some(Ink::Keyword),
                Some(Ink::Keyword),
                Some(Ink::Keyword)
            ]
        );
    }

    #[test]
    fn changed_words_stand_in_paired_lines_alone() {
        let doc = Doc::compared(&diff("a", "@@ 1 1\n-let total = price;\n+let total = cost;\n+zzz"), 3);
        let dress = Dress::of("a", &doc);
        let words = |line| dress.words(line).cloned().collect::<Vec<_>>();
        assert_eq!((words(0).len(), words(1).len(), words(2).len()), (1, 1, 0));
        assert_eq!(words(1)[0], 12..16);
    }

    /// Each line is begun anew: a file of nothing but line ends takes minutes.
    #[test]
    fn a_file_of_very_many_lines_stays_plain() {
        let of = |lines: usize| Dress::of("a.rs", &Doc::plain(&"1\n".repeat(lines), false));
        assert!(!of(10).inks(0).is_empty());
        assert!(of(CODE_MAX / 16 + 1).inks(0).is_empty());
    }

    #[test]
    fn a_line_of_a_minified_file_stays_plain() {
        let doc = Doc::plain(&format!("let a = 1;\n{}\nlet b = 2;", "let x=1;".repeat(500)), false);
        let dress = Dress::of("a.js", &doc);
        assert!(!dress.inks(0).is_empty() && dress.inks(1).is_empty() && !dress.inks(2).is_empty());
    }
}
