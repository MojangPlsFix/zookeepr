//! Languages `syntect` brings no syntax for, or an old one: enough of each for comments, strings, keywords, numbers and
//! names to be told apart.

use syntect::parsing::syntax_definition::{
    Context, ContextReference, MatchOperation, MatchPattern, Pattern, SyntaxDefinition,
};
use syntect::parsing::{Scope, SyntaxSet, SyntaxSetBuilder};

/// A kind of string: what opens it and what ends it, as regular expressions.
struct Quote {
    open: &'static str,
    close: &'static str,
    /// It goes over several lines.
    lines: bool,
    /// What opens and ends code in it.
    code: Option<(&'static str, &'static str)>,
}

const fn quote(open: &'static str, close: &'static str) -> Quote {
    Quote {
        open,
        close,
        lines: false,
        code: None,
    }
}

const fn block(open: &'static str, close: &'static str) -> Quote {
    Quote {
        lines: true,
        ..quote(open, close)
    }
}

struct Lang {
    /// Endings and whole names of its files, lowercase.
    files: &'static str,
    line_comment: &'static str,
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [Quote],
    keywords: &'static str,
    constants: &'static str,
    /// More patterns, before all others but the comments.
    more: &'static [(&'static str, &'static str)],
    /// Upper and lower case are one.
    any_case: bool,
}

const PLAIN: Lang = Lang {
    files: "",
    line_comment: "//",
    block_comment: Some((r"/\*", r"\*/")),
    quotes: &[quote("\"", "\"")],
    keywords: "",
    constants: "true false null",
    more: &[],
    any_case: false,
};

const LANGS: &[Lang] = &[
    Lang {
        files: "ts tsx mts cts jsx",
        quotes: &[
            quote("\"", "\""),
            quote("'", "'"),
            Quote {
                code: Some((r"\$\{", r"\}")),
                ..block("`", "`")
            },
        ],
        keywords: "abstract as asserts async await break case catch class const continue debugger declare default delete do else \
                   enum export extends finally for from function get if implements import in infer instanceof interface is \
                   keyof let namespace new of override private protected public readonly return satisfies set static super \
                   switch throw try type typeof var void while with yield",
        constants: "true false null undefined NaN Infinity this",
        more: &[
            // What stands between the tags of JSX is text.
            (r">[^<>{}=;()]*(?=[<{])", "text"),
            (
                r"\b(string|number|boolean|any|unknown|never|object|symbol|bigint)\b",
                "support.type",
            ),
        ],
        ..PLAIN
    },
    Lang {
        files: "toml",
        line_comment: "#",
        block_comment: None,
        quotes: &[
            block("\"\"\"", "\"\"\""),
            block("'''", "'''"),
            quote("\"", "\""),
            quote("'", "'"),
        ],
        constants: "true false inf nan",
        more: &[
            (r"^\s*\[\[?[^\]]*\]\]?", "entity.name.type"),
            (r"\b\d{4}-\d\d-\d\d([T ][\d:.]+(Z|[+-][\d:]+)?)?", "constant.numeric"),
        ],
        ..PLAIN
    },
    Lang {
        files: "ini cfg conf editorconfig gitconfig .gitconfig .npmrc properties desktop service env",
        line_comment: "[#;]",
        block_comment: None,
        quotes: &[quote("\"", "\"")],
        more: &[
            (r"^\s*\[[^\]]*\]", "entity.name.type"),
            (r"^\s*[\w.\-]+(?=\s*=)", "entity.name.function"),
        ],
        ..PLAIN
    },
    Lang {
        files: "ps1 psm1 psd1",
        line_comment: "#",
        block_comment: Some(("<#", "#>")),
        quotes: &[
            block("@\"", "^\"@"),
            block("@'", "^'@"),
            quote("\"", "\""),
            quote("'", "'"),
        ],
        keywords: "begin break catch class continue data do dynamicparam else elseif end enum exit filter finally for foreach \
                   from function hidden if in param process return static switch throw trap try until using while",
        constants: "",
        more: &[
            (r"\$(true|false|null)\b", "constant.language"),
            (r"\[[\w.\[\]]+\]", "support.type"),
            (r"\s-[A-Za-z]+\b", "entity.other.attribute-name"),
            (r"\b[A-Za-z]+-[A-Za-z]\w*", "entity.name.function"),
        ],
        any_case: true,
    },
    Lang {
        files: "dockerfile containerfile dockerignore",
        line_comment: "#",
        block_comment: None,
        quotes: &[quote("\"", "\""), quote("'", "'")],
        keywords: "add arg as cmd copy entrypoint env expose from healthcheck label maintainer onbuild run shell stopsignal user \
                   volume workdir",
        constants: "",
        more: &[(r"\$\{?\w+\}?", "constant.other")],
        any_case: true,
    },
    Lang {
        files: "kt kts",
        quotes: &[
            block("\"\"\"", "\"\"\""),
            Quote {
                code: Some((r"\$\{", r"\}")),
                ..quote("\"", "\"")
            },
            quote("'", "'"),
        ],
        keywords: "abstract actual annotation as break by catch class companion const constructor continue crossinline data do \
                   else enum expect external final finally for fun if import in infix init inline inner interface internal is \
                   lateinit noinline object open operator out override package private protected public reified return sealed \
                   super suspend tailrec throw try typealias val value var vararg when where while",
        constants: "true false null this it",
        ..PLAIN
    },
    Lang {
        files: "swift",
        quotes: &[
            block("\"\"\"", "\"\"\""),
            Quote {
                code: Some((r"\\\(", r"\)")),
                ..quote("\"", "\"")
            },
        ],
        keywords: "actor any as associatedtype async await break case catch class continue convenience default defer deinit do \
                   else enum extension fallthrough fileprivate final for func get guard if import in indirect init inout \
                   internal is lazy let mutating nonisolated open operator override private protocol public repeat required \
                   rethrows return set some static struct subscript super switch throw throws try typealias unowned var weak \
                   where while",
        constants: "true false nil self Self",
        ..PLAIN
    },
    Lang {
        files: "zig zon",
        block_comment: None,
        quotes: &[quote(r"\\\\", r"(?m:$)\n?"), quote("\"", "\""), quote("'", "'")],
        keywords: "addrspace align allowzero and anyframe anytype asm async await break callconv catch comptime const continue \
                   defer else enum errdefer error export extern fn for if inline linksection noalias noinline nosuspend opaque \
                   or orelse packed pub resume return struct suspend switch test threadlocal try union unreachable var \
                   volatile while",
        constants: "true false null undefined",
        more: &[
            (r"@\w+", "support.function"),
            (
                r"\b([iu]\d+|f\d+|usize|isize|bool|void|type|noreturn)\b",
                "support.type",
            ),
        ],
        ..PLAIN
    },
    Lang {
        files: "dart",
        quotes: &[
            block("\"\"\"", "\"\"\""),
            block("'''", "'''"),
            Quote {
                code: Some((r"\$\{", r"\}")),
                ..quote("\"", "\"")
            },
            Quote {
                code: Some((r"\$\{", r"\}")),
                ..quote("'", "'")
            },
        ],
        keywords: "abstract as assert async await base break case catch class const continue covariant default deferred do dynamic \
                   else enum export extends extension external factory final finally for get if implements import in interface \
                   is late library mixin new on operator part required rethrow return sealed set static super switch sync throw \
                   try typedef var void when while with yield",
        constants: "true false null this",
        ..PLAIN
    },
    Lang {
        files: "tf tfvars hcl",
        line_comment: "(#|//)",
        quotes: &[Quote {
            code: Some((r"\$\{", r"\}")),
            ..quote("\"", "\"")
        }],
        keywords: "data dynamic for if in locals module moved output provider provisioner resource terraform variable",
        ..PLAIN
    },
    Lang {
        files: "proto graphql gql prisma",
        line_comment: "(//|#)",
        quotes: &[block("\"\"\"", "\"\"\""), quote("\"", "\""), quote("'", "'")],
        keywords: "datasource directive enum extend extends fragment generator implements import input interface map message model \
                   mutation on oneof option optional package query repeated reserved returns rpc scalar schema service stream \
                   subscription syntax type union",
        ..PLAIN
    },
    Lang {
        files: "nix",
        line_comment: "#",
        quotes: &[
            Quote {
                code: Some((r"\$\{", r"\}")),
                ..block("''", "''")
            },
            Quote {
                code: Some((r"\$\{", r"\}")),
                ..block("\"", "\"")
            },
        ],
        keywords: "assert else if import in inherit let or rec then with",
        ..PLAIN
    },
    Lang {
        files: "just justfile .justfile gitignore .gitignore .gitattributes .dockerignore",
        line_comment: "#",
        block_comment: None,
        quotes: &[quote("\"", "\""), quote("'", "'")],
        keywords: "alias else export if import mod set",
        more: &[
            (r"^@?[\w-]+(?=[^:=]*:(?!=))", "entity.name.function"),
            (r"\{\{[^}]*\}\}", "constant.other"),
        ],
        ..PLAIN
    },
];

/// A file of each language with something in it that has a colour.
#[cfg(test)]
pub(super) fn samples() -> Vec<(&'static str, &'static str)> {
    let name = |lang: &Lang| lang.files.split(' ').next().unwrap_or_default();
    let named = LANGS.iter().map(|lang| {
        (
            name(lang),
            if lang.line_comment.contains('#') {
                "# a \"b\""
            } else {
                "// a"
            },
        )
    });
    named.collect()
}

/// The reference to a context of the same syntax, whose variant only `syntect` itself can write in code.
fn to(name: &str) -> Vec<ContextReference> {
    serde_json::from_value(serde_json::json!([{ "Named": name }])).unwrap_or_default()
}

fn scopes(name: &str) -> Vec<Scope> {
    Scope::new(name).ok().into_iter().collect()
}

fn rule(regex: &str, scope: &str, operation: MatchOperation) -> Pattern {
    Pattern::Match(MatchPattern::new(
        false,
        regex.to_owned(),
        scopes(scope),
        None,
        operation,
        None,
    ))
}

fn words(words: &str, case: &str) -> Option<String> {
    let words: Vec<&str> = words.split_whitespace().collect();
    (!words.is_empty()).then(|| format!(r"{case}(?<![\w$.])({})(?![\w$])", words.join("|")))
}

fn context(scope: &str, patterns: Vec<Pattern>) -> Context {
    let mut context = Context::new(true);
    context.meta_scope = scopes(scope);
    context.patterns = patterns;
    context
}

impl Lang {
    fn syntax(&self) -> SyntaxDefinition {
        let case = if self.any_case { "(?i)" } else { "" };
        let push = |name: &str| MatchOperation::Push(to(name));
        let mut contexts = Vec::new();
        let mut main = vec![rule(
            &format!(r"{}.*(?m:$)\n?", self.line_comment),
            "comment",
            MatchOperation::None,
        )];
        if let Some((open, close)) = self.block_comment {
            main.push(rule(open, "comment", push("comment")));
            contexts.push((
                "comment".to_owned(),
                context("comment", vec![rule(close, "comment", MatchOperation::Pop)]),
            ));
        }
        main.extend(
            self.more
                .iter()
                .map(|(regex, scope)| rule(&format!("{case}{regex}"), scope, MatchOperation::None)),
        );
        for (at, quote) in self.quotes.iter().enumerate() {
            let name = format!("string{at}");
            main.push(rule(quote.open, "string", push(&name)));
            let mut inside = vec![rule(quote.close, "string", MatchOperation::Pop)];
            if let Some((open, close)) = quote.code {
                let code = format!("code{at}");
                inside.push(rule(open, "punctuation.section.interpolation", push(&code)));
                let mut patterns = vec![
                    rule(close, "punctuation.section.interpolation", MatchOperation::Pop),
                    rule(r"\{", "", push("braces")),
                ];
                patterns.extend(to("main").into_iter().map(Pattern::Include));
                contexts.push((code, context("meta.interpolation", patterns)));
            }
            inside.push(rule(r"\\.", "string", MatchOperation::None));
            if !quote.lines {
                inside.push(rule(r"(?m:$)\n?", "", MatchOperation::Pop));
            }
            contexts.push((name, context("string", inside)));
        }
        let mut braces = vec![rule(r"\}", "", MatchOperation::Pop), rule(r"\{", "", push("braces"))];
        braces.extend(to("main").into_iter().map(Pattern::Include));
        contexts.push(("braces".to_owned(), context("", braces)));
        let number = r"(?<![\w$])(0[xX][\da-fA-F_]+|0[bB][01_]+|0[oO][0-7_]+|\d[\d_]*(\.\d[\d_]*)?([eE][+-]?\d+)?)\w*";
        main.push(rule(number, "constant.numeric", MatchOperation::None));
        for (list, scope) in [(self.constants, "constant.language"), (self.keywords, "keyword")] {
            main.extend(words(list, case).map(|regex| rule(&regex, scope, MatchOperation::None)));
        }
        main.push(rule(
            r"(?<![\w$])[A-Z]\w*[a-z]\w*",
            "support.type",
            MatchOperation::None,
        ));
        main.push(rule(
            r"(?<![\w$])[a-z_$][\w$]*(?=\()",
            "entity.name.function",
            MatchOperation::None,
        ));
        contexts.push(("main".to_owned(), context("", main)));
        // `ParseState` starts here, and nothing in the syntax may end it.
        let mut outer = context("", to("main").into_iter().map(Pattern::Include).collect());
        contexts.push(("__main".to_owned(), outer.clone()));
        outer.patterns = vec![rule("", "", push("__main"))];
        contexts.push(("__start".to_owned(), outer));
        SyntaxDefinition {
            name: self.files.to_owned(),
            file_extensions: self.files.split_whitespace().map(str::to_owned).collect(),
            scope: Scope::default(),
            first_line_match: None,
            hidden: false,
            variables: Default::default(),
            contexts: contexts.into_iter().collect(),
        }
    }
}

pub(super) fn set() -> SyntaxSet {
    let mut set = SyntaxSetBuilder::new();
    for lang in LANGS {
        set.add(lang.syntax());
    }
    set.build()
}
