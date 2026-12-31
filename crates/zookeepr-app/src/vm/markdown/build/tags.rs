//! What the tags of HTML do to the text and the blocks around them.

use super::super::{Align, DEPTH_MAX, Frame, Length, html};
use super::{Builder, Held, LINK_MAX, List, TOO_DEEP};

fn aligned(value: Option<String>) -> Option<Align> {
    match value?.to_ascii_lowercase().as_str() {
        "center" | "middle" => Some(Align::Center),
        "right" => Some(Align::Right),
        "left" => Some(Align::Left),
        _ => None,
    }
}

fn length(value: Option<String>) -> Option<Length> {
    let value = value?;
    let value = value.trim();
    let digits = value.trim_end_matches(|c: char| !c.is_ascii_digit());
    let number = digits.split('.').next()?.parse().ok().filter(|number| *number > 0)?;
    Some(match value.ends_with('%') {
        true => Length::Percent(number),
        false => Length::Px(number),
    })
}

impl Builder<'_> {
    pub(super) fn html(&mut self, html: &str) -> Result<(), &'static str> {
        let (first, mut read, mut rest) = (self.line, 0, html);
        let mut line = first;
        while let Some(piece) = html::next(&mut rest) {
            if self.flow.text.is_empty() {
                self.line = line;
            }
            let to = html.len() - rest.len();
            line += html.as_bytes()[read..to].iter().filter(|byte| **byte == b'\n').count() as u32;
            read = to;
            match piece {
                html::Piece::Text(text) => {
                    let text = html::decoded(text);
                    if self.code.is_some() {
                        self.text(&text);
                        continue;
                    }
                    // Spacing of any length is one space.
                    let mut words = text.split_ascii_whitespace();
                    let mut line = String::with_capacity(text.len());
                    if text.starts_with(|c: char| c.is_ascii_whitespace()) {
                        line.push(' ');
                    }
                    line.extend(words.next());
                    words.for_each(|word| line.extend([" ", word]));
                    if !matches!(line.as_str(), "" | " ") && text.ends_with(|c: char| c.is_ascii_whitespace()) {
                        line.push(' ');
                    }
                    if !(line == " " && self.flow.text.ends_with(' ')) {
                        self.text(&line);
                    }
                }
                html::Piece::Silent(name) => self.silent = self.silent.take().or(Some(name)),
                html::Piece::Close(name) if self.silent.as_ref() == Some(&name) => self.silent = None,
                _ if self.silent.is_some() => {}
                html::Piece::Open(tag) => self.open_tag(&tag)?,
                html::Piece::Close(name) => self.close_tag(&name)?,
            }
        }
        Ok(())
    }

    pub(super) fn hold(&mut self, name: &str, align: Option<Align>) -> Result<(), &'static str> {
        if self.held.len() >= 4 * DEPTH_MAX {
            return Err(TOO_DEEP);
        }
        self.held.push(Held {
            name: name.to_owned(),
            align,
        });
        Ok(())
    }

    pub(super) fn open_tag(&mut self, tag: &html::Tag<'_>) -> Result<(), &'static str> {
        for name in ["id", "name"] {
            if let Some(name) = tag.get(name).filter(|name| !name.is_empty() && name.len() <= LINK_MAX) {
                self.anchors.push(name);
            }
        }
        let own = aligned(tag.get("align"));
        match tag.name.as_str() {
            "b" | "strong" => self.flow.open.bold += 1,
            "i" | "em" | "cite" | "var" | "dfn" => self.flow.open.italic += 1,
            "s" | "del" | "strike" => self.flow.open.strike += 1,
            "code" | "tt" | "samp" => {
                self.flow.pad();
                self.flow.open.code += 1;
            }
            "kbd" => {
                self.flow.pad();
                self.flow.open.key += 1;
            }
            "sup" => self.raised += 1,
            "sub" => self.lowered += 1,
            "br" => self.flow.break_line(),
            "a" => {
                let link = tag.get("href").and_then(|to| self.link(&to));
                self.flow.links.push(link);
            }
            "img" => {
                let src = self.dark.take().or_else(|| tag.get("src")).unwrap_or_default();
                let alt = tag.get("alt").unwrap_or_default();
                self.picture(&src, &alt, length(tag.get("width")), length(tag.get("height")));
            }
            "source" => {
                if tag.get("media").is_some_and(|media| media.contains("dark")) {
                    let first = |set: String| {
                        set.split_whitespace()
                            .next()
                            .map(|src| src.trim_end_matches(',').to_owned())
                    };
                    self.dark = tag.get("srcset").and_then(first);
                }
            }
            "hr" => self.rule()?,
            "p" => {
                self.flush()?;
                self.align = own;
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush()?;
                self.align = own;
                self.heading = tag.name[1..].parse().ok();
            }
            "center" => {
                self.flush()?;
                self.hold("center", Some(Align::Center))?;
            }
            "ul" | "ol" => {
                self.flush()?;
                let first = (tag.name == "ol").then(|| tag.get("start").and_then(|n| n.parse().ok()).unwrap_or(1));
                let id = self.id();
                self.enter(Frame::Item(id))?;
                self.lists.push(List {
                    id,
                    next: first,
                    html: true,
                });
            }
            "li" => self.item()?,
            "summary" => {
                self.flush()?;
                self.flow.open.bold += 1;
            }
            "table" => self.open_table(true, std::iter::empty())?,
            "tr" => {
                if self.table.as_ref().is_some_and(|table| table.html) {
                    self.close_row()?;
                    self.open_row(false);
                }
            }
            "td" | "th" => {
                if self.table.as_ref().is_some_and(|table| table.html) {
                    self.open_cell(own)?;
                    if tag.name == "th" {
                        self.open_row(true);
                    }
                }
            }
            "pre" => {
                self.flush()?;
                self.code = Some((Some(tag.get("lang").unwrap_or_default()), String::new()));
            }
            "div" | "section" | "article" | "details" | "figure" | "header" | "footer" | "main" | "blockquote" => {
                self.flush()?;
                self.hold(&tag.name, own)?;
            }
            "dt" | "dd" | "figcaption" | "caption" => self.flush()?,
            // Any other says nothing that is shown.
            _ => {}
        }
        Ok(())
    }

    pub(super) fn close_tag(&mut self, name: &str) -> Result<(), &'static str> {
        let less = |count: &mut u32| *count = count.saturating_sub(1);
        match name {
            "b" | "strong" => less(&mut self.flow.open.bold),
            "i" | "em" | "cite" | "var" | "dfn" => less(&mut self.flow.open.italic),
            "s" | "del" | "strike" => less(&mut self.flow.open.strike),
            "code" | "tt" | "samp" => {
                less(&mut self.flow.open.code);
                self.flow.pad();
            }
            "kbd" => {
                less(&mut self.flow.open.key);
                self.flow.pad();
            }
            "sup" => less(&mut self.raised),
            "sub" => less(&mut self.lowered),
            "a" => {
                self.flow.links.pop();
            }
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush()?;
                (self.align, self.heading) = (None, None);
            }
            "ul" | "ol" => {
                if self.lists.last().is_some_and(|list| list.html) {
                    self.leave()?;
                    self.lists.pop();
                }
            }
            "summary" => {
                self.flush()?;
                less(&mut self.flow.open.bold);
            }
            "table" => {
                if self.table.as_ref().is_some_and(|table| table.html) {
                    self.close_table()?;
                }
            }
            "tr" => {
                if self.table.as_ref().is_some_and(|table| table.html) {
                    self.close_row()?;
                }
            }
            "td" | "th" => {
                if self.table.as_ref().is_some_and(|table| table.html) {
                    self.close_cell();
                }
            }
            "pre" => {
                if let Some((language, code)) = self.code.take() {
                    self.push_code(language, code.strip_prefix('\n').unwrap_or(&code))?;
                }
            }
            "li" | "dt" | "dd" | "figcaption" | "caption" => self.flush()?,
            "center" | "div" | "section" | "article" | "details" | "figure" | "header" | "footer" | "main"
            | "blockquote" => {
                self.flush()?;
                let from = self.levels.last().map_or(0, |level| level.held);
                if let Some(at) = self.held[from..].iter().rposition(|held| held.name == name) {
                    self.held.truncate(from + at);
                }
            }
            _ => {}
        }
        Ok(())
    }
}
