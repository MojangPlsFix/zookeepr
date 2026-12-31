//! Links in the terminal: what an address is, how far it reaches, and when it opens (AC-TERM-14 to 16).
//!
//! The link under the pointer is underlined, and a click opens it in the browser while Ctrl alone is held: an OSC 8 link,
//! or an address in the text, over soft-wrapped rows. Only `http` and `https`. The text of an OSC 8 link is whatever the
//! program wrote, so its address is told before the first click unless the text is that address.
//!
//! In a terminal on a server an address of the server itself, or a file there, is a link that says why it does not open
//! from here ([`refused`]): this computer's own would answer in its place.
//!
//! The name of a file is a link too, once the core has said that the worktree has it ([`to_file`]).

use std::net::Ipv6Addr;
use std::ops::Range;

use zookeepr_proto::text::{hidden, joiner};
use zookeepr_vt::{
    CellWidth,
    link::{Line, LineCell},
    render::Frame,
};

use crate::vm::grid_ops::Over;
use crate::vm::terminal_input::Span;

/// The longest address that opens, in bytes. Sign-in addresses of agents take a few hundred to two thousand.
pub const MAX_LEN: usize = 4096;
/// The longest host with its port, in bytes (a DNS name has at most 253).
const HOST_MAX: usize = 260;
/// How much of a long address the tooltip shows, in characters: always its whole host.
const TOLD_MAX: usize = 300;

/// `copy.link_hint`: the tooltip of a link.
pub const OPEN_HINT: &str = "Ctrl+click to open";

/// Whether a click with these modifiers opens a link: Ctrl alone (AltGr is Ctrl+Alt on Windows; Shift selects).
pub const fn wanted(ctrl: bool, shift: bool, alt: bool, super_key: bool) -> bool {
    ctrl && !(shift || alt || super_key)
}

/// Rows a line is read above and below the pointer: as many as the longest address fills.
pub fn rows(cols: u16) -> u32 {
    (MAX_LEN as u32).div_ceil(u32::from(cols.max(1)))
}

/// What a click on a link opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opens {
    /// An address, in the browser.
    Address(String),
    /// A file, by its path in the worktree, at a line.
    File { path: String, line: Option<u32> },
}

/// A link under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub opens: Opens,
    /// Its cells: a row of the screen and the scrollback together, and columns `from..to`.
    pub reach: Vec<(u32, Range<u16>)>,
    /// Its text on the screen is not its address, so a tooltip tells the address.
    pub tell: bool,
}

/// A link where a frame shows it: all that its underline, its tooltip and a click need, whatever the terminal does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub opens: Opens,
    /// Its cells in the viewport, one span a row.
    pub spans: Vec<Span>,
    /// As [`Link::tell`], and also when part of it is out of sight.
    pub tell: bool,
}

impl Placed {
    /// The same link once something covers part of the first `covered` rows: on them it tells its address.
    pub fn under(mut self, covered: u64) -> Placed {
        self.tell |= self.spans.iter().any(|s| (s.row as u64) < covered);
        self
    }

    /// Whether viewport cell (`col`, `row`) is on it.
    pub fn covers(&self, (col, row): (u16, u16)) -> bool {
        let (col, row) = (usize::from(col), usize::from(row));
        self.spans.iter().any(|s| s.row == row && (s.from..s.to).contains(&col))
    }

    /// Where it leads, as the tooltip shows it.
    pub fn told(&self) -> String {
        match &self.opens {
            Opens::Address(url) => told(url),
            Opens::File { path, line: None } => told(path),
            Opens::File { path, line: Some(line) } => told(&format!("{path}:{line}")),
        }
    }

    /// Why it does not open from here, in a terminal on server `server`.
    pub fn refused(&self, server: Option<&str>) -> Option<String> {
        match &self.opens {
            Opens::Address(url) => refused(url, server?),
            Opens::File { .. } => None,
        }
    }

    /// The same link once something covers the rows from `row` on.
    pub fn over(mut self, row: u64) -> Placed {
        self.tell |= self.spans.iter().any(|s| s.row as u64 >= row);
        self
    }

    /// Whether `other` leads to the same from the same cells.
    pub fn is(&self, other: &Placed) -> bool {
        self.opens == other.opens && self.spans == other.spans
    }
}

/// `url` as a tooltip shows it.
pub fn told(url: &str) -> String {
    match url.char_indices().nth(TOLD_MAX) {
        Some((cut, _)) => format!("{}…", &url[..cut]),
        None => url.to_owned(),
    }
}

impl Link {
    /// The link as a viewport shows it, its first `covered` rows partly under something ([`Placed::under`]): one that goes
    /// on above or below the viewport tells its address too.
    pub fn seen(self, offset: u64, rows: u16, covered: u64) -> Placed {
        let spans = self.spans(offset, rows);
        Placed {
            tell: self.tell || spans.len() < self.reach.len(),
            opens: self.opens,
            spans,
        }
        .under(covered)
    }

    /// The cells a `rows`-high viewport shows whose top is row `offset`.
    fn spans(&self, offset: u64, rows: u16) -> Vec<Span> {
        self.reach
            .iter()
            .filter_map(|(y, cols)| {
                let row = u64::from(*y).checked_sub(offset).filter(|r| *r < u64::from(rows))?;
                Some(Span {
                    row: row as usize,
                    from: usize::from(cols.start),
                    to: usize::from(cols.end),
                })
            })
            .collect()
    }
}

/// `line` with the text a reader sees in `frame`, whose top is row `offset`, with `over` painted on it: concealed text is gone. The text of rows out
/// of view stays; a link that reaches there tells its address ([`Link::seen`]).
pub fn as_painted(mut line: Line, frame: &Frame, over: &Over, offset: u64) -> Line {
    for cell in &mut line.cells {
        let Some(row) = u64::from(cell.y).checked_sub(offset) else {
            continue;
        };
        let y = usize::try_from(row).unwrap_or(usize::MAX);
        let Some(row) = frame.rows.get(y) else {
            continue;
        };
        let x = usize::from(cell.x);
        let text = row.cells.get(x);
        cell.text = text
            .map(|c| over.seen(c, x, y, frame.colors.background))
            .unwrap_or_default()
            .to_owned();
    }
    line
}

/// Whether `url` may open: `http` or `https` with a host, not too long, and without a character that hides, splits or
/// quotes. A name before the host (`https://good.example@evil.example`) only serves to mislead. The browser gets it as one argument, never through a shell.
pub fn openable(url: &str) -> bool {
    let Some(rest) = after_scheme(url) else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let is_host = host.len() <= HOST_MAX && host.chars().any(char::is_alphanumeric) && !host.contains('@');
    let refused = |c: char| unseen(c) || matches!(c, '"' | '<' | '>' | '\\' | '`');
    url.len() <= MAX_LEN && is_host && !url.chars().any(refused)
}

/// Characters that end an address or hide in one. The Hangul fillers are letters without a glyph.
fn unseen(c: char) -> bool {
    matches!(c, '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}')
        || c.is_whitespace()
        || c.is_control()
        || hidden(c)
        || joiner(c)
}

/// What follows `http://` or `https://`.
fn after_scheme(text: &str) -> Option<&str> {
    ["https://", "http://"]
        .into_iter()
        .find_map(|scheme| after(text, scheme))
}

fn after<'a>(text: &'a str, scheme: &str) -> Option<&'a str> {
    let head = text.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme).then(|| &text[scheme.len()..])
}

/// The scheme of a file's address.
const FILE: &str = "file://";

/// Whether `url` is a link: it may open, or, with `files`, names a file.
fn is_link(url: &str, files: bool) -> bool {
    let file = || after(url, FILE).is_some_and(|rest| rest.contains('/')) && url.len() <= MAX_LEN;
    openable(url) || files && file() && !url.chars().any(unseen)
}

/// Why `url`, in a terminal on server `server`, does not open from here: it names the server itself, or a file there.
pub fn refused(url: &str, server: &str) -> Option<String> {
    let what = if after(url, FILE).is_some() {
        "file"
    } else if names_its_reader(url) {
        "address"
    } else {
        return None;
    };
    Some(format!("This {what} is on {server}, not on this computer."))
}

/// Whether the host of `url` is, for whoever reads it, the own machine: `localhost`, `127.0.0.1`, `[::1]`, and the
/// `0.0.0.0` that programs print when they listen on every address.
fn names_its_reader(url: &str) -> bool {
    let rest = after_scheme(url).unwrap_or_default();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if let Some((v6, _)) = host.strip_prefix('[').and_then(|host| host.split_once(']')) {
        return v6.parse::<Ipv6Addr>().is_ok_and(|ip| {
            let v4 = ip.to_ipv4_mapped();
            ip.is_loopback() || ip.is_unspecified() || v4.is_some_and(|ip| ip.is_loopback() || ip.is_unspecified())
        });
    }
    let host = host.split(':').next().unwrap_or_default().to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    // Browsers read `127.1` too.
    let number = host.chars().all(|c| c.is_ascii_digit() || c == '.');
    host == "localhost" || host.ends_with(".localhost") || number && matches!(host.split('.').next(), Some("127" | "0"))
}

/// Whether `text` is the address `url`. A lone slash after the host makes no difference; after a path it can.
fn is_address(text: &str, url: &str) -> bool {
    let lone = |url: &str| after_scheme(url).is_some_and(|rest| !rest.contains(['/', '?', '#']));
    let (text, url) = (text.trim(), url.strip_suffix('/').filter(|u| lone(u)).unwrap_or(url));
    text == url || lone(url) && text.strip_suffix('/') == Some(url)
}

/// The link at `line.at` that the program set with OSC 8 to `url`; `same` says whether another cell carries it too.
/// OSC 8 addresses are encoded (ASCII), so one with other letters is none. `files`: a file's address is a link too.
pub fn from_osc8(line: &Line, url: String, files: bool, mut same: impl FnMut(&LineCell) -> bool) -> Option<Link> {
    if !is_link(&url, files) || !url.is_ascii() {
        return None;
    }
    let from = (0..line.at).rev().take_while(|i| same(&line.cells[*i])).last();
    let to = (line.at..line.cells.len()).take_while(|i| same(&line.cells[*i])).last();
    let cells = &line.cells[from.unwrap_or(line.at)..=to.unwrap_or(line.at)];
    let text: String = cells
        .iter()
        .map(|c| if c.text.is_empty() { " " } else { &c.text })
        .collect();
    Some(Link {
        tell: !is_address(&text, &url),
        reach: reach(cells),
        opens: Opens::Address(url),
    })
}

/// The link of `cells` to the file at `path` in the worktree; `tell`: they do not name it.
pub fn to_file(cells: &[LineCell], path: String, line: Option<u32>, tell: bool) -> Link {
    Link {
        opens: Opens::File { path, line },
        reach: reach(cells),
        tell,
    }
}

/// The address in the text of `line` around `line.at`; with `files` also a file's.
pub fn from_text(line: &Line, files: bool) -> Option<Link> {
    let part = |i: &usize| line.cells.get(*i).is_some_and(|c| in_address(&c.text));
    if !part(&line.at) {
        return None;
    }
    let from = (0..line.at).rev().take_while(part).last().unwrap_or(line.at);
    let to = (line.at..).find(|i| !part(i)).unwrap_or(line.at);
    let starts = |i: &usize| starts_address(&line.cells, *i, files);
    let start = (from..=line.at).rev().find(starts)?;
    let end = (line.at..to).find(|i| *i != start && starts(i)).unwrap_or(to);
    let cells = &line.cells[start..end];
    let cells = &cells[..trimmed(cells)];
    let on = &line.cells[line.at];
    let url: String = cells.iter().map(|c| c.text.as_str()).collect();
    (cells.contains(on) && is_link(&url, files)).then(|| Link {
        reach: reach(cells),
        opens: Opens::Address(url),
        tell: false,
    })
}

/// Whether a cell's text can be part of an address in running text: letters and digits of any script, and the ASCII
/// marks addresses use.
fn in_address(text: &str) -> bool {
    let first = text.chars().next();
    first.is_some_and(|c| c.is_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)) && !text.chars().any(unseen)
}

/// Whether an address starts at cell `i` of `cells`. One right behind `/` or `=` is part of the address around it
/// (`web.archive.org/web/https://…`, `?next=https://…`).
fn starts_address(cells: &[LineCell], i: usize, files: bool) -> bool {
    if !matches!(cells[i].text.as_str(), "h" | "H" | "f" | "F")
        || i > 0 && matches!(cells[i - 1].text.as_str(), "/" | "=")
    {
        return false;
    }
    let head: String = cells[i..].iter().take(8).map(|c| c.text.as_str()).collect();
    after_scheme(&head).is_some() || files && after(&head, FILE).is_some()
}

/// How many cells of `cells` the address keeps: not the marks that end a sentence or close what stood around it.
pub(crate) fn trimmed(cells: &[LineCell]) -> usize {
    let mut len = cells.len();
    while let Some(last) = len.checked_sub(1) {
        let count = |mark: &str| cells[..len].iter().filter(|c| c.text == mark).count();
        let ends = match cells[last].text.as_str() {
            "." | "," | ";" | ":" | "!" | "?" | "'" | "*" => true,
            ")" => count(")") > count("("),
            "]" => count("]") > count("["),
            _ => false,
        };
        if !ends {
            break;
        }
        len = last;
    }
    len
}

/// The cells per row, as column ranges.
fn reach(cells: &[LineCell]) -> Vec<(u32, Range<u16>)> {
    let mut out: Vec<(u32, Range<u16>)> = Vec::new();
    for cell in cells {
        let end = cell.x + if cell.width == CellWidth::Wide { 2 } else { 1 };
        match out.last_mut() {
            Some((y, cols)) if *y == cell.y => cols.end = end,
            _ => out.push((cell.y, cell.x..end)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` in rows of `cols` cells from row 7, the pointer on the first cell of `under`.
    fn line(text: &str, cols: usize, under: &str) -> Line {
        let at = text[..text.find(under).expect("in the text")].chars().count();
        let (mut x, mut y) = (0, 7);
        let mut cells = Vec::new();
        for c in text.chars() {
            let wide = matches!(c, '漢' | '字' | '、');
            if x + usize::from(wide) >= cols {
                (x, y) = (0, y + 1);
            }
            cells.push(LineCell {
                x: x as u16,
                y,
                width: if wide { CellWidth::Wide } else { CellWidth::Narrow },
                text: if c == '\0' { String::new() } else { c.to_string() },
            });
            x += 1 + usize::from(wide);
        }
        Line { cells, at }
    }

    fn address(link: Link) -> String {
        match link.opens {
            Opens::Address(url) => url,
            Opens::File { path, .. } => panic!("a file: {path}"),
        }
    }

    fn url(text: &str, under: &str) -> Option<String> {
        from_text(&line(text, 500, under), false).map(address)
    }

    #[test]
    fn an_address_ends_where_the_sentence_goes_on() {
        for (text, want) in [
            ("see https://a.example/x.", "https://a.example/x"),
            ("(https://a.example/x)", "https://a.example/x"),
            ("(https://a.example/x_(y)).", "https://a.example/x_(y)"),
            ("[t](https://a.example/x), then", "https://a.example/x"),
            ("[https://a.example/x[1]]", "https://a.example/x[1]"),
            ("\"https://a.example/x\"", "https://a.example/x"),
            ("<https://a.example/x>", "https://a.example/x"),
            ("**https://a.example/x**", "https://a.example/x"),
            ("https://a.example/x?a=1&b=%20#c", "https://a.example/x?a=1&b=%20#c"),
            ("|https://a.example/x|", "https://a.example/x"),
            ("https://a.example/x\0next", "https://a.example/x"),
            ("HTTPS://a.example", "HTTPS://a.example"),
            ("http://localhost:3000/", "http://localhost:3000/"),
            ("漢字https://a.example/漢字、next", "https://a.example/漢字"),
        ] {
            let under = if text.contains("HTTPS") { "a.example" } else { "ttp" };
            assert_eq!(url(text, under).as_deref(), Some(want), "{text}");
        }
    }

    #[test]
    fn only_the_address_under_the_pointer_opens() {
        let two = "https://a.example/1,https://b.example/2 end";
        assert_eq!(url(two, "a.example").as_deref(), Some("https://a.example/1"));
        assert_eq!(url(two, "b.example").as_deref(), Some("https://b.example/2"));
        // On the very first letter of each.
        assert_eq!(url(two, "https://a").as_deref(), Some("https://a.example/1"));
        assert_eq!(url(two, "https://b").as_deref(), Some("https://b.example/2"));
        assert_eq!(url(two, ",http"), None);
        assert_eq!(url(two, "end"), None);
        assert_eq!(url(two, " end"), None);
        assert_eq!(url("see:https://a.example", "see"), None);
        for whole in [
            "https://w.example/web/https://a.example",
            "https://w.example?u=https://a.example",
        ] {
            assert_eq!(url(whole, "a.example").as_deref(), Some(whole));
        }
    }

    #[test]
    fn nothing_but_http_and_https_opens() {
        for no in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ssh://a.example",
            "ms-settings:",
            "https:/a.example",
            "https://",
            "https:///x",
            "https://user@a.example/x",
            "https://good.example@evil.example/",
            "https://user:pw@a.example/",
            "https://-/",
            "https://a.example/\"x",
            "https://a.example\\@b.example",
            "https://a.example/ x",
            "https://a.example/\u{202e}x",
            "https://a.example/\u{200b}x",
            "https://a.example/\nx",
            "é",
            "",
        ] {
            assert!(!openable(no), "{no}");
        }
        for yes in ["http://a", "https://[::1]:8080/", "https://a.example/@user|y{z}?q=a@b"] {
            assert!(openable(yes), "{yes}");
        }
        let long = |len: usize| format!("https://a/{}", "a".repeat(len - 10));
        assert!(openable(&long(MAX_LEN)) && !openable(&long(MAX_LEN + 1)));
        assert_eq!(url("file:///etc/passwd", "etc"), None);
    }

    /// AC-SSH-59: what names the server that shows it, in any spelling a browser takes, does not open this computer's own.
    #[test]
    fn an_address_of_the_server_itself_says_why_it_does_not_open() {
        for host in [
            "localhost",
            "LocalHost:3000",
            "app.localhost:80",
            "localhost.",
            "127.0.0.1:8080",
            "127.8.0.1",
            "127.1:9",
            "0.0.0.0:5173",
            "0:5173",
            "[::1]:3000",
            "[0:0:0:0:0:0:0:1]",
            "[::]:80",
            "[::ffff:127.0.0.1]",
            "[::ffff:0.0.0.0]:1",
        ] {
            for url in [
                format!("http://{host}"),
                format!("https://{host}/x?a#b"),
                format!("http://{host}?a"),
            ] {
                let why = refused(&url, "Build box");
                assert_eq!(
                    why.as_deref(),
                    Some("This address is on Build box, not on this computer."),
                    "{url}"
                );
            }
        }
        for url in [
            "https://a.example/localhost",
            "https://a.example/?u=http://localhost",
            "https://localhost.example",
            "https://mylocalhost",
            "https://127.example",
            "https://10.0.0.127",
            "https://[2001:db8::1]:3000",
            "https://[::ffff:10.0.0.1]",
        ] {
            assert_eq!(refused(url, "Build box"), None, "{url}");
        }
    }

    /// AC-SSH-59: a file's address is a link only where it can say that the file is on the server.
    #[test]
    fn a_file_of_a_server_is_a_link_that_says_so() {
        let text = "report: file:///srv/out/index.html.";
        let found = |under, files| from_text(&line(text, 500, under), files).map(address);
        assert_eq!(found("srv", true).as_deref(), Some("file:///srv/out/index.html"));
        assert_eq!((found("srv", false), found("report", true)), (None, None));
        let osc8 = |url: &str| from_osc8(&line("index", 500, "index"), url.to_owned(), true, |_| true).map(|l| l.tell);
        assert_eq!(osc8("file://box/srv/a%20b"), Some(true));
        assert_eq!(
            refused("FILE://box/srv/a", "Build box").as_deref(),
            Some("This file is on Build box, not on this computer.")
        );
        let long = |len: usize| format!("file:///{}", "a".repeat(len - 8));
        assert!(is_link(&long(MAX_LEN), true) && !is_link(&long(MAX_LEN + 1), true));
        for no in ["file://", "file:/etc", "file:///a b", "file:///\u{202e}a", "ssh://a/b"] {
            assert!(!is_link(no, true), "{no}");
        }
        assert!(is_link("https://a.example", true) && !is_link("file:///x", false));
    }

    #[test]
    fn a_character_that_hides_ends_an_address() {
        assert!(in_address("e\u{301}") && in_address("漢") && in_address("%"));
        for no in [
            "",
            "、",
            "\u{115f}",
            "\u{1160}",
            "\u{3164}",
            "\u{ffa0}",
            "|",
            "a ",
            "a\u{1}",
            "a\u{202e}",
            "a\u{200d}",
        ] {
            assert!(!in_address(no), "{no:?}");
        }
    }

    /// The pointer anywhere on an OSC 8 link takes all of it, also at the ends of the line.
    #[test]
    fn an_osc_8_link_reaches_as_far_as_its_cells_do() {
        let url = || "https://a.example".to_owned();
        for under in ["docs", "cs"] {
            let l = from_osc8(&line("docs", 500, under), url(), false, |_| true).expect("a link");
            assert_eq!(l.reach, [(7, 0..4)], "{under}");
            let l = from_osc8(&line("a docs b", 500, under), url(), false, |c| (2..6).contains(&c.x)).expect("a link");
            assert_eq!(l.reach, [(7, 2..6)], "{under}");
        }
    }

    #[test]
    fn an_address_reaches_over_wrapped_rows_and_wide_characters() {
        let l = from_text(&line("ab https://a.example/漢字 end", 10, "a.example"), false).expect("a link");
        assert_eq!(address(l.clone()), "https://a.example/漢字");
        assert_eq!(l.reach, [(7, 3..10), (8, 0..10), (9, 0..5)]);
        let span = |row, from, to| Span { row, from, to };
        assert_eq!(l.spans(7, 3), [span(0, 3, 10), span(1, 0, 10), span(2, 0, 5)]);
        assert_eq!(l.spans(8, 1), [span(0, 0, 10)]);
        assert_eq!(l.spans(10, 5), []);
    }

    #[test]
    fn an_osc_8_link_tells_its_address_unless_its_text_is_that_address() {
        let link = |text: &str, target: &str| {
            let l = line(&format!("a {text} b"), 500, text);
            let cells = 2..2 + text.chars().count() as u16;
            from_osc8(&l, target.to_owned(), false, |c| cells.contains(&c.x)).map(|l| (l.tell, l.reach))
        };
        let whole = |text: &str| vec![(7, 2..2 + text.chars().count() as u16)];
        for (text, target, tell) in [
            ("https://a.example", "https://a.example/", false),
            ("https://a.example/", "https://a.example", false),
            ("https://a.example/x", "https://a.example/x", false),
            ("https://a.example/x", "https://a.example/x/", true),
            ("https://a.example/x/", "https://a.example/x", true),
            ("https://a.example?x", "https://a.example?x/", true),
            ("https://a.example", "https://b.example", true),
            ("https://a.example/x", "http://a.example/x", true),
            ("docs", "https://a.example", true),
            ("a.example\0x", "https://a.example", true),
        ] {
            assert_eq!(link(text, target), Some((tell, whole(text))), "{text} {target}");
        }
        assert_eq!(link("https://a.example", "file:///x"), None);
        // OSC 8 asks for encoded addresses; letters of another script could pass for others, or turn the text around.
        assert_eq!(link("https://a.example", "https://а.example"), None);
    }

    #[test]
    fn a_long_address_tells_its_whole_host() {
        let link = |url: String| Placed {
            opens: Opens::Address(url),
            spans: vec![],
            tell: true,
        };
        let host = |len: usize| format!("https://{}", "a".repeat(len));
        assert!(openable(&host(HOST_MAX)) && !openable(&host(HOST_MAX + 1)));
        let url = format!("{}/{}é", host(HOST_MAX), "b".repeat(30));
        assert_eq!(link(url.clone()).told(), url);
        assert_eq!(link(format!("{url}c")).told(), format!("{url}…"));
    }

    #[test]
    fn a_link_partly_out_of_view_tells_its_address() {
        let link = || from_text(&line("https://a.example/123456", 10, "ttps"), false).expect("a link");
        assert_eq!(link().reach.len(), 3);
        for (offset, rows, covered, tell) in [
            (7, 3, 0, false),
            (6, 9, 0, false),
            (6, 9, 1, false),
            (6, 9, 2, true),
            (7, 3, 1, true),
            (8, 3, 0, true),
            (7, 2, 0, true),
        ] {
            assert_eq!(
                link().seen(offset, rows, covered).tell,
                tell,
                "{offset} {rows} {covered}"
            );
        }
        // The button to the newest line covers the last rows.
        for (row, tell) in [(3, false), (2, true), (0, true)] {
            assert_eq!(link().seen(7, 3, 0).over(row).tell, tell, "{row}");
        }
        let placed = Link { tell: true, ..link() }.seen(6, 9, 0);
        assert!(placed.tell);
        // Rows 1 to 3 of the viewport, the last one short.
        for (cell, on) in [
            ((0, 0), false),
            ((0, 1), true),
            ((9, 2), true),
            ((3, 3), true),
            ((4, 3), false),
        ] {
            assert_eq!(placed.covers(cell), on, "{cell:?}");
        }
    }

    #[test]
    fn a_file_says_where_it_is_and_opens_on_a_server_too() {
        let line = line("a.rs:3 b", 500, "a.rs");
        let file = |number| to_file(&line.cells[..6], "src/a.rs".into(), number, false).seen(7, 1, 0);
        assert_eq!(
            (file(Some(3)).told(), file(None).told()),
            ("src/a.rs:3".into(), "src/a.rs".into())
        );
        assert_eq!(file(None).refused(Some("Build box")), None);
        assert_eq!(file(None).spans, [Span { row: 0, from: 0, to: 6 }]);
        assert!(file(None).is(&file(None).under(9)) && !file(None).is(&file(Some(3))));
    }

    #[test]
    fn ctrl_alone_opens_links() {
        assert!(wanted(true, false, false, false));
        for (ctrl, shift, alt, super_key) in [
            (false, false, false, false),
            (true, true, false, false),
            (true, false, true, false),
            (true, false, false, true),
        ] {
            assert!(!wanted(ctrl, shift, alt, super_key));
        }
        assert_eq!((rows(80), rows(4096), rows(4095), rows(0)), (52, 1, 2, 4096));
    }
}
