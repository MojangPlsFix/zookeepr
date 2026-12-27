//! The names the user's `~/.ssh/config` gives hosts, which the dialog that adds a server offers. Pure; `ui/root/servers.rs`
//! reads the files. What the names stand for stays `ssh`'s own business.

/// The most files one `Include` may lead to, over all of them.
const FILES_MAX: usize = 64;

/// The words of `line` behind its keyword, when that is `keyword`: `Host a b`, `host=a "b c"`, not a comment behind them.
fn words<'a>(line: &'a str, keyword: &str) -> Option<Vec<&'a str>> {
    let line = line.trim();
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let (first, mut rest) = line.split_at(end);
    if !first.eq_ignore_ascii_case(keyword) {
        return None;
    }
    rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let mut words = Vec::new();
    while !rest.is_empty() && !rest.starts_with('#') {
        let (word, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        words.push(word);
        rest = after.trim_start();
    }
    Some(words)
}

/// The names in `config`, in its order and each once: those of `Host` lines that are no pattern. `include` gives the texts
/// of the files that a pattern behind `Include` names.
pub fn hosts(config: &str, include: &mut dyn FnMut(&str) -> Vec<String>) -> Vec<String> {
    let mut found = Vec::new();
    let mut files = 0;
    // The texts still to be read, the next one last.
    let mut open: Vec<Vec<String>> = vec![config.lines().rev().map(str::to_owned).collect()];
    while let Some(lines) = open.last_mut() {
        let Some(line) = lines.pop() else {
            open.pop();
            continue;
        };
        for name in words(&line, "host").unwrap_or_default() {
            let plain = !name.is_empty() && !name.starts_with('-') && !name.contains(['*', '?', '!']);
            if plain && !found.iter().any(|other| other == name) {
                found.push(name.to_owned());
            }
        }
        let patterns = words(&line, "include").unwrap_or_default();
        let mut texts: Vec<String> = patterns.into_iter().flat_map(&mut *include).collect();
        texts.truncate(FILES_MAX - files);
        files += texts.len();
        let lines = |text: String| text.lines().rev().map(str::to_owned).collect();
        open.extend(texts.into_iter().rev().map(lines));
    }
    found
}

/// Whether the file `name` fits `pattern`, whose `*` stands for any text and `?` for one character.
pub fn fits(pattern: &str, name: &str) -> bool {
    let (pattern, name): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    // `reached[n]`: the pattern so far fits the first n characters.
    let mut reached = vec![false; name.len() + 1];
    reached[0] = true;
    for p in pattern {
        let before = reached.clone();
        for n in 0..reached.len() {
            let one_more = n > 0 && if p == '*' { reached[n - 1] } else { before[n - 1] };
            reached[n] = match p {
                '*' => before[n] || one_more,
                '?' => one_more,
                p => one_more && name[n - 1] == p,
            };
        }
    }
    reached[name.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_offered_and_patterns_are_not() {
        let config = "# Host commented\nHost build web-1 build\n  HostName 192.0.2.7\n  User dev\nhost=\"two\"\n\
                      Host * !no ? *.example\nMatch host never\n\tHOST  tab # Host behind\nHostName not-this\n\
                      Host -oProxyCommand=x\nHost\n";
        let mut none = |_: &str| panic!("nothing is included");
        assert_eq!(hosts(config, &mut none), ["build", "web-1", "two", "tab"]);
        assert!(hosts("", &mut none).is_empty());
    }

    #[test]
    fn included_files_stand_where_they_are_named_and_loops_end() {
        let mut asked = Vec::new();
        let mut include = |pattern: &str| {
            asked.push(pattern.to_owned());
            match pattern {
                "conf.d/*" => vec!["Host b\nInclude more".to_owned(), "Host d".to_owned()],
                "more" => vec!["Host c".to_owned()],
                _ => Vec::new(),
            }
        };
        assert_eq!(
            hosts("Host a\nInclude conf.d/* gone\nHost e", &mut include),
            ["a", "b", "c", "d", "e"]
        );
        assert_eq!(asked, ["conf.d/*", "gone", "more"]);
        let mut reads = 0;
        let mut itself = |_: &str| {
            reads += 1;
            vec![format!("Host h{reads}\nInclude self")]
        };
        assert_eq!(hosts("Include self", &mut itself).len(), FILES_MAX);
    }

    #[test]
    fn a_pattern_fits_file_names_as_in_a_shell() {
        for (pattern, name, is) in [
            ("*", "config", true),
            ("*", "", true),
            ("*.conf", "work.conf", true),
            ("*.conf", "work.conf.bak", false),
            ("w?rk", "work", true),
            ("w?rk", "wrk", false),
            ("a*b*c", "aXbYbZc", true),
            ("a*b*c", "aXc", false),
            ("same", "same", true),
            ("same", "sam", false),
            ("", "x", false),
        ] {
            assert_eq!(fits(pattern, name), is, "{pattern} {name}");
        }
    }
}
