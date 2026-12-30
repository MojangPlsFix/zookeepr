//! A Markdown text as GitHub reads it, made into blocks that are drawn one below the other. Slow for a large one: read it
//! on a background thread. It knows nothing of files: whoever draws it says what a link and a picture lead to.
//!
//! The text may be anybody's. Nothing in it runs and nothing is loaded; past a limit it is not read at all
//! ([`read`]), and no block nests another, so none of its depth is on a stack.

use std::collections::HashMap;
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::sync::Arc;

use crate::vm::syntax::{CODE_MAX, Ink, Syntax, weight};

mod build;
pub mod diagrams;
mod flow;
mod html;
pub mod table;
pub mod view;
mod web;

/// Headings, quotes and lists inside of each other.
const DEPTH_MAX: usize = 40;
const BLOCKS_MAX: usize = 200_000;
/// The cells of all tables.
const CELLS_MAX: usize = 100_000;
/// The bytes of a table's row: it is laid out at once.
const ROW_MAX: usize = 64 * 1024;
/// A longer paragraph becomes several without space between them, so that one in sight is laid out in no time.
const PIECE_MAX: usize = 6 * 1024;
/// Lines of code in one block.
const CODE_LINES: usize = 24;

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// A key of the keyboard.
    pub key: bool,
}

/// A part of a block's text that is not plain.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub range: Range<u32>,
    pub style: Style,
    /// Index into [`Page::links`].
    pub link: Option<u32>,
}

/// A length as written over a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Length {
    Px(u32),
    Percent(u32),
}

/// A picture that is not on the web: one there is a link with its alternative text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picture {
    /// As it is written.
    pub src: Arc<str>,
    pub alt: Arc<str>,
    pub width: Option<Length>,
    pub height: Option<Length>,
    pub link: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

/// What a block stands in. The number tells one quote or list from the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Frame {
    Quote(u32, Option<Alert>),
    /// An item of a list, or a footnote.
    Item(u32),
}

/// What stands before the first block of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Marker {
    /// How deep its list is in others.
    Bullet(u8),
    Number(u64),
    Task(bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    /// 1 to 6.
    Heading(u8),
    /// The name over a quote that is an alert.
    Alert(Alert),
    /// Some lines of a block of code; `from` is the number of the first of them.
    Code {
        code: u32,
        from: u32,
        last: bool,
    },
    /// The same of the front matter.
    Meta {
        from: u32,
        last: bool,
    },
    /// A row of a table; [`Block::cells`] says where its cells are.
    Row {
        table: u32,
        head: bool,
        last: bool,
    },
    Rule,
    /// The line over the footnotes.
    Notes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub within: Arc<[Frame]>,
    pub marker: Option<Marker>,
    pub align: Align,
    /// It goes on from the block before: no space between them.
    pub joined: bool,
    /// Of a list without empty lines between its items.
    pub tight: bool,
    /// Its text; that of cells one after the other with a tab between them.
    pub text: Arc<str>,
    pub spans: Vec<Span>,
    /// The pictures, each with the byte it stands before.
    pub pictures: Vec<(u32, Picture)>,
    pub cells: Vec<Range<u32>>,
    /// The line of the source it begins in, from 1.
    pub line: u32,
    /// Two with the same one read and look the same.
    hash: u64,
}

impl Block {
    fn sealed(mut self) -> Block {
        let mut hasher = std::hash::DefaultHasher::new();
        // Which table or code it is may change with what comes before it.
        let kind = match self.kind {
            Kind::Code { from, last, .. } => (0, from, last),
            Kind::Row { head, last, .. } => (1, u32::from(head), last),
            Kind::Heading(level) => (2, u32::from(level), false),
            Kind::Meta { from, last } => (3, from, last),
            Kind::Alert(alert) => (4, alert as u32, false),
            Kind::Text => (5, 0, false),
            Kind::Rule => (6, 0, false),
            Kind::Notes => (7, 0, false),
        };
        (kind, self.within.len(), self.marker, self.align, self.joined).hash(&mut hasher);
        (&self.text, &self.pictures).hash(&mut hasher);
        for span in &self.spans {
            (&span.range, span.style, span.link.is_some()).hash(&mut hasher);
        }
        self.hash = hasher.finish();
        self
    }

    /// Whether it stands right below `before`, without the space between two paragraphs.
    pub fn close_to(&self, before: &Block) -> bool {
        let list = self.within.iter().find(|frame| matches!(frame, Frame::Item(_)));
        self.joined || self.tight && list.is_some_and(|list| before.within.contains(list))
    }

    /// The parts of its text that are laid out for themselves.
    pub fn parts(&self) -> impl Iterator<Item = Range<u32>> + '_ {
        let whole = self.cells.is_empty().then_some(0..self.text.len() as u32);
        self.cells.iter().cloned().chain(whole)
    }
}

/// A column of a table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Column {
    pub align: Align,
    /// The cells that say how wide it is, by block and place in it: the longest ones, the one with the longest word and
    /// some with pictures.
    pub cells: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    /// The block of its first row.
    pub first: u32,
    pub columns: Vec<Column>,
}

/// A block of code: which blocks it is, its language and its widest line in columns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Code {
    pub blocks: Range<u32>,
    pub language: String,
    pub columns: u32,
}

/// The colours of the lines of every code of a page, in their order.
pub type Inks = Vec<Vec<Vec<(Range<u32>, Ink)>>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub blocks: Vec<Block>,
    pub tables: Vec<Table>,
    pub codes: Vec<Code>,
    /// What each link leads to, as it is written.
    pub links: Vec<Arc<str>>,
    /// It is one diagram and no text: it has all of the room.
    pub alone: bool,
    /// The block of each heading, named as GitHub does.
    anchors: HashMap<String, u32>,
}

impl Page {
    /// The block `#name` leads to.
    pub fn anchor(&self, name: &str) -> Option<usize> {
        let found = self
            .anchors
            .get(name)
            .or_else(|| self.anchors.get(&name.to_lowercase()));
        found.map(|at| *at as usize)
    }

    /// The whole text of `code`.
    pub fn text_of(&self, code: &Code) -> String {
        let blocks = &self.blocks[code.blocks.start as usize..code.blocks.end as usize];
        let texts: Vec<&str> = blocks.iter().map(|block| &*block.text).collect();
        texts.join("\n")
    }

    /// The colours of its code, where its language has some.
    pub fn inks(&self) -> Inks {
        let mut size = 0;
        let of = |code: &Code| {
            let blocks = &self.blocks[code.blocks.start as usize..code.blocks.end as usize];
            let lines = blocks.iter().flat_map(|block| block.text.split('\n'));
            size += lines.map(weight).sum::<usize>();
            let syntax = Syntax::of_language(&code.language).filter(|_| size <= CODE_MAX);
            // Each block is whole lines, the last one without its end.
            syntax.map_or_else(Vec::new, |syntax| {
                syntax.inks(blocks.iter().flat_map(|block| block.text.split('\n')))
            })
        };
        self.codes.iter().map(of).collect()
    }
}

/// Reads `text`, or says in a line why it is not shown. `late` is asked now and then whether it took too long.
pub fn read(text: &str, late: &dyn Fn() -> bool) -> Result<Page, &'static str> {
    build::page(unmarked(text), late)
}

/// The diagram `text`, which is a file of its own.
pub fn diagram(text: &str) -> Result<Page, &'static str> {
    build::diagram(unmarked(text))
}

/// `text` without the byte order mark that some editors begin a file with.
pub fn unmarked(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

#[cfg(test)]
mod strange;
#[cfg(test)]
mod tests;
