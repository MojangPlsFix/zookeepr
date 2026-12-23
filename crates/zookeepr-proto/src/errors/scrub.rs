//! Takes out of a text what does not belong into a kept error or a bug report: file and project names, quoted values,
//! addresses, tokens and the user's name. It keeps too little rather than too much: what it does not know as harmless
//! goes.

use std::path::Path;

/// Stands for a value that was left out.
const GONE: &str = "…";
const TOKEN: &str = "<token>";
const USER: &str = "<user>";

/// Quote marks, opening and closing.
const QUOTES: [(char, char); 5] = [('"', '"'), ('`', '`'), ('\'', '\''), ('“', '”'), ('‘', '’')];

/// Words whose value, after `=` or `:`, is a secret.
const SECRETS: [&str; 9] = [
    "token",
    "secret",
    "password",
    "passwd",
    "passphrase",
    "credential",
    "authorization",
    "cookie",
    "key",
];

/// How well-known tokens start.
const TOKEN_STARTS: [&str; 12] = [
    "sk-",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xox",
    "AKIA",
    "AIza",
    "eyJ",
];
/// The shortest text after which a [`TOKEN_STARTS`] is one.
const TOKEN_MIN: usize = 8;
/// A run of letters and digits this long is a token, whatever it starts with.
const RUN_MIN: usize = 20;

/// A user name that names nobody.
const NOBODY: [&str; 6] = ["root", "user", "admin", "administrator", "home", "runner"];

/// What this machine's texts are cleaned of.
#[derive(Clone, Debug, Default)]
pub struct Scrub {
    /// zookeepr's own folders with the name shown for each, the longest path first.
    own: Vec<(String, &'static str)>,
    home: Option<String>,
    /// The user's name, whole and in its parts.
    user: Vec<String>,
}

impl Scrub {
    /// For a user with the folder `home`, whose zookeepr keeps its files in `own` (each with the name it is shown as,
    /// `state` as `<state>`).
    pub fn new(home: Option<&Path>, own: &[(&Path, &'static str)]) -> Scrub {
        let text = |path: &Path| {
            let path = path.to_string_lossy().trim_end_matches(['/', '\\']).to_owned();
            // A root is no folder of anybody's.
            (path.len() > 2).then_some(path)
        };
        let mut own: Vec<_> = own
            .iter()
            .filter_map(|&(path, name)| text(path).map(|path| (path, name)))
            .collect();
        own.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
        let home = home.and_then(text);
        let name = home.as_deref().and_then(|home| home.rsplit(['/', '\\']).next());
        let mut user: Vec<String> = Vec::new();
        if let Some(name) = name {
            for part in std::iter::once(name).chain(name.split([' ', '.', '-', '_'])) {
                let part = part.to_ascii_lowercase();
                if part.chars().count() > 2 && !NOBODY.contains(&part.as_str()) && !user.contains(&part) {
                    user.push(part);
                }
            }
        }
        Scrub { own, home, user }
    }

    /// `text` as one line, cleaned.
    pub fn text(&self, text: &str) -> String {
        let line: String = text
            .trim()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let line = without_quoted(line);
        self.without_user(&self.words(&line))
    }

    /// A line of a log, cleaned; the text of its `detail` field, which others wrote, is left out whole.
    pub fn log_line(&self, line: &str) -> String {
        const DETAIL: &str = " detail=";
        match line.find(DETAIL) {
            Some(at) => format!("{}{DETAIL}{GONE}", self.text(&line[..at])),
            None => self.text(line),
        }
    }

    fn words(&self, line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        let mut rest = line;
        // Whether a path may start here: at a word's start or after a mark like `=`.
        let mut fresh = true;
        while let Some(c) = rest.chars().next() {
            if fresh && let Some((shown, left)) = self.path(rest) {
                out.push_str(&shown);
                (rest, fresh) = (left, false);
                continue;
            }
            if c.is_whitespace() || is_mark(c) {
                out.push(c);
                (rest, fresh) = (&rest[c.len_utf8()..], true);
                continue;
            }
            let chunk = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
            if let Some((shown, left)) = secret(chunk, &rest[chunk.len()..]) {
                out.push_str(&shown);
                (rest, fresh) = (left, false);
                continue;
            }
            let end = word_end(chunk);
            out.push_str(&word(&chunk[..end]));
            (rest, fresh) = (&rest[end..], true);
        }
        out
    }

    /// The path `text` starts with as it is shown, and what follows it.
    fn path<'a>(&self, text: &'a str) -> Option<(String, &'a str)> {
        if !starts_path(text) {
            return None;
        }
        for (dir, name) in &self.own {
            let Some(tail) = under(text, dir) else { continue };
            // Our own names hold no spaces.
            let own = |c: char| c.is_ascii_alphanumeric() || "/\\._-+".contains(c);
            let (file, left) = tail.split_at(tail.find(|c| !own(c)).unwrap_or(tail.len()));
            let file = file.replace('\\', "/");
            // Copies of the user's files keep their names.
            return Some(if file.starts_with("/files/") {
                (format!("<{name}>/files/{GONE}"), after_path(left))
            } else {
                (format!("<{name}>{file}"), left)
            });
        }
        if let Some(tail) = self.home.as_deref().and_then(|home| under(text, home)) {
            return Some(if tail.starts_with(['/', '\\']) {
                (format!("~/{GONE}"), after_path(tail))
            } else {
                ("~".to_owned(), tail)
            });
        }
        let shown = if text.starts_with('~') { "~/…" } else { "<path>" };
        Some((shown.to_owned(), after_path(text)))
    }

    fn without_user(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for name in &self.user {
            let mut from = 0;
            while let Some(at) = text[from..].to_ascii_lowercase().find(name.as_str()).map(|i| i + from) {
                let end = at + name.len();
                let joined = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                if joined(text[..at].chars().next_back()) || joined(text[end..].chars().next()) {
                    from = end;
                    continue;
                }
                text.replace_range(at..end, USER);
                from = at + USER.len();
            }
        }
        text
    }
}

/// `line` with everything from a first quote mark to its last closing one left out. The longest reach, because what is
/// quoted may hold the mark itself; an unclosed one takes the rest.
fn without_quoted(mut line: String) -> String {
    for (open, close) in QUOTES {
        let Some(from) = line.char_indices().find_map(|(i, c)| {
            // An apostrophe inside a word opens nothing.
            let inside = line[..i].chars().next_back().is_some_and(char::is_alphanumeric);
            (c == open && !(open == '\'' && inside)).then_some(i)
        }) else {
            continue;
        };
        let to = line
            .rfind(close)
            .filter(|&to| to > from)
            .map_or(line.len(), |to| to + close.len_utf8());
        line.replace_range(from..to, GONE);
    }
    line
}

/// A mark between words that a path may follow.
fn is_mark(c: char) -> bool {
    "=([{<>)]},;|".contains(c)
}

fn starts_path(text: &str) -> bool {
    let mut chars = text.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some('/'), Some(next), _) => !next.is_whitespace(),
        (Some('~'), Some('/' | '\\'), _) | (Some('\\'), Some('\\'), Some(_)) => true,
        (Some(drive), Some(':'), Some('/' | '\\')) => drive.is_ascii_alphabetic(),
        _ => false,
    }
}

/// What follows the folder `dir` in `text`, when `text` starts with it: either slash, any ASCII case.
fn under<'a>(text: &'a str, dir: &str) -> Option<&'a str> {
    let same = |a: u8, b: u8| a.eq_ignore_ascii_case(&b) || (matches!(a, b'/' | b'\\') && matches!(b, b'/' | b'\\'));
    let start = text.as_bytes().get(..dir.len())?;
    if !start.iter().zip(dir.as_bytes()).all(|(&a, &b)| same(a, b)) {
        return None;
    }
    let tail = &text[dir.len()..];
    let longer = |c: char| c.is_alphanumeric() || "._-".contains(c);
    (!tail.starts_with(longer)).then_some(tail)
}

/// Where the text goes on after a path that may hold spaces: at its error (`: `), a parenthesis, a value already left
/// out or the log's next field.
fn after_path(text: &str) -> &str {
    let end = text
        .char_indices()
        .find(|&(i, c)| {
            let rest = &text[i..];
            match c {
                ':' => rest[1..].is_empty() || rest[1..].starts_with(' '),
                '…' => true,
                ' ' => rest[1..].starts_with('(') || starts_field(&rest[1..]),
                _ => false,
            }
        })
        .map_or(text.len(), |(i, _)| i);
    &text[end..]
}

/// Whether `text` starts with `name=`.
fn starts_field(text: &str) -> bool {
    let name = text.trim_start_matches(|c: char| c.is_ascii_lowercase() || c == '_');
    name.len() < text.len() && name.starts_with('=')
}

/// Where the first word of `chunk` ends: at a mark, or behind a colon a path follows.
fn word_end(chunk: &str) -> usize {
    chunk
        .char_indices()
        .find_map(|(i, c)| match c {
            c if is_mark(c) => Some(i),
            ':' if starts_path(&chunk[i + 1..]) => Some(i + 1),
            _ => None,
        })
        .unwrap_or(chunk.len())
}

/// An address, or a secret with the word that names it, at the start of a text: `chunk`, up to the next space, and
/// what is `after`. The shown form and what follows it.
fn secret<'a>(chunk: &str, after: &'a str) -> Option<(String, &'a str)> {
    let next = |text: &'a str| {
        let text = text.trim_start();
        &text[text.find(char::is_whitespace).unwrap_or(text.len())..]
    };
    let lower = chunk.to_ascii_lowercase();
    if matches!(lower.as_str(), "bearer" | "basic") {
        return Some((format!("{chunk} {TOKEN}"), next(after)));
    }
    // Where the value of the first secret begins, so that none is in what is shown before it.
    let value = SECRETS.iter().filter_map(|name| {
        let at = lower.find(name)? + name.len();
        // `tokens:` and `api_key_id=` name one too; `crate::token::f` does not.
        let value = at + chunk[at..].find(['=', ':'])? + 1;
        (!chunk[value..].starts_with(':')).then_some(value)
    });
    if let Some(at) = value.min() {
        let (named, value) = chunk.split_at(at);
        let shown = format!("{} {TOKEN}", address(named).map_or_else(|| word(named), str::to_owned));
        if !value.is_empty() {
            return Some((shown, after));
        }
        let word = after.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        let left = next(after);
        return Some((
            shown,
            if matches!(word.as_str(), "bearer" | "basic") {
                next(left)
            } else {
                left
            },
        ));
    }
    address(chunk).map(|shown| (shown.to_owned(), after))
}

/// What stands for `chunk` when it holds an address, which may name an account and its password.
fn address(chunk: &str) -> Option<&'static str> {
    if chunk.contains("://") {
        return Some("<url>");
    }
    let (user, host) = chunk.split_once('@')?;
    (!user.is_empty() && !host.is_empty()).then_some("<address>")
}

/// One word as it is shown.
fn word(word: &str) -> String {
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let ours = ["crates/", "library/"].iter().any(|start| word.starts_with(start));
    let named = word.contains(char::is_alphanumeric) && word.contains(['/', '\\']);
    if named && !ours && !word.starts_with("I/O") {
        return GONE.to_owned();
    }
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while let Some(c) = rest.chars().next() {
        let run = &rest[..rest.find(|c| !name(c)).unwrap_or(rest.len())];
        if run.is_empty() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        out.push_str(shown_run(run).unwrap_or(run));
        rest = &rest[run.len()..];
    }
    out
}

/// What stands for a run of letters, digits, `_` and `-` that is a token or one of zookeepr's ids.
fn shown_run(run: &str) -> Option<&'static str> {
    let hex = |text: &str| text.len() > 3 && text.bytes().all(|b| b.is_ascii_hexdigit());
    // Ids differ each time: without them equal errors are equal.
    for (start, shown) in [
        ("t_", "t_…"),
        ("w_", "w_…"),
        ("p_", "p_…"),
        ("g_", "g_…"),
        ("op_", "op_…"),
    ] {
        if run.strip_prefix(start).is_some_and(hex) {
            return Some(shown);
        }
    }
    let known = run.len() >= TOKEN_MIN && TOKEN_STARTS.iter().any(|start| run.starts_with(start));
    let mixed = run.bytes().any(|b| b.is_ascii_digit()) && run.bytes().any(|b| b.is_ascii_alphabetic());
    (known || (run.len() >= RUN_MIN && mixed)).then_some(TOKEN)
}
