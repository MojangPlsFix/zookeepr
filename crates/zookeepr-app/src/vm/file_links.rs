//! File names in the terminal (AC-TERM-33, AC-TERM-37): which text around the pointer may be the path of a file, and the line
//! named with it. Whether there is such a file only the core can say, where the files are; so this gives it the texts that
//! come into question, the most likely first.

use std::ops::Range;

use zookeepr_vt::link::{Line, LineCell};

use crate::vm::links;

/// A text that may name a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub line: Option<u32>,
    /// Its cells in the line, with those that name the line.
    pub cells: Range<usize>,
}

/// The longest path asked about, in bytes.
const NAME_MAX: usize = 1024;

/// What Python puts between a quoted path and the number of the line.
const PYTHON: &str = ", line ";

/// Whether a cell can be in the middle of a path that stands in running text.
fn in_path(cell: &LineCell) -> bool {
    let mut chars = cell.text.chars();
    let first = chars.next();
    first.is_some_and(|c| c.is_alphanumeric() || "/\\._-~+@#%=,[](){}!&^:$*".contains(c))
        && chars.all(|c| !c.is_whitespace() && !c.is_control())
}

fn quote(cell: &LineCell) -> bool {
    matches!(cell.text.as_str(), "\"" | "'" | "`")
}

fn text(cells: &[LineCell]) -> String {
    cells
        .iter()
        .map(|c| if c.text.is_empty() { " " } else { &c.text })
        .collect()
}

/// The number at the start of `cells`, and how many cells it has.
fn number(cells: &[LineCell]) -> Option<(u32, usize)> {
    let digits = cells
        .iter()
        .take_while(|c| matches!(c.text.as_bytes(), [b'0'..=b'9']))
        .count();
    let number = text(&cells[..digits]).parse().ok()?;
    (number > 0).then_some((number, digits))
}

/// The line that `:12`, `:12:5`, `(12)`, `(12,5)` or `#L12` at the start of `cells` names, and how many cells say so.
fn position(cells: &[LineCell]) -> Option<(u32, usize)> {
    let mark = |i: usize| cells.get(i).map(|c| c.text.as_str());
    let (open, close) = match (mark(0)?, mark(1)?) {
        (":", _) => (1, None),
        ("(", _) => (1, Some(")")),
        ("#", "L") => (2, None),
        _ => return None,
    };
    let (line, digits) = number(&cells[open..])?;
    let mut len = open + digits;
    let between = if close.is_some() { "," } else { ":" };
    if open == 1
        && mark(len) == Some(between)
        && let Some((_, digits)) = number(&cells[len + 1..])
    {
        len += 1 + digits;
    }
    match close {
        None => Some((line, len)),
        Some(close) => (mark(len) == Some(close)).then_some((line, len + 1)),
    }
}

/// The path in the text around the pointer, without what quotes, separates or ends it, and the line behind it.
fn plain(line: &Line) -> Option<Named> {
    let cells = &line.cells;
    let part = |i: &usize| cells.get(*i).is_some_and(in_path);
    if !part(&line.at) {
        return None;
    }
    let from = (0..line.at).rev().take_while(part).last().unwrap_or(line.at);
    let to = (line.at..).find(|i| !part(i)).unwrap_or(line.at);
    let mark = |i: usize| cells[i].text.as_str();
    // The parts between colons; that of a drive is none.
    let drive = |i: usize, start: usize| i == start + 1 && i + 1 < to && matches!(mark(i + 1), "\\" | "/");
    let mut start = from;
    while start < to {
        let end = (start..to).find(|i| mark(*i) == ":" && !drive(*i, start)).unwrap_or(to);
        let named = part_of(cells, start, end, to);
        if let Some(named) = named.filter(|named| named.cells.contains(&line.at)) {
            return Some(named);
        }
        if line.at < end {
            return None;
        }
        start = end + 1;
    }
    None
}

/// The path in cells `start..end`; the line may be named by them or by those up to `to`.
fn part_of(cells: &[LineCell], mut start: usize, end: usize, to: usize) -> Option<Named> {
    let mark = |i: usize| cells[i].text.as_str();
    while start < end && matches!(mark(start), "(" | "[" | "{" | "*" | "," | "=" | "!") {
        start += 1;
    }
    // `--config=src/a.toml`
    let slash = |i: &usize| matches!(mark(*i), "/" | "\\");
    let first = (start..end).find(slash).unwrap_or(end);
    if let Some(assigned) = (start..first).rfind(|i| mark(*i) == "=") {
        start = assigned + 1;
    }
    let inside = (start + 1..end).find_map(|i| position(&cells[i..end]).map(|(line, len)| (i, line, len)));
    let (stop, line, reach) = match inside.filter(|(i, ..)| mark(*i) != ":") {
        // Only what ends the path is a position.
        Some((i, line, len)) if i + links::trimmed(&cells[i..end]).max(len) == i + len => (i, Some(line), i + len),
        _ => {
            let stop = start + links::trimmed(&cells[start..end]);
            match position(&cells[end..to]).filter(|_| stop == end) {
                Some((line, len)) => (stop, Some(line), end + len),
                None => (stop, None, stop),
            }
        }
    };
    (start < stop).then(|| Named {
        name: text(&cells[start..stop]),
        line,
        cells: start..reach,
    })
}

/// The text between the quotes around the pointer, which may have spaces.
fn quoted(line: &Line) -> Option<Named> {
    let cells = &line.cells;
    let open = (0..line.at).rev().find(|i| quote(&cells[*i]))?;
    let mark = &cells[open].text;
    let close = (line.at..cells.len()).find(|i| cells[*i].text == *mark)?;
    // An odd number of them before: the pointer is inside, not between two quoted texts.
    let before = cells[..=open].iter().filter(|c| c.text == *mark).count();
    if before % 2 == 0 || close == open + 1 {
        return None;
    }
    let rest = &cells[close + 1..];
    let python = text(&rest[..rest.len().min(PYTHON.len())]) == PYTHON;
    let after = python.then(|| number(&rest[PYTHON.len()..])).flatten();
    Some(Named {
        name: text(&cells[open + 1..close]),
        line: after.map(|(line, _)| line),
        cells: open + 1..close,
    })
}

/// What around the pointer may name a file, the most likely first. Empty where nothing can.
pub fn names(line: &Line) -> Vec<Named> {
    let mut all: Vec<Named> = Vec::new();
    let plain = plain(line);
    for named in quoted(line).into_iter().chain(plain) {
        // git's two sides of a file, and the sign agents and people name one with.
        let cut = (["a/", "b/", "@"].iter()).find_map(|head| named.name.strip_prefix(head));
        let without = cut.filter(|name| !name.is_empty()).map(|name| Named {
            name: name.to_owned(),
            cells: named.cells.start + (named.name.chars().count() - name.chars().count())..named.cells.end,
            ..named.clone()
        });
        all.push(named);
        all.extend(without.filter(|named| named.cells.contains(&line.at)));
    }
    let sensible = |name: &str| name.len() <= NAME_MAX && name.chars().any(char::is_alphanumeric);
    all.retain(|named| sensible(&named.name) && !named.name.chars().any(char::is_control));
    all.dedup_by(|a, b| a.name == b.name);
    all
}

/// The cells a double click selects as one path: the text around the pointer, where it has a folder in it.
pub fn path(line: &Line) -> Option<Range<usize>> {
    let named = plain(line).filter(|named| named.name.contains(['/', '\\']))?;
    let cells = named.name.chars().count();
    let path = named.cells.start..(named.cells.start + cells).min(named.cells.end);
    path.contains(&line.at).then_some(path)
}

/// The path and the line in a file's address (`file://host/src/a%20b.rs#L12`), which a program set with OSC 8.
pub fn of_address(url: &str) -> Option<(String, Option<u32>)> {
    let rest = url.get(..7).filter(|scheme| scheme.eq_ignore_ascii_case("file://"));
    let rest = &url[rest?.len()..];
    let path = &rest[rest.find('/')?..];
    let (path, line) = match path.split_once('#') {
        Some((path, mark)) => (path, mark.trim_start_matches('L').parse().ok()),
        None => (path, None),
    };
    let mut bytes = Vec::with_capacity(path.len());
    let mut left = path.as_bytes();
    while let [first, rest @ ..] = left {
        let code = (*first == b'%')
            .then(|| rest.get(..2).and_then(|hex| std::str::from_utf8(hex).ok()))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(code.unwrap_or(*first));
        left = if code.is_some() { &rest[2..] } else { rest };
    }
    let path = String::from_utf8(bytes)
        .ok()
        .filter(|path| !path.contains(char::is_control))?;
    // `/C:/src`
    let drive = path.as_bytes().get(2) == Some(&b':');
    Some((if drive { path[1..].to_owned() } else { path }, line))
}

#[cfg(test)]
mod tests {
    use zookeepr_vt::CellWidth;

    use super::*;

    /// `text` with the pointer on the character behind `|`.
    fn line(text: &str) -> Line {
        let at = text.chars().position(|c| c == '|').expect("a pointer");
        let cell = |(x, c): (usize, char)| LineCell {
            x: x as u16,
            y: 0,
            width: CellWidth::Narrow,
            text: if c == ' ' && x % 2 == 0 {
                String::new()
            } else {
                c.to_string()
            },
        };
        let cells = text.chars().filter(|c| *c != '|').enumerate().map(cell).collect();
        Line { cells, at }
    }

    /// The names with their lines, and the text of the first one's cells.
    fn found(text: &str) -> (Vec<(String, Option<u32>)>, String) {
        let line = line(text);
        let names = names(&line);
        let reach = names.first().map(|n| super::text(&line.cells[n.cells.clone()]));
        (
            names.into_iter().map(|n| (n.name, n.line)).collect(),
            reach.unwrap_or_default(),
        )
    }

    #[test]
    fn a_path_ends_where_the_text_goes_on_and_names_its_line() {
        for (text, name, line, reach) in [
            ("error at src/ma|in.rs:12", "src/main.rs", Some(12), "src/main.rs:12"),
            ("  --> src/main.rs:12:|5", "src/main.rs", Some(12), "src/main.rs:12:5"),
            ("src/main.rs:12:l|et x", "let", None, "let"),
            ("s|rc/main.rs:12:let x", "src/main.rs", Some(12), "src/main.rs:12"),
            ("src/main.rs:fn |main()", "main()", None, "main()"),
            ("(src/a.t|s).", "src/a.ts", None, "src/a.ts"),
            ("at run (src/a.t|s:3:1)", "src/a.ts", Some(3), "src/a.ts:3:1"),
            ("src/a.ts(12|,5): error TS1", "src/a.ts", Some(12), "src/a.ts(12,5)"),
            ("src/a.ts#L|7", "src/a.ts", Some(7), "src/a.ts#L7"),
            (
                "app/[i|d]/(shop)/page.tsx, then",
                "app/[id]/(shop)/page.tsx",
                None,
                "app/[id]/(shop)/page.tsx",
            ),
            ("--config=conf/a|.toml", "conf/a.toml", None, "conf/a.toml"),
            (
                "C:\\dev\\sh|op\\a.rs:4",
                "C:\\dev\\shop\\a.rs",
                Some(4),
                "C:\\dev\\shop\\a.rs:4",
            ),
            ("LICEN|SE  Makefile", "LICENSE", None, "LICENSE"),
            ("**src/|a.md**", "src/a.md", None, "src/a.md"),
            ("│ src/|a.md │", "src/a.md", None, "src/a.md"),
            ("src/a.rs:|0", "0", None, "0"),
            ("größe/ä|.txt", "größe/ä.txt", None, "größe/ä.txt"),
        ] {
            let (names, cells) = found(text);
            assert_eq!(names.first(), Some(&(name.to_owned(), line)), "{text}");
            assert_eq!(cells, reach, "{text}");
        }
        for none in ["a | b", "x |…", "|│", "a |=> b", "|--", "\"|\""] {
            assert_eq!(found(none).0, [], "{none:?}");
        }
    }

    #[test]
    fn quotes_hold_spaces_and_python_names_the_line_behind_them() {
        let (names, reach) = found("  File \"src/my |file.py\", line 12, in run");
        assert_eq!(names[0], ("src/my file.py".to_owned(), Some(12)));
        assert_eq!(names[1], ("file.py".to_owned(), None));
        assert_eq!(reach, "src/my file.py");
        // Between two quoted texts.
        assert_eq!(found("'a b' c|d 'e f'").0, [("cd".to_owned(), None)]);
    }

    #[test]
    fn a_side_of_git_and_a_mention_are_tried_without_their_sign() {
        let only = |text| found(text).0.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(only("+++ b/src/|a.rs"), ["b/src/a.rs", "src/a.rs"]);
        assert_eq!(only("look at @src/|a.rs"), ["@src/a.rs", "src/a.rs"]);
        assert_eq!(only("|@a.rs"), ["@a.rs"], "the pointer is on the sign");
        let long = format!("|{}", "a".repeat(NAME_MAX + 1));
        assert!(names(&line(&long)).is_empty());
    }

    #[test]
    fn a_double_click_takes_a_path_but_no_line_and_no_plain_word() {
        let taken = |text: &str| {
            let line = line(text);
            path(&line).map(|cells| super::text(&line.cells[cells]))
        };
        assert_eq!(taken("at src/app/ma|in.rs:12").as_deref(), Some("src/app/main.rs"));
        assert_eq!(taken("\"C:\\a\\|b\"").as_deref(), Some("C:\\a\\b"));
        assert_eq!(taken("~/sh|op/ $").as_deref(), Some("~/shop/"));
        assert_eq!(taken("src/main.rs:1|2"), None);
        assert_eq!(taken("ma|in.rs"), None);
    }

    #[test]
    fn a_file_address_gives_its_path() {
        for (url, path, line) in [
            ("file://box/srv/a%20b.rs", "/srv/a b.rs", None),
            ("FILE:///srv/a.rs#L12", "/srv/a.rs", Some(12)),
            ("file:///C:/dev/a.rs", "C:/dev/a.rs", None),
            ("file:///a%2", "/a%2", None),
        ] {
            assert_eq!(of_address(url), Some((path.to_owned(), line)), "{url}");
        }
        for none in ["https://a.example/x", "file://", "file:///a%00b", "file:///%ff", "f"] {
            assert_eq!(of_address(none), None, "{none}");
        }
    }
}
