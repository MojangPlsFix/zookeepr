//! Single-line text editing state: caret, selection, grapheme and word movement, edits and the IME marked range
//! (M1.U18). `ui/text_input.rs` adapts GPUI events to these calls and paints; every editing decision is here.
//!
//! Offsets are UTF-8 byte offsets into [`TextEdit::content`] unless a name says `utf16`; the `*_utf16` methods
//! are the platform input-method units. The cursor and pointer movements always land on extended grapheme
//! cluster boundaries (so an emoji ZWJ sequence is one step); only the IME entry points ([`TextEdit::set_selection_utf16`],
//! [`TextEdit::replace_and_mark`]) may place the selection inside a cluster, because a composition is edited
//! below grapheme granularity.

use std::{borrow::Cow, ops::Range};

use unicode_segmentation::UnicodeSegmentation;

/// Stands for a character of a secret.
pub const MASK: char = '•';

/// A cursor movement; [`TextEdit::move_cursor`] applies it with or without extending the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

/// The text, the selection (`reversed` when the caret is at its start), and the IME composition range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextEdit {
    content: String,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// Line breaks stay.
    lines: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class_of(segment: &str) -> Class {
    if segment.chars().all(char::is_whitespace) {
        Class::Space
    } else if segment.chars().any(char::is_alphanumeric) {
        Class::Word
    } else {
        Class::Other
    }
}

/// Line breaks and control characters in `text`. `flatten` turns each line break (CRLF counts as one) and tab into
/// a space, the right thing for pasted and preset text; without it every control character is dropped, the right
/// thing for key events (Enter and Tab arrive as text when nothing binds them) and for IME text.
fn sanitize(text: &str, flatten: bool) -> Cow<'_, str> {
    let needs_work = |c: char| c.is_control() || c == '\u{2028}' || c == '\u{2029}';
    if !text.chars().any(needs_work) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if flatten => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' | '\t' | '\u{2028}' | '\u{2029}' if flatten => out.push(' '),
            c if needs_work(c) => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

impl TextEdit {
    /// An input holding `text` (line breaks flattened) with the caret at the end.
    pub fn new(text: &str) -> Self {
        let content = sanitize(text, true).into_owned();
        let end = content.len();
        Self {
            content,
            selection: end..end,
            reversed: false,
            marked: None,
            lines: false,
        }
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    /// Content length in bytes.
    pub fn len(&self) -> usize {
        self.content.len()
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    /// True when the caret is at the start of a non-empty selection.
    pub fn reversed(&self) -> bool {
        self.reversed
    }

    /// The caret: the moving end of the selection.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    /// The IME composition range, when one is active.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// The text itself, which leaves nothing here.
    pub fn take(&mut self) -> String {
        std::mem::take(self).content
    }

    /// A field for a secret: with room for `bytes`, so that typing leaves no copy where a shorter buffer was.
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            content: String::with_capacity(bytes),
            ..Self::default()
        }
    }

    // ---- masked display --------------------------------------------------------------------------------

    /// What a field for a secret shows: a [`MASK`] for each character.
    pub fn masked(&self) -> String {
        self.content.chars().map(|_| MASK).collect()
    }

    /// Where the byte `offset` of the content is in [`TextEdit::masked`].
    pub fn to_masked(&self, offset: usize) -> usize {
        self.content.char_indices().take_while(|(at, _)| *at < offset).count() * MASK.len_utf8()
    }

    /// The byte of the content that `offset` of [`TextEdit::masked`] stands for.
    pub fn from_masked(&self, offset: usize) -> usize {
        let nth = offset / MASK.len_utf8();
        self.content
            .char_indices()
            .nth(nth)
            .map_or(self.content.len(), |(at, _)| at)
    }

    pub fn selected_text(&self) -> &str {
        &self.content[self.selection.clone()]
    }

    /// Replaces everything with `text` (line breaks flattened), caret at the end, composition cancelled.
    pub fn set_text(&mut self, text: &str) {
        let content = self.preset(text).into_owned();
        let end = content.len();
        *self = Self {
            content,
            selection: end..end,
            lines: self.lines,
            ..Self::default()
        };
    }

    // ---- grapheme and word boundaries ------------------------------------------------------------------

    /// The start of the grapheme cluster that ends at or before `offset` (0 at the start).
    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    /// The end of the grapheme cluster that contains the byte after `offset` (the length at the end).
    pub fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(index, grapheme)| (index + grapheme.len() > offset).then_some(index + grapheme.len()))
            .unwrap_or(self.content.len())
    }

    /// `offset` rounded down to a grapheme boundary and limited to the content.
    pub fn snap(&self, offset: usize) -> usize {
        if offset >= self.content.len() {
            return self.content.len();
        }
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index <= offset).then_some(index))
            .unwrap_or(0)
    }

    /// Runs of same-class word segments: spaces, words (anything with a letter or digit) and symbols.
    fn runs(&self) -> Vec<(Range<usize>, Class)> {
        let mut runs: Vec<(Range<usize>, Class)> = Vec::new();
        for (index, segment) in self.content.split_word_bound_indices() {
            let class = class_of(segment);
            let end = index + segment.len();
            match runs.last_mut() {
                Some((range, last)) if *last == class => range.end = end,
                _ => runs.push((index..end, class)),
            }
        }
        runs
    }

    /// Ctrl+Right target: skips spaces, then crosses one word or symbol run.
    pub fn next_word_boundary(&self, offset: usize) -> usize {
        let runs = self.runs();
        let Some(at) = runs.iter().position(|(range, _)| range.end > offset) else {
            return self.content.len();
        };
        let (range, class) = &runs[at];
        if *class == Class::Space {
            runs.get(at + 1).map_or(range.end, |(next, _)| next.end)
        } else {
            range.end
        }
    }

    /// Ctrl+Left target: skips spaces, then crosses one word or symbol run backwards.
    pub fn previous_word_boundary(&self, offset: usize) -> usize {
        let runs = self.runs();
        let Some(at) = runs.iter().rposition(|(range, _)| range.start < offset) else {
            return 0;
        };
        let (range, class) = &runs[at];
        if *class == Class::Space && at > 0 {
            runs[at - 1].0.start
        } else {
            range.start
        }
    }

    /// The run under `offset` (the last one when `offset` is at the end): what a double-click selects.
    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        let runs = self.runs();
        runs.iter()
            .find(|(range, _)| range.start <= offset && offset < range.end)
            .or(runs.last())
            .map_or(0..0, |(range, _)| range.clone())
    }

    // ---- selection and movement ------------------------------------------------------------------------

    /// Collapses the caret to `offset` (snapped to a grapheme boundary): a click.
    pub fn move_to(&mut self, offset: usize) {
        let offset = self.snap(offset);
        self.selection = offset..offset;
        self.reversed = false;
    }

    /// Moves the caret to `offset` (snapped) keeping the other end: shift-click and drag.
    pub fn select_to(&mut self, offset: usize) {
        let offset = self.snap(offset);
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.selection = anchor.min(offset)..anchor.max(offset);
        self.reversed = offset < anchor;
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.content.len();
        self.reversed = false;
    }

    /// Selects the word or run under `offset`: a double-click.
    pub fn select_word_at(&mut self, offset: usize) {
        self.selection = self.word_range_at(offset);
        self.reversed = false;
    }

    /// Applies `motion`. Without `extend`, Left/Right over a selection collapse to its start/end.
    pub fn move_cursor(&mut self, motion: Motion, extend: bool) {
        if !extend && !self.selection.is_empty() {
            let collapse = match motion {
                Motion::Left => Some(self.selection.start),
                Motion::Right => Some(self.selection.end),
                _ => None,
            };
            if let Some(offset) = collapse {
                self.selection = offset..offset;
                self.reversed = false;
                return;
            }
        }
        let cursor = self.cursor();
        let target = match motion {
            Motion::Left => self.previous_boundary(cursor),
            Motion::Right => self.next_boundary(cursor),
            Motion::WordLeft => self.previous_word_boundary(cursor),
            Motion::WordRight => self.next_word_boundary(cursor),
            Motion::Home => 0,
            Motion::End => self.content.len(),
        };
        if extend {
            self.select_to(target);
        } else {
            self.move_to(target);
        }
    }

    // ---- edits -----------------------------------------------------------------------------------------

    /// Replaces `range` with `text`; the caret lands after it and the composition ends.
    fn splice(&mut self, range: Range<usize>, text: &str) {
        self.content.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.selection = caret..caret;
        self.reversed = false;
        self.marked = None;
    }

    /// Deletes the selection, or the span between the caret and `target`. False when there was nothing to delete.
    fn delete_to(&mut self, target: usize) -> bool {
        let range = if self.selection.is_empty() {
            let cursor = self.cursor();
            target.min(cursor)..target.max(cursor)
        } else {
            self.selection.clone()
        };
        if range.is_empty() {
            return false;
        }
        self.splice(range, "");
        true
    }

    pub fn backspace(&mut self) -> bool {
        self.delete_to(self.previous_boundary(self.cursor()))
    }

    pub fn delete(&mut self) -> bool {
        self.delete_to(self.next_boundary(self.cursor()))
    }

    pub fn delete_word_left(&mut self) -> bool {
        self.delete_to(self.previous_word_boundary(self.cursor()))
    }

    pub fn delete_word_right(&mut self) -> bool {
        self.delete_to(self.next_word_boundary(self.cursor()))
    }

    /// One that keeps line breaks.
    pub fn with_lines() -> Self {
        TextEdit {
            lines: true,
            ..TextEdit::default()
        }
    }

    fn preset<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !self.lines {
            return sanitize(text, true);
        }
        let mut lines = text
            .split('\n')
            .map(|line| sanitize(line.strip_suffix('\r').unwrap_or(line), true));
        let first = lines.next().unwrap_or_default();
        Cow::Owned(lines.fold(first.into_owned(), |text, line| text + "\n" + &line))
    }

    /// Pasted text, line breaks flattened to spaces where they do not stay: replaces the composition when one is active, else the
    /// selection. True when the content changed.
    pub fn insert(&mut self, text: &str) -> bool {
        let range = self.target_range(None);
        self.replace(range, &self.preset(text))
    }

    /// The text to copy; `None` without a selection.
    pub fn copy_text(&self) -> Option<String> {
        (!self.selection.is_empty()).then(|| self.selected_text().to_owned())
    }

    /// Removes the selection and returns it for the clipboard; `None` without a selection.
    pub fn cut(&mut self) -> Option<String> {
        let text = self.copy_text()?;
        self.splice(self.selection.clone(), "");
        Some(text)
    }

    // ---- platform input (UTF-16 ranges) ----------------------------------------------------------------

    /// Length in UTF-16 code units.
    pub fn len_utf16(&self) -> usize {
        self.content.encode_utf16().count()
    }

    /// The byte offset of the UTF-16 offset `offset`; one inside a surrogate pair rounds up past the character.
    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    /// The UTF-16 offset of the byte offset `offset`; one inside a character rounds up past it.
    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    /// Byte range of a UTF-16 range; a reversed range is put in order, offsets past the end clamp.
    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let (start, end) = (range.start.min(range.end), range.start.max(range.end));
        self.offset_from_utf16(start)..self.offset_from_utf16(end)
    }

    /// The selection in UTF-16 units and whether it is reversed.
    pub fn selection_utf16(&self) -> (Range<usize>, bool) {
        (self.range_to_utf16(&self.selection), self.reversed)
    }

    pub fn marked_utf16(&self) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    /// The text of a UTF-16 range and the range actually covered (offsets clamp to the content).
    pub fn text_for_range_utf16(&self, range: &Range<usize>) -> (String, Range<usize>) {
        let bytes = self.range_from_utf16(range);
        let actual = self.range_to_utf16(&bytes);
        (self.content[bytes].to_owned(), actual)
    }

    /// The platform moved the selection (UTF-16 range, may sit inside a cluster).
    pub fn set_selection_utf16(&mut self, range: &Range<usize>) {
        self.selection = self.range_from_utf16(range);
        self.reversed = false;
    }

    /// Ends the composition and keeps its text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// The range an IME replacement targets: the explicit one, else the composition, else the selection.
    fn target_range(&self, range_utf16: Option<&Range<usize>>) -> Range<usize> {
        range_utf16
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone())
    }

    /// Replaces `range` with `text` and reports whether the content changed.
    fn replace(&mut self, range: Range<usize>, text: &str) -> bool {
        let changed = self.content[range.clone()] != *text;
        self.splice(range, text);
        changed
    }

    /// Platform text input over the target range: what a key press or an IME commit delivers. Control characters
    /// are dropped; text that is nothing but control characters (Enter, Tab) changes nothing. True when the
    /// content changed.
    pub fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str) -> bool {
        let clean = sanitize(text, false);
        if clean.is_empty() && !text.is_empty() {
            return false;
        }
        let range = self.target_range(range_utf16.as_ref());
        self.replace(range, &clean)
    }

    /// Composition update: `text` replaces the target range and becomes the marked range; the selection is
    /// `new_selection_utf16` relative to the start of `text` (clamped to it), else the caret at its end. An empty
    /// `text` removes the composition. True when the content changed.
    pub fn replace_and_mark(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selection_utf16: Option<Range<usize>>,
    ) -> bool {
        let incoming = text;
        let text = sanitize(text, false);
        if text.is_empty() && !incoming.is_empty() {
            return false;
        }
        let range = self.target_range(range_utf16.as_ref());
        let changed = self.content[range.clone()] != *text;
        let start = range.start;
        self.content.replace_range(range, &text);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        let end = start + text.len();
        self.selection = match new_selection_utf16 {
            Some(relative) => {
                let base = self.offset_to_utf16(start);
                let inserted = text.encode_utf16().count();
                self.range_from_utf16(&(base + relative.start.min(inserted)..base + relative.end.min(inserted)))
            }
            None => end..end,
        };
        self.reversed = false;
        changed
    }
}

/// The horizontal scroll that keeps a caret at `caret_x` (width `caret_w`) inside a field `width` wide showing
/// text `text_w` wide, starting from the current `scroll`. Never scrolls past the text or before its start.
pub fn scroll_for_caret(scroll: f32, caret_x: f32, caret_w: f32, width: f32, text_w: f32) -> f32 {
    let max = (text_w + caret_w - width).max(0.0);
    // At most the caret's x (it must not be left of the view), at least what shows its right edge.
    let scroll = scroll.min(caret_x).max(caret_x + caret_w - width);
    scroll.max(0.0).min(max)
}
