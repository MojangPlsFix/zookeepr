//! Web addresses that stand in a text without being made a link: GitHub makes them one.

use std::ops::Range;

/// The addresses in `text`, first to last.
pub(super) fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("://").map(|at| from + at) {
        from = at + 3;
        let scheme = ["https", "http"]
            .into_iter()
            .find(|scheme| ends_with(&text[..at], scheme));
        let Some(start) = scheme.map(|scheme| at - scheme.len()) else {
            continue;
        };
        if text[..start].chars().next_back().is_some_and(char::is_alphanumeric) {
            continue;
        }
        let len = text[from..].find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'));
        let end = from + kept(&text[from..len.map_or(text.len(), |len| from + len)]);
        if end > from {
            found.push(start..end);
            from = end;
        }
    }
    found
}

fn ends_with(text: &str, scheme: &str) -> bool {
    let tail = text.len().checked_sub(scheme.len()).and_then(|at| text.get(at..));
    tail.is_some_and(|tail| tail.eq_ignore_ascii_case(scheme))
}

/// How much of `address` is it: not the signs that end a sentence or close what it stands in.
fn kept(address: &str) -> usize {
    let mut open = 0i32;
    for c in address.chars() {
        open += i32::from(c == '(') - i32::from(c == ')');
    }
    let mut end = address.len();
    for (at, c) in address.char_indices().rev() {
        let closes = match c {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~' | ']' | '|' => true,
            ')' if open < 0 => {
                open += 1;
                true
            }
            _ => false,
        };
        if !closes {
            break;
        }
        end = at;
    }
    end
}

/// Whether `address` leads to the web.
pub(super) fn is_web(address: &str) -> bool {
    address.starts_with("//") || scheme(address).is_some_and(|name| matches!(name.as_str(), "http" | "https"))
}

/// The scheme of `address`, lowercase; `None` for a path. One letter is the drive of a path.
pub(super) fn scheme(address: &str) -> Option<String> {
    let (name, _) = address.split_once(':')?;
    let legal = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
    (name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(legal)).then(|| name.to_ascii_lowercase())
}
