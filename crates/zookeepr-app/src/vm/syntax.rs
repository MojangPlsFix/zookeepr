//! What code is made of, for its colours: `syntect` reads it with the syntaxes it brings and the few of [`langs`], and
//! every name of a scope becomes one of a handful of [`Ink`]s. Slow: on a background thread.

use std::ops::Range;
use std::sync::LazyLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

mod langs;
#[cfg(test)]
pub(crate) use langs::samples;

/// A line longer than this stays plain: one of a minified file can take seconds.
pub const LINE_MAX: usize = 1_000;
/// More code than this is better left plain, by the [`weight`] of its lines.
pub const CODE_MAX: usize = 1 << 20;

/// The bytes that line `text` counts for: each is begun anew, so that a million empty ones take minutes.
pub fn weight(text: &str) -> usize {
    text.len().max(16)
}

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

/// A language's syntax.
#[derive(Clone, Copy)]
pub struct Syntax {
    set: &'static SyntaxSet,
    syntax: &'static SyntaxReference,
}

fn found(name: &str, ending: &str) -> Option<Syntax> {
    let find = |set: &'static SyntaxSet, token: &str| {
        let named = |syntax: &&SyntaxReference| {
            syntax
                .file_extensions
                .iter()
                .any(|file| file.eq_ignore_ascii_case(token))
        };
        set.syntaxes().iter().find(named).map(|syntax| Syntax { set, syntax })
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
        .find_map(|set| find(set, name).or_else(|| find(set, ending)))
        .filter(|found| found.syntax.name != "Plain Text")
}

impl Syntax {
    /// Of the file called `name`, by the whole name or its ending.
    pub fn of_file(name: &str) -> Option<Syntax> {
        let name = name.to_ascii_lowercase();
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        found(&name, ending)
    }

    /// Of the language called `name`, as people call it over a block of code: `rust`, `rs`, `C++`.
    pub fn of_language(name: &str) -> Option<Syntax> {
        let name = name.to_ascii_lowercase();
        let ending = match name.as_str() {
            "typescript" => "ts",
            "powershell" | "pwsh" => "ps1",
            "kotlin" => "kt",
            "terraform" => "tf",
            "protobuf" => "proto",
            "bash" | "shell" | "zsh" | "console" | "shell-session" | "shellsession" | "shellscript" => "sh",
            "golang" => "go",
            "csharp" => "cs",
            "cplusplus" => "cpp",
            "docker" => "dockerfile",
            "make" => "makefile",
            other => other,
        };
        let called = || {
            let mut all = BUNDLED.syntaxes().iter();
            let syntax = all.find(|syntax| syntax.name.eq_ignore_ascii_case(&name))?;
            Some(Syntax { set: &BUNDLED, syntax })
        };
        (!name.is_empty()).then(|| found(ending, ending).or_else(called))?
    }

    /// The colours of each of `lines`, which follow on each other; fewer where one cannot be read.
    pub fn inks<'a>(self, lines: impl Iterator<Item = &'a str>) -> Vec<Vec<(Range<u32>, Ink)>> {
        let mut all = Vec::new();
        let mut state = ParseState::new(self.syntax);
        let mut stack = ScopeStack::new();
        let mut buffer = String::new();
        for text in lines {
            let mut spans: Vec<(Range<u32>, Ink)> = Vec::new();
            if text.len() > LINE_MAX {
                all.push(spans);
                continue;
            }
            buffer.clear();
            buffer.push_str(text);
            buffer.push('\n');
            let Ok(ops) = state.parse_line(&buffer, self.set) else {
                break;
            };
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
            all.push(spans);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names people write over a block of code.
    #[test]
    fn a_language_is_found_by_the_name_it_goes_by() {
        for name in [
            "rust",
            "rs",
            "Rust",
            "js",
            "javascript",
            "typescript",
            "tsx",
            "python",
            "py",
            "bash",
            "sh",
            "shell",
            "zsh",
            "console",
            "json",
            "jsonc",
            "yaml",
            "yml",
            "toml",
            "html",
            "xml",
            "css",
            "sql",
            "go",
            "golang",
            "java",
            "c",
            "cpp",
            "c++",
            "csharp",
            "c#",
            "cs",
            "ruby",
            "php",
            "swift",
            "kotlin",
            "lua",
            "powershell",
            "dockerfile",
            "makefile",
            "diff",
            "ini",
            "nix",
            "zig",
            "graphql",
            "hcl",
            "just",
        ] {
            assert!(Syntax::of_language(name).is_some(), "{name}");
        }
        for name in ["", "text", "mermaid", "txt", "plain", "nonsense"] {
            assert!(Syntax::of_language(name).is_none(), "{name}");
        }
    }

    #[test]
    fn what_a_line_opens_goes_on_in_the_next() {
        let rust = Syntax::of_language("rust").expect("rust");
        let inks = rust.inks("/* a\nb */ let".lines());
        assert_eq!(inks[1], [(0..4, Ink::Comment), (5..8, Ink::Keyword)]);
    }
}
