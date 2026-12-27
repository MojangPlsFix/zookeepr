//! The two letters that tell one server from another in the rail (AC-RAIL-25).

/// What a server's icon says in its frame: one or two letters or digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mark {
    first: char,
    second: Option<char>,
}

impl Mark {
    /// Wide letters (Chinese, for one) stand alone: two do not fit.
    fn new(first: char, second: Option<char>) -> Mark {
        let upper = |c: char| c.to_uppercase().next().unwrap_or(c);
        let narrow = |c: &char| c.len_utf8() < 3;
        Mark {
            first: upper(first),
            second: second.filter(|c| narrow(&first) && narrow(c)).map(upper),
        }
    }

    pub fn text(self) -> String {
        [Some(self.first), self.second].into_iter().flatten().collect()
    }
}

/// What may stand for `name`, best first.
fn candidates(name: &str) -> Vec<Mark> {
    let words: Vec<Vec<char>> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.chars().collect())
        .collect();
    let letters: Vec<char> = words.concat();
    let Some((&first, rest)) = letters.split_first() else {
        return vec![Mark::new('?', None)];
    };
    let mut marks = Vec::new();
    match words.as_slice() {
        // An IP address: its end tells one from another.
        [.., last] if words.len() > 1 && letters.iter().all(char::is_ascii_digit) => {
            let tail = &last[last.len().saturating_sub(2)..];
            marks.push(Mark::new(tail[0], tail.get(1).copied()));
        }
        [_, second, ..] => marks.push(Mark::new(first, Some(second[0]))),
        // `web1`
        _ => marks.extend(
            rest.last()
                .filter(|c| c.is_ascii_digit())
                .map(|c| Mark::new(first, Some(*c))),
        ),
    }
    marks.push(Mark::new(first, rest.first().copied()));
    marks.extend(rest.iter().map(|c| Mark::new(first, Some(*c))));
    marks.extend(('2'..='9').map(|c| Mark::new(first, Some(c))));
    marks
}

/// A mark for each of `names`, no two alike while there are enough.
pub fn marks<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<Mark> {
    let mut given = Vec::new();
    for name in names {
        let candidates = candidates(name);
        let free = candidates.iter().find(|mark| !given.contains(*mark));
        given.push(*free.unwrap_or(&candidates[0]));
    }
    given
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(names: &[&str]) -> Vec<String> {
        marks(names.iter().copied()).into_iter().map(Mark::text).collect()
    }

    #[test]
    fn a_name_gives_letters_one_would_expect() {
        for (name, text) in [
            ("build", "BU"),
            ("Build box", "BB"),
            ("web-1", "W1"),
            ("web12", "W2"),
            ("192.0.2.157", "57"),
            ("192.0.2.7", "7"),
            ("x", "X"),
            ("über", "ÜB"),
            ("服务器", "服"),
            ("42", "42"),
            ("157", "17"),
            ("--", "?"),
            ("", "?"),
        ] {
            assert_eq!(texts(&[name]), [text], "{name}");
        }
    }

    #[test]
    fn servers_with_like_names_get_other_letters() {
        assert_eq!(texts(&["build", "bus", "bu", "bu"]), ["BU", "BS", "B2", "B3"]);
        assert_eq!(texts(&["web-1", "web-2", "web-1b"]), ["W1", "W2", "WE"]);
        // More than there are letters for: the best one again.
        assert_eq!(texts(&["a"; 11])[9..], ["A", "A"]);
    }
}
