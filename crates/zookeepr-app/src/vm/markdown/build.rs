//! From the events of `pulldown-cmark` to blocks, one after the other: what a block stands in goes along as a list, so
//! that nothing here or later calls itself for something nested.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use pulldown_cmark::utils::TextMergeWithOffset;
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use super::flow::{Flow, lowered, raised};
use super::table::Building;
use super::{
    Alert, Align, BLOCKS_MAX, Block, CODE_LINES, Code, DEPTH_MAX, Frame, Kind, Length, Marker, PIECE_MAX, Page,
    Picture, web,
};
use crate::vm::drawn::columns;

const TOO_DEEP: &str = "its lists and quotes are nested too deep";
const TOO_MANY: &str = "it has too many parts to be laid out";
const TOO_WIDE: &str = "a row of a table in it is too long to be laid out";
const CELLS: &str = "its tables have more than 100,000 cells";
const TOO_LONG: &str = "it took too long to read";
/// Events between two looks at the time.
const LOOK: usize = 4_096;
/// A longer address leads nowhere.
const LINK_MAX: usize = 4_096;
/// The columns of a table, and the pictures of a block.
const COLUMNS_MAX: usize = 128;
const PICTURES_MAX: usize = 256;

mod rows;
mod tags;

type Read<'a> = (Event<'a>, Range<usize>);

/// A footnote: its name, its events until they are read after everything else, and whether a text has it.
struct Note<'a> {
    name: String,
    events: Vec<Read<'a>>,
}

/// What an element of HTML that holds blocks says about them.
struct Held {
    name: String,
    align: Option<Align>,
}

/// Where a list or a quote began: what is open inside of it ends with it.
struct Level {
    held: usize,
    /// It is in a table, not the other way round.
    table: bool,
}

struct List {
    id: u32,
    /// The number of the next item, `None` without numbers.
    next: Option<u64>,
    html: bool,
}

struct Builder<'a> {
    page: Page,
    /// Where each line of the source begins.
    lines: Vec<u32>,
    line: u32,
    within: Vec<Frame>,
    shared: Arc<[Frame]>,
    levels: Vec<Level>,
    lists: Vec<List>,
    ids: u32,
    marker: Option<Marker>,
    /// The text is of a paragraph of its own: in a list, there are empty lines between the items.
    loose: bool,
    flow: Flow,
    /// Names that lead to the next block.
    anchors: Vec<String>,
    /// How often a heading had each name.
    slugs: HashMap<String, u32>,
    heading: Option<u8>,
    table: Option<Building>,
    /// A Markdown table in a cell of an HTML one: its cells are text.
    nested: bool,
    cells: usize,
    code: Option<(Option<String>, String)>,
    /// The alternative text of a picture, and what it is of.
    image: Option<(String, String, u32)>,
    /// The HTML of a block, whose tags may go over several lines.
    html: Option<String>,
    /// The element whose content is no text.
    silent: Option<String>,
    held: Vec<Held>,
    /// The alignment of an HTML paragraph or heading.
    align: Option<Align>,
    /// The picture `<source>` offers for a dark page.
    dark: Option<String>,
    raised: u32,
    lowered: u32,
    notes: Vec<Note<'a>>,
    /// Their places by their names.
    named: HashMap<String, usize>,
}

/// A page of the diagram `text` alone.
pub(super) fn diagram(text: &str) -> Result<Page, &'static str> {
    let mut builder = Builder::new(text);
    builder.push_code(Some(super::diagrams::LANGUAGE.to_owned()), text)?;
    let mut page = builder.page;
    page.alone = true;
    for (at, block) in page.blocks.iter_mut().enumerate() {
        // No fence stands before it.
        block.line -= u32::from(at > 0);
        block.align = Align::Center;
    }
    Ok(page)
}

pub(super) fn page(text: &str, late: &dyn Fn() -> bool) -> Result<Page, &'static str> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_GFM;
    let mut builder = Builder::new(text);
    let mut events = TextMergeWithOffset::new(Parser::new_ext(text, options).into_offset_iter());
    let mut count = 0;
    while let Some((event, range)) = events.next() {
        count += 1;
        if count % LOOK == 0 && late() {
            return Err(TOO_LONG);
        }
        if let Event::Start(Tag::FootnoteDefinition(name)) = &event {
            // It stands at the end of the page.
            let note = builder.note(name);
            let inside = events
                .by_ref()
                .take_while(|(event, _)| !matches!(event, Event::End(TagEnd::FootnoteDefinition)));
            // Of two with one name the first counts.
            let inside: Vec<Read<'_>> = inside.collect();
            if builder.notes[note].events.is_empty() {
                builder.notes[note].events = inside;
            }
            continue;
        }
        builder.read(event, &range)?;
    }
    builder.end(late)
}

fn align(of: Alignment) -> Align {
    match of {
        Alignment::None | Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

/// The name GitHub gives the heading `text`.
fn slug(text: &str) -> String {
    let mut name = String::with_capacity(text.len());
    for c in text.trim().chars() {
        match c {
            ' ' | '\n' => name.push('-'),
            '-' | '_' => name.push(c),
            c if c.is_alphanumeric() => name.extend(c.to_lowercase()),
            _ => {}
        }
    }
    name
}

/// What a picture is called that has no text: the end of its address.
fn called(src: &str) -> &str {
    let path = src.split(['?', '#']).next().unwrap_or(src);
    path.rsplit('/').find(|part| !part.is_empty()).unwrap_or("picture")
}

impl<'a> Builder<'a> {
    fn new(text: &str) -> Builder<'a> {
        let ends = text.bytes().enumerate().filter(|(_, byte)| *byte == b'\n');
        Builder {
            page: Page::default(),
            lines: std::iter::once(0).chain(ends.map(|(at, _)| at as u32 + 1)).collect(),
            line: 1,
            within: Vec::new(),
            shared: Arc::from([]),
            levels: Vec::new(),
            lists: Vec::new(),
            ids: 0,
            marker: None,
            loose: false,
            flow: Flow::default(),
            anchors: Vec::new(),
            slugs: HashMap::new(),
            heading: None,
            table: None,
            nested: false,
            cells: 0,
            code: None,
            image: None,
            html: None,
            silent: None,
            held: Vec::new(),
            align: None,
            dark: None,
            raised: 0,
            lowered: 0,
            notes: Vec::new(),
            named: HashMap::new(),
        }
    }

    fn id(&mut self) -> u32 {
        self.ids += 1;
        self.ids
    }

    /// The place of the footnote `name`, which is its number less one.
    fn note(&mut self, name: &str) -> usize {
        if let Some(known) = self.named.get(name) {
            return *known;
        }
        self.notes.push(Note {
            name: name.to_owned(),
            events: Vec::new(),
        });
        self.named.insert(name.to_owned(), self.notes.len() - 1);
        self.notes.len() - 1
    }

    fn read(&mut self, event: Event<'a>, range: &Range<usize>) -> Result<(), &'static str> {
        if self.flow.text.is_empty() {
            self.line = self.lines.partition_point(|start| *start as usize <= range.start) as u32;
        }
        match event {
            Event::Start(tag) => self.start(tag)?,
            Event::End(tag) => self.close(tag)?,
            Event::Text(text) => self.text(&text),
            Event::Code(code) => {
                if let Some((alt, ..)) = &mut self.image {
                    alt.push_str(&code);
                } else {
                    self.flow.pad();
                    self.flow.open.code += 1;
                    self.flow.push(&code, None);
                    self.flow.open.code -= 1;
                    self.flow.pad();
                }
            }
            Event::Html(text) => match &mut self.html {
                Some(html) => html.push_str(&text),
                None => self.html(&text)?,
            },
            Event::InlineHtml(text) => self.html(&text)?,
            Event::FootnoteReference(name) => {
                let note = self.note(&name);
                self.anchors.push(format!("fnref-{name}"));
                let link = self.link(&format!("#fn-{name}"));
                self.flow
                    .push(&raised(&(note + 1).to_string()).unwrap_or_default(), link);
            }
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => self.flow.break_line(),
            Event::Rule => self.rule()?,
            Event::TaskListMarker(done) => self.marker = Some(Marker::Task(done)),
            Event::InlineMath(text) | Event::DisplayMath(text) => self.text(&text),
        }
        Ok(())
    }

    fn start(&mut self, tag: Tag<'a>) -> Result<(), &'static str> {
        match tag {
            Tag::Paragraph => {
                self.flush()?;
                self.loose = true;
            }
            Tag::Heading { level, .. } => {
                self.flush()?;
                self.heading = Some(level as u8);
            }
            Tag::BlockQuote(kind) => {
                self.flush()?;
                let alert = kind.map(|kind| match kind {
                    BlockQuoteKind::Note => Alert::Note,
                    BlockQuoteKind::Tip => Alert::Tip,
                    BlockQuoteKind::Important => Alert::Important,
                    BlockQuoteKind::Warning => Alert::Warning,
                    BlockQuoteKind::Caution => Alert::Caution,
                });
                let id = self.id();
                self.enter(Frame::Quote(id, alert))?;
                if let Some(alert) = alert.filter(|_| !self.in_cell()) {
                    let mut name = Flow::default();
                    name.push(&format!("{alert:?}"), None);
                    self.push(Kind::Alert(alert), name)?;
                }
            }
            Tag::CodeBlock(kind) => {
                self.flush()?;
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let end = info.find(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | ':'));
                        info[..end.unwrap_or(info.len())].to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((Some(language), String::new()));
            }
            Tag::MetadataBlock(_) => self.code = Some((None, String::new())),
            Tag::HtmlBlock => {
                self.flush()?;
                self.html = Some(String::new());
            }
            Tag::List(first) => {
                self.flush()?;
                let id = self.id();
                self.lists.push(List {
                    id,
                    next: first,
                    html: false,
                });
            }
            Tag::Item => {
                self.item()?;
                let id = self.lists.last().map_or(0, |list| list.id);
                self.enter(Frame::Item(id))?;
            }
            Tag::Table(aligns) => {
                self.flush()?;
                self.nested = self.table.is_some();
                self.open_table(false, aligns.into_iter().map(align))?;
            }
            Tag::TableHead | Tag::TableRow | Tag::TableCell if self.nested => self.text(" "),
            Tag::TableHead => self.open_row(true),
            Tag::TableRow => self.open_row(false),
            Tag::TableCell => self.open_cell(None)?,
            Tag::Emphasis => self.flow.open.italic += 1,
            Tag::Strong => self.flow.open.bold += 1,
            Tag::Strikethrough => self.flow.open.strike += 1,
            Tag::Link { dest_url, .. } => {
                let link = self.link(&dest_url);
                self.flow.links.push(link);
            }
            Tag::Image { dest_url, .. } => match &mut self.image {
                Some((_, _, deep)) => *deep += 1,
                None => self.image = Some((String::new(), dest_url.into_string(), 0)),
            },
            Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript => {}
        }
        Ok(())
    }

    fn close(&mut self, tag: TagEnd) -> Result<(), &'static str> {
        let less = |count: &mut u32| *count = count.saturating_sub(1);
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) => {
                self.end_html()?;
                self.flush()?;
                (self.loose, self.heading) = (false, None);
            }
            TagEnd::BlockQuote(_) => self.leave()?,
            TagEnd::Item => {
                self.end_html()?;
                self.flush()?;
                if self.marker.is_some() && !self.in_cell() {
                    self.push(Kind::Text, Flow::default())?;
                }
                self.leave()?;
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                if let Some((language, code)) = self.code.take() {
                    self.push_code(language, &code)?;
                }
            }
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html.take() {
                    self.html(&html)?;
                    self.end_html()?;
                    self.flush()?;
                    (self.align, self.heading) = (None, None);
                }
            }
            TagEnd::Table | TagEnd::TableHead | TagEnd::TableRow | TagEnd::TableCell if self.nested => {
                if tag == TagEnd::Table {
                    self.nested = false;
                }
                if matches!(tag, TagEnd::TableRow | TagEnd::TableHead) {
                    self.flow.break_line();
                }
            }
            TagEnd::Table => self.close_table()?,
            TagEnd::TableHead | TagEnd::TableRow => self.close_row()?,
            TagEnd::TableCell => self.close_cell(),
            TagEnd::Emphasis => less(&mut self.flow.open.italic),
            TagEnd::Strong => less(&mut self.flow.open.bold),
            TagEnd::Strikethrough => less(&mut self.flow.open.strike),
            TagEnd::Link => {
                self.flow.links.pop();
            }
            TagEnd::Image => match &mut self.image {
                Some((_, _, deep)) if *deep > 0 => *deep -= 1,
                _ => {
                    if let Some((alt, src, _)) = self.image.take() {
                        self.picture(&src, &alt, None, None);
                    }
                }
            },
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Superscript
            | TagEnd::Subscript => {}
        }
        Ok(())
    }

    // Text.

    fn text(&mut self, text: &str) {
        if self.silent.is_some() {
            return;
        }
        if let Some((_, code)) = &mut self.code {
            code.push_str(text);
        } else if let Some((alt, ..)) = &mut self.image {
            alt.push_str(text);
        } else if self.raised + self.lowered > 0
            && let Some(small) = if self.raised > 0 { raised(text) } else { lowered(text) }
        {
            self.flow.push(&small, None);
        } else if self.flow.links.is_empty() && self.flow.open.code == 0 {
            let mut from = 0;
            for address in web::addresses(text) {
                self.flow.push(&text[from..address.start], None);
                let link = self.link(&text[address.clone()]);
                self.flow.push(&text[address.clone()], link);
                from = address.end;
            }
            self.flow.push(&text[from..], None);
        } else {
            self.flow.push(text, None);
        }
    }

    fn rule(&mut self) -> Result<(), &'static str> {
        self.flush()?;
        if self.in_cell() {
            return Ok(());
        }
        self.push(Kind::Rule, Flow::default())
    }

    fn in_cell(&self) -> bool {
        self.table.as_ref().is_some_and(|table| table.open.is_some())
    }

    fn link(&mut self, to: &str) -> Option<u32> {
        let to = to.trim();
        if to.is_empty() || to.len() > LINK_MAX {
            return None;
        }
        // Many in a row lead to the same place, as those of a table.
        if self.page.links.last().is_none_or(|last| **last != *to) {
            self.page.links.push(to.into());
        }
        Some(self.page.links.len() as u32 - 1)
    }

    fn picture(&mut self, src: &str, alt: &str, width: Option<Length>, height: Option<Length>) {
        let src = src.trim();
        // GitHub shows the one made for the page's own colours.
        if src.ends_with("#gh-light-mode-only") {
            return;
        }
        let src = src.strip_suffix("#gh-dark-mode-only").unwrap_or(src);
        let local = !src.is_empty() && !web::is_web(src) && web::scheme(src).is_none();
        if local {
            let link = self.flow.link();
            self.flow.picture(Picture {
                src: src.into(),
                alt: alt.trim().into(),
                width,
                height,
                link,
            });
            return;
        }
        let name = match alt.trim() {
            "" if web::is_web(src) => called(src),
            alt => alt,
        };
        let link = match self.flow.links.is_empty() && web::is_web(src) {
            true => self.link(src),
            false => None,
        };
        self.flow.push(name, link);
    }

    // Blocks.

    /// An item of the innermost list begins.
    fn item(&mut self) -> Result<(), &'static str> {
        self.flush()?;
        let deep = self.lists.len().saturating_sub(1).min(9) as u8;
        let marker = match self.lists.last_mut() {
            Some(List { next: Some(number), .. }) => {
                *number += 1;
                Marker::Number(*number - 1)
            }
            _ => Marker::Bullet(deep),
        };
        if self.in_cell() {
            match marker {
                Marker::Number(number) => self.flow.push(&format!("{number}. "), None),
                _ => self.flow.push("• ", None),
            }
        } else {
            self.marker = Some(marker);
        }
        Ok(())
    }

    /// Ends what HTML left open in a Markdown block.
    fn end_html(&mut self) -> Result<(), &'static str> {
        if let Some((language, code)) = self.code.take() {
            self.push_code(language, &code)?;
        }
        while self.lists.last().is_some_and(|list| list.html) {
            self.leave()?;
            self.lists.pop();
        }
        Ok(())
    }

    fn enter(&mut self, frame: Frame) -> Result<(), &'static str> {
        if self.within.len() >= DEPTH_MAX {
            return Err(TOO_DEEP);
        }
        self.levels.push(Level {
            held: self.held.len(),
            table: self.table.is_some(),
        });
        self.within.push(frame);
        self.shared = self.within.as_slice().into();
        Ok(())
    }

    fn leave(&mut self) -> Result<(), &'static str> {
        let level = self.levels.pop();
        if level.as_ref().is_some_and(|level| !level.table) {
            self.close_table()?;
        }
        self.flush()?;
        if let Some(level) = level {
            self.held.truncate(level.held);
        }
        self.marker = None;
        self.within.pop();
        self.shared = self.within.as_slice().into();
        Ok(())
    }

    /// What was gathered becomes a block; in a cell the text goes on in its next line.
    fn flush(&mut self) -> Result<(), &'static str> {
        if self.in_cell() {
            if !self.flow.text.ends_with('\t') {
                self.flow.break_line();
            }
            return Ok(());
        }
        let flow = match self.of_cells() {
            0 => self.flow.take(),
            // The text of the cells before stays: it is of their row.
            cells => {
                let mut between = self.flow.split(cells);
                (self.flow.open, self.flow.links) = Default::default();
                between.take()
            }
        };
        (self.raised, self.lowered, self.silent) = (0, 0, None);
        if flow.is_empty() {
            return Ok(());
        }
        let kind = self.heading.map_or(Kind::Text, Kind::Heading);
        if let Kind::Heading(_) = kind {
            let slug = slug(&flow.text);
            let before = self.slugs.entry(slug.clone()).or_default();
            self.anchors.push(match *before {
                0 => slug,
                before => format!("{slug}-{before}"),
            });
            *before += 1;
        }
        self.push(kind, flow)
    }

    fn push(&mut self, kind: Kind, mut flow: Flow) -> Result<(), &'static str> {
        let at = self.page.blocks.len();
        for name in self.anchors.drain(..) {
            self.page.anchors.entry(name).or_insert(at as u32);
        }
        let held = self.held.iter().rev().find_map(|held| held.align);
        let align = self.align.or(held).unwrap_or_default();
        let tight = !self.lists.is_empty() && !self.loose;
        let mut joined = false;
        loop {
            let rest = (flow.text.len() > PIECE_MAX && !matches!(kind, Kind::Row { .. })).then(|| {
                let end = flow.text.floor_char_boundary(PIECE_MAX);
                let at = flow.text[..end].rfind([' ', '\n']).map_or(end, |at| at + 1);
                flow.split(at)
            });
            if !matches!(kind, Kind::Row { .. }) {
                flow = flow.take();
            }
            if self.page.blocks.len() >= BLOCKS_MAX || flow.pictures.len() > PICTURES_MAX {
                return Err(TOO_MANY);
            }
            let block = Block {
                kind,
                within: Arc::clone(&self.shared),
                marker: self.marker.take(),
                align,
                joined,
                tight,
                text: flow.text.into(),
                spans: flow.spans,
                pictures: flow.pictures,
                cells: Vec::new(),
                line: self.line,
                hash: 0,
            };
            self.page.blocks.push(block);
            let Some(rest) = rest else { return Ok(()) };
            (flow, joined) = (rest, true);
        }
    }

    fn push_code(&mut self, language: Option<String>, code: &str) -> Result<(), &'static str> {
        if self.in_cell() {
            for line in code.lines() {
                self.flow.open.code += 1;
                self.flow.push(line, None);
                self.flow.open.code -= 1;
                self.flow.break_line();
            }
            return Ok(());
        }
        let first = self.page.blocks.len();
        let number = self.page.codes.len() as u32;
        let code = code.strip_suffix('\n').unwrap_or(code);
        let mut lines = code
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .peekable();
        let (mut from, mut wide) = (0, 0);
        while lines.peek().is_some() {
            let some: Vec<&str> = lines.by_ref().take(CODE_LINES).collect();
            wide = some.iter().map(|line| columns(line)).max().unwrap_or(0).max(wide);
            let last = lines.peek().is_none();
            let kind = match language {
                Some(_) => Kind::Code {
                    code: number,
                    from,
                    last,
                },
                None => Kind::Meta { from, last },
            };
            self.push(kind, Flow::default())?;
            if let Some(block) = self.page.blocks.last_mut() {
                block.text = some.join("\n").into();
                (block.joined, block.align) = (from > 0, Align::Left);
                block.line += if from > 0 { from + 1 } else { 0 };
            }
            from += some.len() as u32;
        }
        if let Some(language) = language {
            self.page.codes.push(Code {
                blocks: first as u32..self.page.blocks.len() as u32,
                language,
                columns: wide,
            });
        }
        Ok(())
    }

    // The end.

    fn end(mut self, late: &dyn Fn() -> bool) -> Result<Page, &'static str> {
        self.close_table()?;
        self.flush()?;
        while !self.within.is_empty() {
            self.leave()?;
        }
        (self.held, self.lists) = (Vec::new(), Vec::new());
        // A note may name others.
        let mut at = 0;
        let mut first = true;
        while at < self.notes.len() {
            let events = std::mem::take(&mut self.notes[at].events);
            let name = self.notes[at].name.clone();
            at += 1;
            if events.is_empty() {
                continue;
            }
            if std::mem::take(&mut first) {
                self.push(Kind::Notes, Flow::default())?;
            }
            if late() {
                return Err(TOO_LONG);
            }
            let id = self.id();
            self.enter(Frame::Item(id))?;
            self.marker = Some(Marker::Number(at as u64));
            self.anchors.push(format!("fn-{name}"));
            for (event, range) in events {
                self.read(event, &range)?;
            }
            self.flush()?;
            self.leave()?;
            self.back(&name);
        }
        let blocks = std::mem::take(&mut self.page.blocks);
        self.page.blocks = blocks.into_iter().map(Block::sealed).collect();
        Ok(self.page)
    }

    /// At the end of the footnote `name`: the way back to where it was named.
    fn back(&mut self, name: &str) {
        let to = format!("fnref-{name}");
        if !self.page.anchors.contains_key(&to) {
            return;
        }
        let link = self.link(&format!("#{to}"));
        if let Some(block) = self.page.blocks.last_mut().filter(|block| block.kind == Kind::Text) {
            let from = block.text.len() as u32 + 1;
            block.text = format!("{} ↩", block.text).into();
            block.spans.push(super::Span {
                range: from..block.text.len() as u32,
                style: super::Style::default(),
                link,
            });
        }
    }
}
