//! What a line of code is made of, for its colours: `syntect` reads it with the syntaxes it brings and the few of
//! [`langs`], and every name of a scope becomes one of a handful of [`Ink`]s. Slow: on a background thread, once per file.

use std::ops::Range;
use std::sync::LazyLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use zookeepr_proto::files::LineKind;

use super::doc::Doc;
use super::words;

#[path = "langs.rs"]
mod langs;

/// A line longer than this stays plain: one of a minified file can take seconds.
const LINE_MAX: usize = 1_000;
/// So does a file with more code than this.
const FILE_MAX: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Keyword,
    Text,
    Comment,
    Constant,
    Type,
    Name,
}

/// Which scopes have a colour; the innermost that is listed wins, `None` ends the search plain.
static INKS: LazyLock<Vec<(Scope, Option<Ink>)>> = LazyLock::new(|| {
    let ink = |names: &str, ink| {
        let scopes = names.split(' ').filter_map(|name| Scope::new(name).ok());
        scopes.map(|scope| (scope, ink)).collect::<Vec<_>>()
    };
    [
        ink("comment", Some(Ink::Comment)),
        // Before what they stand in.
        ink("keyword.operator punctuation.section.interpolation meta.interpolation source", None),
        ink("keyword storage entity.name.tag markup.heading", Some(Ink::Keyword)),
        ink("string markup.raw markup.inline.raw", Some(Ink::Text)),
        ink("constant support.constant variable.language markup.list.numbered.bullet", Some(Ink::Constant)),
        ink(
            "entity.name.type entity.name.class entity.name.struct entity.name.enum entity.name.trait entity.name.namespace \
             entity.name.impl entity.other.inherited-class entity.other.attribute-name support.type support.class",
            Some(Ink::Type),
        ),
        ink("entity.name.function support.function variable.function entity.name.section", Some(Ink::Name)),
    ]
    .concat()
});

fn ink(scope: Scope) -> Option<Option<Ink>> {
    INKS.iter()
        .find(|(name, _)| name.is_prefix_of(scope))
        .map(|(_, ink)| *ink)
}

/// The syntaxes `syntect` brings.
static BUNDLED: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
static OWN: LazyLock<SyntaxSet> = LazyLock::new(langs::set);

/// The syntax for the file `path`, by its whole name or its ending.
fn syntax(path: &str) -> Option<(&'static SyntaxSet, &'static SyntaxReference)> {
    let name = super::tree::name(path).to_ascii_lowercase();
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let find = |set: &'static SyntaxSet, token: &str| {
        let named = |syntax: &&SyntaxReference| {
            syntax
                .file_extensions
                .iter()
                .any(|file| file.eq_ignore_ascii_case(token))
        };
        set.syntaxes().iter().find(named).map(|syntax| (set, syntax))
    };
    let ending = match ending {
        "jsonc" | "json5" | "webmanifest" => "json",
        "mjs" | "cjs" => "js",
        "pyi" => "py",
        "svg" | "xaml" | "csproj" | "props" => "xml",
        "ksh" => "sh",
        other => other,
    };
    [&*OWN, &*BUNDLED]
        .into_iter()
        .find_map(|set| find(set, &name).or_else(|| find(set, ending)))
        .filter(|(_, syntax)| syntax.name != "Plain Text")
}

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

/// What makes the lines of a [`Doc`] easier to read: colours, and the words that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dress {
    inks: Spans<Ink>,
    words: Spans<()>,
}

impl Dress {
    pub fn inks(&self, line: u32) -> &[(Range<u32>, Ink)] {
        self.inks.line(line)
    }

    pub fn words(&self, line: u32) -> impl Iterator<Item = &Range<u32>> {
        self.words.line(line).iter().map(|(range, ())| range)
    }

    /// The dress of `doc`, the file `path`.
    pub fn of(path: &str, doc: &Doc) -> Dress {
        Dress {
            inks: Spans::of(inks(path, doc)),
            words: Spans::of(changed_words(doc)),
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
    let size: usize = (0..doc.lines.len() as u32).map(|line| doc.text(line).len()).sum();
    let Some((set, syntax)) = syntax(path).filter(|_| size <= FILE_MAX) else {
        return lines;
    };
    let mut buffer = String::new();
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
            let mut state = ParseState::new(syntax);
            let mut stack = ScopeStack::new();
            for at in run.clone().filter(|at| doc.lines[*at].kind != other) {
                let text = doc.text(at as u32);
                if text.len() > LINE_MAX {
                    continue;
                }
                buffer.clear();
                buffer.push_str(text);
                buffer.push('\n');
                let Ok(ops) = state.parse_line(&buffer, set) else { break };
                let mut spans: Vec<(Range<u32>, Ink)> = Vec::new();
                let mut from = 0;
                let mut paint = |range: Range<usize>, stack: &ScopeStack| {
                    let range = range.start as u32..range.end.min(text.len()) as u32;
                    let found = stack.as_slice().iter().rev().find_map(|scope| ink(*scope)).flatten();
                    let Some(ink) = found.filter(|_| range.start < range.end) else {
                        return;
                    };
                    match spans.last_mut() {
                        Some((last, same)) if last.end == range.start && *same == ink => last.end = range.end,
                        _ => spans.push((range, ink)),
                    }
                };
                for (at, op) in &ops {
                    paint(from..*at, &stack);
                    from = *at;
                    if stack.apply(op).is_err() {
                        break;
                    }
                }
                paint(from..text.len(), &stack);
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
        for (name, text) in langs::samples() {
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

    #[test]
    fn a_line_of_a_minified_file_stays_plain() {
        let doc = Doc::plain(&format!("let a = 1;\n{}\nlet b = 2;", "let x=1;".repeat(500)), false);
        let dress = Dress::of("a.js", &doc);
        assert!(!dress.inks(0).is_empty() && dress.inks(1).is_empty() && !dress.inks(2).is_empty());
    }
}
