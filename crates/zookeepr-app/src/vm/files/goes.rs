//! Where a link and a picture in a file of the worktree lead. The file may be anybody's: nothing leads out of the worktree but
//! a web address, and that only by a click.

use crate::vm::links;

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goes {
    /// To the browser.
    Web(String),
    /// To a heading of the same file.
    Heading(String),
    /// To a file of the worktree, at a line or a heading of it.
    File {
        path: String,
        line: Option<u32>,
        heading: Option<String>,
    },
    /// To a folder of it.
    Folder(String),
    Nowhere,
}

/// `text` with every `%41` read; `None` when that is no text.
fn read(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = after.get(..2).and_then(|hex| std::str::from_utf8(hex).ok());
        let code = hex.filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()));
        match code
            .and_then(|code| u8::from_str_radix(code, 16).ok())
            .filter(|_| *first == b'%')
        {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).ok()
}

/// The path in the worktree that `to` names in the file `of`: from the file's folder, or from the root with `/` before it.
/// `None` for one that leads out of it, on whatever system the core runs.
fn within(to: &str, of: &str) -> Option<String> {
    let to = read(to)?;
    let drive = to.as_bytes().get(1) == Some(&b':') && to.starts_with(|c: char| c.is_ascii_alphabetic());
    if to.starts_with("//") || drive || to.contains(['\\', '\0']) || to.chars().any(char::is_control) {
        return None;
    }
    let mut parts: Vec<&str> = match to.strip_prefix('/') {
        Some(_) => Vec::new(),
        None => super::tree::parent(of)
            .split('/')
            .filter(|part| !part.is_empty())
            .collect(),
    };
    for part in to.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The picture `src` in the file `of`: its path in the worktree.
pub fn picture(src: &str, of: &str) -> Option<String> {
    // `?raw=true` is for GitHub.
    let path = src.split(['?', '#']).next().unwrap_or_default();
    if path.is_empty() || path.ends_with('/') {
        return None;
    }
    within(path, of).filter(|path| !path.is_empty())
}

/// `12` of `L12` or `L12-L20`.
fn line_of(name: &str) -> Option<u32> {
    let number = name.strip_prefix('L')?;
    let end = number.find(|c: char| !c.is_ascii_digit()).unwrap_or(number.len());
    let rest = &number[end..];
    let line = number[..end].parse().ok().filter(|line| *line > 0);
    line.filter(|_| rest.is_empty() || rest.starts_with(['-', 'C']))
}

/// `a.md` and `12` of `a.md:12` or `a.md:12:3`.
pub(super) fn with_line(path: &str) -> (&str, Option<u32>) {
    let mut line = None;
    let mut path = path;
    for _ in 0..2 {
        let Some((before, number)) = path.rsplit_once(':') else {
            break;
        };
        match number.parse().ok().filter(|number| *number > 0) {
            Some(number) if !before.is_empty() => (path, line) = (before, Some(number)),
            _ => break,
        }
    }
    (path, line)
}

/// Where the link `to` in the file `of` leads.
pub fn link(to: &str, of: &str) -> Goes {
    if links::openable(to) {
        return Goes::Web(to.to_owned());
    }
    let (path, name) = to.split_once('#').map_or((to, None), |(path, name)| (path, Some(name)));
    let name = name.filter(|name| !name.is_empty()).and_then(read);
    if path.is_empty() {
        return name.map_or(Goes::Nowhere, Goes::Heading);
    }
    let path = path.split('?').next().unwrap_or(path);
    let (path, line) = with_line(path);
    // Any other scheme; a name with a colon in it is not worth the doubt.
    if path.contains(':') {
        return Goes::Nowhere;
    }
    let Some(found) = within(path, of) else {
        return Goes::Nowhere;
    };
    if matches!(path.rsplit('/').next(), None | Some("" | "." | "..")) {
        return Goes::Folder(found);
    }
    let line = line.or(name.as_deref().and_then(line_of));
    Goes::File {
        path: found,
        heading: name.filter(|_| line.is_none()),
        line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, line: Option<u32>, heading: Option<&str>) -> Goes {
        Goes::File {
            path: path.into(),
            line,
            heading: heading.map(str::to_owned),
        }
    }

    #[test]
    fn a_link_leads_to_the_web_or_into_the_worktree() {
        for (to, want) in [
            ("https://a.example/x#y", Goes::Web("https://a.example/x#y".into())),
            ("#some-heading", Goes::Heading("some-heading".into())),
            ("#gr%C3%B6%C3%9Fe", Goes::Heading("größe".into())),
            ("other.md", file("docs/ui/other.md", None, None)),
            ("./a%20b.md#top", file("docs/ui/a b.md", None, Some("top"))),
            ("../../README.md", file("README.md", None, None)),
            ("/src/main.rs", file("src/main.rs", None, None)),
            ("/src/main.rs:12", file("src/main.rs", Some(12), None)),
            ("x.rs:12:3", file("docs/ui/x.rs", Some(12), None)),
            ("x.rs#L7-L9", file("docs/ui/x.rs", Some(7), None)),
            ("x.rs#L0", file("docs/ui/x.rs", None, Some("L0"))),
            ("x.md#Lists", file("docs/ui/x.md", None, Some("Lists"))),
            ("x.png?raw=true", file("docs/ui/x.png", None, None)),
            ("..", Goes::Folder("docs".into())),
            ("./", Goes::Folder("docs/ui".into())),
            ("img/", Goes::Folder("docs/ui/img".into())),
            ("/", Goes::Folder(String::new())),
            ("100%", file("docs/ui/100%", None, None)),
        ] {
            assert_eq!(link(to, "docs/ui/a.md"), want, "{to}");
        }
    }

    /// Nothing that a stranger's text names is opened, run or asked for outside of the worktree.
    #[test]
    fn nothing_else_leads_anywhere() {
        for to in [
            "",
            "#",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "vscode://x",
            "mailto:a@b.c",
            "ms-settings:",
            "C:/Windows/win.ini",
            "c:x",
            "x.rs:0",
            ":12",
            "C%3A/x",
            r"C:\x",
            r"\\server\share\a.md",
            "//server/share/a.md",
            "%2F%2Fserver/share",
            "%5C%5Cserver%5Cshare",
            "../../../etc/passwd",
            "a/../../../../x",
            "%2e%2e/%2e%2e/%2e%2e/x",
            "a%00b",
            "a%0Ab",
            "https://user@evil.example/",
        ] {
            assert_eq!(link(to, "docs/ui/a.md"), Goes::Nowhere, "{to}");
        }
        for src in [
            "",
            "C:/x.png",
            "C%3A/x.png",
            r"\\server\share\x.png",
            "//server/share/x.png",
            "%2F%2Fserver/x.png",
            "%5C%5Cserver%5Cx.png",
            "../../../x.png",
            "%2e%2e/%2e%2e/%2e%2e/x.png",
            "a%00.png",
        ] {
            assert_eq!(picture(src, "docs/ui/a.md"), None, "{src}");
        }
        assert_eq!(
            picture("../img/a%20b.png?raw=true#x", "docs/a.md").as_deref(),
            Some("img/a b.png")
        );
        assert_eq!(picture("/a.svg", "docs/a.md").as_deref(), Some("a.svg"));
        assert_eq!(picture("img/", "a.md"), None);
    }
}
