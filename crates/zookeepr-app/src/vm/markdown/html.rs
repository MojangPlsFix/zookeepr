//! The HTML that Markdown files have in them, as far as it says something: its tags one by one, never as text.

/// A piece of HTML.
#[derive(Debug, PartialEq)]
pub(super) enum Piece<'a> {
    /// Text with its entities as they are written.
    Text(&'a str),
    Open(Tag<'a>),
    /// Its name in lowercase.
    Close(String),
    /// What follows is no text until the element of this name ends.
    Silent(String),
}

#[derive(Debug, PartialEq)]
pub(super) struct Tag<'a> {
    /// In lowercase.
    pub(super) name: String,
    attributes: &'a str,
}

/// Elements whose content is no text for a reader.
const SILENT: [&str; 7] = ["script", "style", "title", "head", "template", "svg", "math"];

/// Takes the next piece off `html`.
pub(super) fn next<'a>(html: &mut &'a str) -> Option<Piece<'a>> {
    loop {
        let text = *html;
        let first = text.chars().next()?;
        if first != '<' {
            let end = text.find('<').unwrap_or(text.len());
            *html = &text[end..];
            return Some(Piece::Text(&text[..end]));
        }
        if let Some(rest) = text.strip_prefix("<!--") {
            *html = rest.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        if text.starts_with("<!") || text.starts_with("<?") {
            *html = text.split_once('>').map_or("", |(_, rest)| rest);
            continue;
        }
        let closes = text.starts_with("</");
        let body = &text[1 + usize::from(closes)..];
        if !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
            // A sign like any other.
            *html = &text[1..];
            return Some(Piece::Text(&text[..1]));
        }
        let end = tag_end(body);
        let tag = &body[..end];
        *html = body.get(end + 1..).unwrap_or_default();
        let cut = tag.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(tag.len());
        let name = tag[..cut].to_ascii_lowercase();
        if closes {
            return Some(Piece::Close(name));
        }
        if SILENT.contains(&name.as_str()) && !tag.ends_with('/') {
            match after_close(html, &name) {
                Some(rest) => {
                    *html = rest;
                    continue;
                }
                // Between tags that come one by one.
                None => *html = "",
            }
            return Some(Piece::Silent(name));
        }
        return Some(Piece::Open(Tag {
            name,
            attributes: &tag[cut..],
        }));
    }
}

/// Where the tag at the beginning of `body` ends: at the first `>` that is in no quotes.
fn tag_end(body: &str) -> usize {
    let mut quote = None;
    for (at, byte) in body.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return at,
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), byte) if open == byte => quote = None,
            _ => {}
        }
    }
    // A quote that never ends: the tag ends at the next sign that could be its end.
    body.find('>').unwrap_or(body.len())
}

/// What follows the end of the element `name`.
fn after_close<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = html;
    while let Some((_, after)) = rest.split_once("</") {
        if after
            .get(..name.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
        {
            return Some(after.split_once('>').map_or("", |(_, rest)| rest));
        }
        rest = after;
    }
    None
}

impl Tag<'_> {
    /// The attribute `name`, its entities read.
    pub(super) fn get(&self, name: &str) -> Option<String> {
        let mut rest = self.attributes;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if rest.is_empty() {
                return None;
            }
            let ends = |(_, c): &(usize, char)| c.is_whitespace() || matches!(c, '=' | '/');
            let end = rest
                .char_indices()
                .skip(1)
                .find(ends)
                .map_or(rest.len(), |(end, _)| end);
            let (key, after) = rest.split_at_checked(end)?;
            let after = after.trim_start();
            let (value, after) = match after.strip_prefix('=').map(str::trim_start) {
                None => ("", after),
                Some(value) => match value.chars().next() {
                    Some(quote @ ('"' | '\'')) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
                    _ => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
                },
            };
            if key.eq_ignore_ascii_case(name) {
                return Some(decoded(value));
            }
            rest = after;
        }
    }
}

/// The entities HTML in a README has.
const ENTITIES: [(&str, &str); 24] = [
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{a0}"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("hellip", "…"),
    ("mdash", "—"),
    ("ndash", "–"),
    ("middot", "·"),
    ("bull", "•"),
    ("larr", "←"),
    ("rarr", "→"),
    ("uarr", "↑"),
    ("darr", "↓"),
    ("times", "×"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("check", "✓"),
    ("emsp", " "),
    ("ensp", " "),
];

/// `text` with its entities read.
pub(super) fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        // The longest there is has 8 bytes.
        let end = after.bytes().take(9).position(|byte| byte == b';');
        let name = end.map(|end| &after[..end]);
        let read = name.and_then(|name| {
            if let Some(number) = name.strip_prefix('#') {
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number.parse(),
                };
                return code.ok().and_then(char::from_u32).map(String::from);
            }
            let found = ENTITIES.iter().find(|(entity, _)| *entity == name);
            found.map(|(_, read)| (*read).to_owned())
        });
        match (read, name) {
            (Some(read), Some(name)) => {
                out.push_str(&read);
                rest = &after[name.len() + 1..];
            }
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
