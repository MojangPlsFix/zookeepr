//! A small JSON-with-comments reader that keeps byte spans, and the three edits the session hooks need on a
//! harness's settings file: insert a member or an array item, replace a value, remove a member or an item.
//! Everything outside the edited span stays byte for byte (comments, formatting, key order), so a user's
//! `settings.json` keeps its look (User decisions 2026-12-19). `//` and `/* */` comments and trailing commas are
//! accepted, as Claude Code itself accepts them.

use std::ops::Range;

/// A parsed value and where it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Object {
        span: Range<usize>,
        members: Vec<Member>,
    },
    Array {
        span: Range<usize>,
        items: Vec<Node>,
    },
    /// A string, with its decoded text.
    Str {
        span: Range<usize>,
        text: String,
    },
    /// A number, `true`, `false` or `null`.
    Other {
        span: Range<usize>,
    },
}

/// An object member: from its key's opening quote to its value's end.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub key: String,
    pub span: Range<usize>,
    pub value: Node,
}

impl Node {
    pub fn span(&self) -> Range<usize> {
        match self {
            Node::Object { span, .. } | Node::Array { span, .. } | Node::Str { span, .. } | Node::Other { span } => {
                span.clone()
            }
        }
    }

    /// The member `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Member> {
        match self {
            Node::Object { members, .. } => members.iter().find(|m| m.key == key),
            _ => None,
        }
    }

    /// The text of a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Node::Str { text, .. } => Some(text),
            _ => None,
        }
    }

    pub fn items(&self) -> &[Node] {
        match self {
            Node::Array { items, .. } => items,
            _ => &[],
        }
    }
}

/// Why a file was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// Skips whitespace and comments.
    fn skip(&mut self) -> Result<(), Malformed> {
        loop {
            let rest = &self.text[self.at..];
            let trimmed = rest.trim_start();
            self.at += rest.len() - trimmed.len();
            if trimmed.starts_with("//") {
                self.at += trimmed.find('\n').unwrap_or(trimmed.len());
            } else if let Some(comment) = trimmed.strip_prefix("/*") {
                self.at += comment.find("*/").ok_or(Malformed)? + 4;
            } else {
                return Ok(());
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Node, Malformed> {
        if depth > 64 {
            return Err(Malformed);
        }
        self.skip()?;
        let start = self.at;
        match self.peek().ok_or(Malformed)? {
            b'{' => {
                self.at += 1;
                let mut members = Vec::new();
                loop {
                    self.skip()?;
                    if self.peek() == Some(b'}') {
                        self.at += 1;
                        return Ok(Node::Object {
                            span: start..self.at,
                            members,
                        });
                    }
                    let key_start = self.at;
                    let Node::Str { text: key, .. } = self.value(depth + 1)? else {
                        return Err(Malformed);
                    };
                    self.skip()?;
                    if self.peek() != Some(b':') {
                        return Err(Malformed);
                    }
                    self.at += 1;
                    let value = self.value(depth + 1)?;
                    members.push(Member {
                        key,
                        span: key_start..value.span().end,
                        value,
                    });
                    self.separator(b'}')?;
                }
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.skip()?;
                    if self.peek() == Some(b']') {
                        self.at += 1;
                        return Ok(Node::Array {
                            span: start..self.at,
                            items,
                        });
                    }
                    items.push(self.value(depth + 1)?);
                    self.separator(b']')?;
                }
            }
            b'"' => {
                let bytes = self.text.as_bytes();
                let mut end = start + 1;
                loop {
                    match bytes.get(end).ok_or(Malformed)? {
                        b'\\' => end += 2,
                        b'"' => break,
                        _ => end += 1,
                    }
                }
                self.at = end + 1;
                let text = serde_json::from_str(&self.text[start..self.at]).map_err(|_| Malformed)?;
                Ok(Node::Str {
                    span: start..self.at,
                    text,
                })
            }
            _ => {
                let rest = &self.text[start..];
                let len = rest
                    .find(|c: char| c.is_whitespace() || matches!(c, ',' | '}' | ']' | '/'))
                    .unwrap_or(rest.len());
                serde_json::from_str::<serde_json::Value>(&rest[..len]).map_err(|_| Malformed)?;
                self.at += len;
                Ok(Node::Other { span: start..self.at })
            }
        }
    }

    /// After a member or item: a comma, or the container's `close` (left for the caller).
    fn separator(&mut self, close: u8) -> Result<(), Malformed> {
        self.skip()?;
        match self.peek() {
            Some(b',') => {
                self.at += 1;
                Ok(())
            }
            Some(c) if c == close => Ok(()),
            _ => Err(Malformed),
        }
    }
}

/// Parses `text` (one value, comments around it allowed).
pub fn parse(text: &str) -> Result<Node, Malformed> {
    let mut parser = Parser { text, at: 0 };
    let node = parser.value(0)?;
    parser.skip()?;
    if parser.at == text.len() {
        Ok(node)
    } else {
        Err(Malformed)
    }
}

/// The indentation of the line `at` is on.
pub fn indent_at(text: &str, at: usize) -> &str {
    let line = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let rest = &text[line..];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

/// `value` (compact JSON or already pretty text) re-indented so its lines after the first start with `indent`.
pub fn indented(value: &serde_json::Value, indent: &str) -> String {
    let pretty = serde_json::to_string_pretty(value).unwrap_or_default();
    pretty.replace('\n', &format!("\n{indent}"))
}

/// `text` with `value` added at the end of the container `node`, as member `key` of an object or as an item of an
/// array (`key` `None`), indented one level (two spaces) deeper than the line the container starts on, with the line
/// breaks of `text`. The comments inside an empty container stay, before the new entry, and one behind the last entry
/// stays on its line.
pub fn append(text: &str, node: &Node, key: Option<&str>, value: &serde_json::Value) -> String {
    let span = node.span();
    let indent = indent_at(text, span.start).to_owned();
    let mut entry = key
        .map(|key| format!("{}: ", serde_json::Value::from(key)))
        .unwrap_or_default();
    entry.push_str(&indented(value, &format!("{indent}  ")));
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let entry = entry.replace('\n', nl);
    let last = match node {
        Node::Object { members, .. } => members.last().map(|m| m.span.end),
        Node::Array { items, .. } => items.last().map(|i| i.span().end),
        _ => None,
    };
    match last {
        Some(end) => {
            let comma = comma_after(text, end);
            match line_comment_end(text, comma.map_or(end, |at| at + 1)) {
                Some(at) => {
                    let (before, behind) = if comma.is_some() { ("", ",") } else { (",", "") };
                    let (last, rest) = (&text[end..at], &text[at..]);
                    format!("{}{before}{last}{nl}{indent}  {entry}{behind}{rest}", &text[..end])
                }
                None => format!("{},{nl}{indent}  {entry}{}", &text[..end], &text[end..]),
            }
        }
        // An empty container keeps its comments; whitespace after them gives way to the entry's own line.
        None => format!(
            "{}{}{nl}{indent}  {entry}{nl}{indent}{}",
            &text[..=span.start],
            text[span.start + 1..span.end - 1].trim_end(),
            &text[span.end - 1..]
        ),
    }
}

/// The position of the comma after `at`, past whitespace and comments only.
fn comma_after(text: &str, at: usize) -> Option<usize> {
    let mut parser = Parser { text, at };
    parser.skip().ok()?;
    (parser.peek() == Some(b',')).then_some(parser.at)
}

/// The end of the comments between `at` and the end of its line; `None` when there is none or something else follows.
fn line_comment_end(text: &str, at: usize) -> Option<usize> {
    let line = text[at..].lines().next()?;
    let mut rest = line.trim_start_matches([' ', '\t']);
    if !rest.starts_with('/') {
        return None;
    }
    while let Some(block) = rest.strip_prefix("/*") {
        rest = block.split_once("*/")?.1.trim_start_matches([' ', '\t']);
    }
    (rest.is_empty() || rest.starts_with("//")).then_some(at + line.len())
}

/// The spans of a container's members or items; none for a scalar.
fn entries(node: &Node) -> Vec<Range<usize>> {
    match node {
        Node::Object { members, .. } => members.iter().map(|m| m.span.clone()).collect(),
        Node::Array { items, .. } => items.iter().map(Node::span).collect(),
        _ => Vec::new(),
    }
}

/// The bytes to cut for an entry spanning `start..end` (its comma included): its whole line when nothing else is on
/// it, else the entry and the blanks after it.
fn entry_cut(text: &str, start: usize, end: usize) -> Range<usize> {
    let after = end + text[end..].len() - text[end..].trim_start_matches([' ', '\t']).len();
    let line = text[..start].trim_end_matches([' ', '\t']).len();
    let break_len = [("\r\n", 2), ("\n", 1)]
        .into_iter()
        .find(|(nl, _)| text[after..].starts_with(nl))
        .map(|(_, len)| len);
    match break_len {
        Some(len) if text[..line].ends_with('\n') => line..after + len,
        _ => start..after,
    }
}

/// `text` with the bytes in `span` replaced by `with`.
pub fn replace(text: &str, span: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &text[..span.start], &text[span.end..])
}

/// `text` without entry `index` of the container `node` (a member or an item) and the comma that separated it. The
/// comments around it stay; a container left with nothing but whitespace becomes `{}` or `[]`.
pub fn remove(text: &str, node: &Node, index: usize) -> String {
    let spans = entries(node);
    let Some(span) = spans.get(index) else {
        return text.to_owned();
    };
    let outer = node.span();
    let prev = index.checked_sub(1).and_then(|p| spans.get(p));
    let own = comma_after(text, span.end);
    let blank = |range: Range<usize>| text[range].trim().is_empty();
    // On a line of its own and closed there with its comma (`1,\n  2,]`): the line break before it goes too.
    if let (Some(comma), Some(prev)) = (own, prev)
        && let Some(before) = comma_after(text, prev.end)
        && let (gap, tail) = (&text[before + 1..span.start], &text[comma + 1..outer.end - 1])
        && (gap.trim().is_empty() && gap.contains('\n'))
        && blank(span.end..comma)
        && (tail.trim().is_empty() && !tail.contains('\n'))
    {
        return replace(text, before + 1..comma + 1, "");
    }
    if spans.len() == 1 {
        let rest = own.map_or(span.end, |comma| comma + 1);
        if blank(outer.start + 1..span.start) && blank(rest..outer.end - 1) {
            return replace(text, outer.start + 1..outer.end - 1, "");
        }
    }
    // The entry's own comma (the next one, or a trailing one) goes with it, else the one after the previous entry;
    // the cuts (a comma before the entry, the entry, a comma after it) go from the last, so none moves another.
    let (before, entry, after) = match (own, prev) {
        (Some(comma), _) if blank(span.end..comma) => (None, entry_cut(text, span.start, comma + 1), None),
        (Some(comma), _) => (None, entry_cut(text, span.start, span.end), Some(comma..comma + 1)),
        (None, Some(prev)) => match comma_after(text, prev.end) {
            Some(comma) if blank(comma + 1..span.start) => (None, comma..span.end, None),
            comma => (comma.map(|c| c..c + 1), entry_cut(text, span.start, span.end), None),
        },
        (None, None) => (None, entry_cut(text, span.start, span.end), None),
    };
    [after, Some(entry), before]
        .into_iter()
        .flatten()
        .fold(text.to_owned(), |text, cut| replace(&text, cut, ""))
}

/// Whether the container `node` holds nothing but entry `index`: no other entry and no comment.
pub fn holds_only(text: &str, node: &Node, index: usize) -> bool {
    let spans = entries(node);
    let (Some(span), 1) = (spans.get(index), spans.len()) else {
        return false;
    };
    let outer = node.span();
    let bare = |range: Range<usize>| text[range].chars().all(|c| c.is_whitespace() || c == ',');
    bare(outer.start + 1..span.start) && bare(span.end..outer.end - 1)
}

#[cfg(test)]
#[path = "jsonc_tests.rs"]
mod tests;
