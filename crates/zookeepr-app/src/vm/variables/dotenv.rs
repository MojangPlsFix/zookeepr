//! The lines of a `.env` file, as its usual readers take them: `NAME=value`, `export` before it, quotes, comments. Nothing in a
//! value is replaced: `$OTHER` stays as it is written.

use zookeepr_proto::variables::{bad_value, refused};

/// What a text holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Read {
    /// Each name once, with its last value and the line of that, in the order they came.
    pub set: Vec<(usize, String, String)>,
    /// The numbers of the lines that were left out, from 1.
    pub left: Vec<usize>,
    /// Those of `NAME=#text`: some readers take it as the value, others as a comment behind none.
    pub bare: Vec<usize>,
}

/// Whether `text` begins with a byte order mark is nobody's business: it is left away.
pub fn read(text: &str) -> Read {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut read = Read::default();
    let (mut rest, mut line) = (text, 1);
    while !rest.is_empty() {
        let (first, behind) = rest.split_once('\n').unwrap_or((rest, ""));
        let bare = first.trim();
        if bare.is_empty() || bare.starts_with('#') {
            (rest, line) = (behind, line + 1);
            continue;
        }
        match entry(rest) {
            Some((name, value, after)) if refused(name).is_none() && bad_value(&value).is_none() => {
                match read.set.iter_mut().find(|(_, known, _)| known == name) {
                    Some(known) => (known.0, known.2) = (line, value),
                    None => read.set.push((line, name.to_owned(), value)),
                }
                line += rest[..rest.len() - after.len()].matches('\n').count();
                rest = after;
            }
            None if is_bare(first) => {
                read.bare.push(line);
                (rest, line) = (behind, line + 1);
            }
            _ => {
                read.left.push(line);
                (rest, line) = (behind, line + 1);
            }
        }
    }
    read
}

/// Whether the value of `line` begins with a `#` and a text right behind it.
fn is_bare(line: &str) -> bool {
    let hash = line.split_once('=').and_then(|(_, value)| value.strip_prefix('#'));
    hash.is_some_and(|text| text.starts_with(|c: char| !c.is_whitespace()))
}

/// The name and value `text` begins with, and what follows their line.
fn entry(text: &str) -> Option<(&str, String, &str)> {
    let (first, behind) = text.split_once('\n').unwrap_or((text, ""));
    if is_bare(first) {
        return None;
    }
    let (name, value) = first.split_once('=')?;
    let name = name.trim();
    let name = match name.strip_prefix("export") {
        Some(rest) if rest.starts_with([' ', '\t']) => rest.trim_start(),
        _ => name,
    };
    let value = value.trim_start_matches([' ', '\t']);
    let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else {
        return Some((name, unquoted(value).to_owned(), behind));
    };
    // A quoted one may go on over several lines.
    let start = first.len() - value.len() + 1;
    let (value, end) = quoted(&text[start..], quote)?;
    let (tail, behind) = text[start + end..]
        .split_once('\n')
        .unwrap_or((&text[start + end..], ""));
    let tail = tail.trim();
    (tail.is_empty() || tail.starts_with('#')).then_some((name, value, behind))
}

/// Without the comment behind it, which a space parts from the value.
fn unquoted(value: &str) -> &str {
    let comment = value.char_indices().find(|(at, c)| {
        let before = value[..*at].chars().next_back();
        *c == '#' && before.is_none_or(char::is_whitespace)
    });
    value[..comment.map_or(value.len(), |(at, _)| at)].trim_end()
}

/// The text up to the closing `quote`, and where it goes on behind that. Only double quotes know `\n` and its kin.
fn quoted(text: &str, quote: char) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            c if c == quote => return Some((value, at + c.len_utf8())),
            '\\' if quote == '"' => match chars.next()?.1 {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                c @ ('"' | '\\' | '$') => value.push(c),
                c => value.extend(['\\', c]),
            },
            '\r' if text[at..].starts_with("\r\n") => {}
            c => value.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str) -> Vec<(String, String)> {
        let read = read(text);
        assert_eq!((&read.left[..], &read.bare[..]), (&[][..], &[][..]), "{text}");
        read.set.into_iter().map(|(_, name, value)| (name, value)).collect()
    }

    #[test]
    fn a_line_is_read_as_dotenv_readers_do() {
        for (line, name, value) in [
            ("A=1", "A", "1"),
            ("  A = b c  ", "A", "b c"),
            ("export A=1", "A", "1"),
            ("export\tA=1", "A", "1"),
            ("exported=1", "exported", "1"),
            ("A=", "A", ""),
            ("A=b # said", "A", "b"),
            ("A=b#c", "A", "b#c"),
            ("A=# said", "A", ""),
            ("A=postgres://u:p@h/d?x=1&y=2", "A", "postgres://u:p@h/d?x=1&y=2"),
            ("A=\"b # c\" # said", "A", "b # c"),
            (r#"A="a\nb\t\"c\" \$d \x \\""#, "A", "a\nb\t\"c\" $d \\x \\"),
            (r"A='a\nb $c'", "A", r"a\nb $c"),
            ("A=`it's \"b\"`", "A", "it's \"b\""),
            ("A=it's", "A", "it's"),
            ("A=$B/${C}", "A", "$B/${C}"),
            ("A=\"é\u{4e2d}\"", "A", "é\u{4e2d}"),
        ] {
            assert_eq!(set(line), [(name.to_owned(), value.to_owned())], "{line}");
        }
    }

    #[test]
    fn a_file_from_windows_is_the_same() {
        let text = "\u{feff}# mine\r\n\r\nA=1\r\nB=\"two\r\nlines\"\r\nexport C='3'\r\n";
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(set(text), [pair("A", "1"), pair("B", "two\nlines"), pair("C", "3")]);
        assert_eq!(set(&text.replace("\r\n", "\n")), set(text));
        assert_eq!(
            set("A=1\nB=2\nA=3\n"),
            [pair("A", "3"), pair("B", "2")],
            "the last one wins"
        );
        assert_eq!(read(""), Read::default());
    }

    #[test]
    fn what_is_left_out_is_told_by_its_line() {
        let text = "A=1\nnonsense\n\n1B=2\nPATH=/x\nC=\"open\nD=\"a\nb\" c\nE=5\nTERM=x\nF=\"a\nb\"\n?";
        let read = read(text);
        let names: Vec<&str> = read.set.iter().map(|(_, name, _)| name.as_str()).collect();
        // `C` has the quote that opens `D`, and more behind it.
        assert_eq!(names, ["A", "E", "F"]);
        assert_eq!(read.left, [2, 4, 5, 6, 7, 8, 10, 13]);
        // What a `#` right behind the `=` begins is not guessed.
        let read = super::read("PASS=#abc\nA=1\nexport B=#1\nC=#\nD= #no\nE='#abc'");
        let names: Vec<&str> = read.set.iter().map(|(_, name, _)| name.as_str()).collect();
        assert_eq!((names, read.bare), (vec!["A", "C", "D", "E"], vec![1, 3]));
        assert_eq!(read.left, [] as [usize; 0]);
    }
}
