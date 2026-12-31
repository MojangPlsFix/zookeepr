//! The text of one block while it is read: pieces with their looks, one after the other.

use std::ops::Range;

use zookeepr_proto::text::hidden;

use super::{Picture, Span, Style};

/// Stands on both sides of code and keys, whose box needs some room. A text has it nowhere else, and it is not copied.
pub(super) const PAD: char = '\u{a0}';

const SPACING: [char; 3] = [' ', '\n', '\t'];

/// How often each look was opened and not closed yet.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Open {
    pub(super) bold: u32,
    pub(super) italic: u32,
    pub(super) strike: u32,
    pub(super) code: u32,
    pub(super) key: u32,
}

impl Open {
    fn style(self) -> Style {
        Style {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code: self.code > 0,
            key: self.key > 0,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Flow {
    pub(super) text: String,
    pub(super) spans: Vec<Span>,
    pub(super) pictures: Vec<(u32, Picture)>,
    pub(super) open: Open,
    /// The links it is in; `None` for one that leads nowhere.
    pub(super) links: Vec<Option<u32>>,
}

/// `c` as it is shown: nothing hides or turns the text around it.
fn shown(c: char) -> char {
    match c {
        '\u{a0}' => ' ',
        c if c != '\n' && (c.is_control() || hidden(c)) => char::REPLACEMENT_CHARACTER,
        c => c,
    }
}

impl Flow {
    pub(super) fn link(&self) -> Option<u32> {
        self.links.last().copied().flatten()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.pictures.is_empty()
    }

    fn fresh(&self) -> bool {
        self.text.is_empty() || self.text.ends_with(['\n', '\t'])
    }

    /// Adds `text` as it looks here; `link` in place of the one it is in.
    pub(super) fn push(&mut self, text: &str, link: Option<u32>) {
        let from = self.text.len() as u32;
        for c in text.chars() {
            // Spacing at the beginning of a line would move it.
            if !(c == ' ' && self.fresh()) && !matches!(c, '\u{200b}' | '\u{feff}' | '\u{ad}') {
                self.text.push(if c == '\t' { ' ' } else { shown(c) });
            }
        }
        self.mark(from, link.or(self.link()));
    }

    /// Gives what was added since `from` its look.
    fn mark(&mut self, from: u32, link: Option<u32>) {
        let (to, style) = (self.text.len() as u32, self.open.style());
        if from == to || (style == Style::default() && link.is_none()) {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.range.end == from && last.style == style && last.link == link => last.range.end = to,
            _ => self.spans.push(Span {
                range: from..to,
                style,
                link,
            }),
        }
    }

    /// Room for the box of the code or the key that begins or ends here.
    pub(super) fn pad(&mut self) {
        self.text.push(PAD);
    }

    /// The text goes on in the next line.
    pub(super) fn break_line(&mut self) {
        while self.text.ends_with(' ') {
            self.text.pop();
        }
        if !self.text.is_empty() || !self.pictures.is_empty() {
            self.text.push('\n');
        }
        self.clamp();
    }

    /// The next cell begins; nothing of the one before reaches into it.
    pub(super) fn end_cell(&mut self, from: u32) -> Range<u32> {
        let keep = self.text[from as usize..].trim_end_matches(SPACING).len();
        self.text.truncate(from as usize + keep);
        self.clamp();
        let cell = from..self.text.len() as u32;
        self.text.push('\t');
        (self.open, self.links) = (Open::default(), Vec::new());
        cell
    }

    pub(super) fn picture(&mut self, picture: Picture) {
        self.pictures.push((self.text.len() as u32, picture));
    }

    /// After the end of the text was cut.
    fn clamp(&mut self) {
        let end = self.text.len() as u32;
        while let Some(last) = self.spans.last_mut() {
            last.range.end = last.range.end.min(end);
            if last.range.start < last.range.end {
                break;
            }
            self.spans.pop();
        }
        for (at, _) in self.pictures.iter_mut().rev().take_while(|(at, _)| *at > end) {
            *at = end;
        }
    }

    /// Forgets the text from byte `at` on.
    pub(super) fn cut(&mut self, at: usize) {
        self.text.truncate(at);
        self.clamp();
    }

    /// Takes what was gathered, without spacing at its end.
    pub(super) fn take(&mut self) -> Flow {
        let mut taken = std::mem::take(self);
        taken.text.truncate(taken.text.trim_end_matches(SPACING).len());
        taken.clamp();
        taken
    }

    /// Cuts it in two at byte `at`.
    pub(super) fn split(&mut self, at: usize) -> Flow {
        let mut rest = Flow {
            text: self.text.split_off(at),
            ..Flow::default()
        };
        let at = at as u32;
        for span in &self.spans {
            if span.range.end > at {
                rest.spans.push(Span {
                    range: span.range.start.max(at) - at..span.range.end - at,
                    ..span.clone()
                });
            }
        }
        let later = self.pictures.partition_point(|(before, _)| *before < at);
        rest.pictures = self.pictures.split_off(later);
        rest.pictures.iter_mut().for_each(|(before, _)| *before -= at);
        self.clamp();
        rest
    }
}

/// `text` in the small raised figures there are, else as it is.
pub(super) fn raised(text: &str) -> Option<String> {
    figures(text, &['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'])
}

/// The same lowered.
pub(super) fn lowered(text: &str) -> Option<String> {
    figures(text, &['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'])
}

fn figures(text: &str, figures: &[char; 10]) -> Option<String> {
    let figure = |c: char| c.to_digit(10).map(|digit| figures[digit as usize]);
    text.chars().map(figure).collect()
}
