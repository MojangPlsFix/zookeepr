//! How a file is shown: as its code, or as what the code is for. A kind of file that has more looks than its code is a line in
//! [`Kind`]; what it takes to draw it is asked for with [`Files::undrawn`] and comes back with [`Files::drawn`] or
//! [`Files::tabled`].

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Files, Page};
use crate::vm::files::block::Key;
use crate::vm::files::code::Dress;
use crate::vm::files::doc::Doc;
use crate::vm::files::tree;
use crate::vm::files::view::CodeView;
use crate::vm::markdown;
use crate::vm::markdown::view::View;
use crate::vm::table::Table;
use crate::vm::table::view::TableView;

/// The files that are more than their code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Markdown,
    Svg,
    /// Mermaid's.
    Diagram,
    /// CSV and TSV.
    Table,
    /// A text with a terminal's colour codes, whatever it is called: the same page of lines, in those colours.
    Log,
}

/// What stands on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Code,
    /// Blocks of text, one below the other ([`Shown::text`]).
    Text,
    /// A picture made of the code.
    Drawing,
    /// The pages of a PDF, which has no code.
    Pages,
    /// The cells of the code ([`Shown::table`]).
    Table,
}

/// Lines of a `README` without an ending that are looked at.
const HEAD: u32 = 200;

impl Kind {
    /// The kind of the file `path`, as far as its name and what is known of it (`doc`) say.
    pub fn of(path: &str, doc: Option<&Doc>) -> Option<Kind> {
        let name = tree::name(path).to_ascii_lowercase();
        match name.rsplit_once('.') {
            Some((_, "md" | "markdown")) => Some(Kind::Markdown),
            Some((_, "svg")) => Some(Kind::Svg),
            Some((_, "mmd" | "mermaid")) => Some(Kind::Diagram),
            Some((_, "csv" | "tsv")) => Some(Kind::Table),
            None if name == "readme" => doc.filter(|doc| reads_as_markdown(doc)).map(|_| Kind::Markdown),
            _ => None,
        }
    }

    fn look(self) -> Look {
        match self {
            Kind::Markdown | Kind::Diagram => Look::Text,
            Kind::Svg => Look::Drawing,
            Kind::Table => Look::Table,
            Kind::Log => Look::Code,
        }
    }
}

/// Whether a text that does not say so is Markdown: it has a heading, a block of code or a link of it.
fn reads_as_markdown(doc: &Doc) -> bool {
    let of = |line: &str| {
        let line = markdown::unmarked(line);
        let heading = line.trim_start_matches('#');
        let level = line.len() - heading.len();
        ((1..=6).contains(&level) && heading.starts_with(' ')) || line.starts_with("```") || line.contains("](")
    };
    (0..HEAD.min(doc.lines.len() as u32)).any(|line| of(doc.text(line)))
}

/// What is drawn of the file on the page.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// The kinds he looks at as code.
    pub(super) code: Vec<Kind>,
    /// Something named a line of this file: its code is shown until he turns it or opens another.
    line_named: bool,
    /// What was drawn last, and why it could not be.
    drawn: Option<(Arc<Doc>, Option<String>)>,
    /// What is being drawn.
    drawing: Option<Arc<Doc>>,
    /// A Markdown file, or the one diagram of a file.
    pub text: View,
    /// A CSV or TSV file.
    pub table: TableView,
    /// The file has colour codes, and this is it without them, in their colours.
    pub(super) coloured: bool,
    colours: CodeView,
    /// The file whose colours, and the one whose lines, could not be laid out ([`Files::broke`]).
    plain: Option<Arc<Doc>>,
    unread: Option<Arc<Doc>>,
    /// Where to go once it is drawn.
    line: Option<u32>,
    heading: Option<String>,
    /// Which comparison the changed pictures are of, counted.
    pub(super) comparison: u32,
    /// Changed files whose pictures may be others now.
    pub(super) renewed: Vec<zookeepr_proto::files::ChangeId>,
}

impl Files {
    /// The kinds of files he looks at as code.
    pub fn as_code(&self) -> &[Kind] {
        &self.shown.code
    }

    pub fn set_as_code(&mut self, kinds: &[Kind]) {
        if self.shown.code != kinds {
            self.shown.code = kinds.to_vec();
            self.sync_shows();
        }
    }

    fn file_doc(&self) -> Option<&Arc<Doc>> {
        self.file.blocks.first()?.doc.as_ref()
    }

    /// The kind of the file on the page, when it can be shown as more than its code.
    pub fn kind(&self) -> Option<Kind> {
        match self.page()? {
            // Of an empty, a binary or a deleted one there is a line that says so, whatever it is called.
            Page::File(_) if self.file.blocks.first().is_some_and(|block| block.say.is_some()) => None,
            Page::File(path) => {
                let named = Kind::of(path, self.file_doc().map(|doc| &**doc));
                named.or(self.shown.coloured.then_some(Kind::Log))
            }
            Page::Changes => None,
        }
    }

    /// Whether the lines on the page are those in the colours of their terminal codes.
    fn in_colours(&self) -> bool {
        self.kind() == Some(Kind::Log) && !self.is_code_meant(Kind::Log)
    }

    /// The lines of the file on the page as they are shown.
    pub(super) fn file_view(&self) -> &CodeView {
        match self.in_colours() {
            true => &self.shown.colours,
            false => &self.file,
        }
    }

    pub(super) fn file_view_mut(&mut self) -> &mut CodeView {
        match self.in_colours() {
            true => &mut self.shown.colours,
            false => &mut self.file,
        }
    }

    /// The text of the file on the page was read; `colours`: what its terminal codes make of it.
    pub(super) fn text_read(&mut self, path: &str, doc: Arc<Doc>, colours: Option<(Arc<Doc>, Dress)>) {
        if self.shown.unread.as_ref() == Some(&doc) {
            return;
        }
        let plain = self.shown.plain.as_ref() == Some(&doc);
        if !plain && self.shown.plain.take().is_some() {
            self.file.tell(None);
        }
        self.file.read(Ok(doc));
        let colours = colours.filter(|_| !plain);
        self.shown.coloured = colours.is_some();
        if let Some((clean, dress)) = colours {
            self.shown.colours.show_file(path);
            self.shown.colours.read(Ok(clean));
            // Where its colours alone are others, the view keeps the text it has.
            let shown = self.shown.colours.blocks.first().and_then(|block| block.doc.clone());
            if let Some(shown) = shown {
                self.shown.colours.dress(&Key::Plain(path.to_owned()), &shown, dress);
            }
        }
        if let Some(line) = self.line.take() {
            self.show_file_line(line);
        }
    }

    /// Marks line `line` of the file and goes there.
    pub(super) fn show_file_line(&mut self, line: u32) {
        self.file.show_line(line);
        if self.shown.coloured {
            self.shown.colours.show_line(line);
        }
    }

    /// The comments in the lines in colours are those in the file's.
    pub(super) fn colour_remarks(&mut self) {
        if self.shown.coloured {
            let remarks = self.file.blocks.first().map(|block| block.remarks.clone());
            self.shown.colours.set_remarks(|_| remarks.clone().unwrap_or_default());
        }
    }

    /// Why the file on the page cannot be shown as more. It stands while the file changes, until it can.
    pub fn undrawable(&self) -> Option<&str> {
        self.shown.drawn.as_ref()?.1.as_deref()
    }

    pub fn look(&self) -> Look {
        if self.pages().is_some() {
            return Look::Pages;
        }
        match self.kind() {
            Some(kind) if self.undrawable().is_none() && !self.is_code_meant(kind) => kind.look(),
            _ => Look::Code,
        }
    }

    /// Whether a file of `kind` on the page is to be code.
    fn is_code_meant(&self, kind: Kind) -> bool {
        // Lines in colours are lines: what names one shows it as they are.
        if kind == Kind::Log {
            return self.shown.code.contains(&kind);
        }
        // Where he writes on lines he sees them.
        let writes = self.comments.open().is_some_and(|open| {
            let path = &open.anchor.path;
            self.page() == Some(&Page::File(path.clone()))
        });
        self.shown.line_named || writes || self.shown.code.contains(&kind)
    }

    /// Whether the page has something [`Files::turn_look`] turns.
    pub fn turns(&self) -> bool {
        self.turns_changes() || (self.kind().is_some() && self.undrawable().is_none())
    }

    /// Whether what the page's switch turns is code now.
    pub fn shows_code(&self) -> bool {
        match self.page() {
            Some(Page::Changes) => self.shown.code.contains(&Kind::Svg),
            _ => self
                .kind()
                .is_none_or(|kind| self.undrawable().is_some() || self.is_code_meant(kind)),
        }
    }

    /// Turns between the code and what it is for, which counts for every file of this kind; what he reads stays there.
    pub fn turn_look(&mut self) {
        if self.turns_changes() {
            if self.shown.code.contains(&Kind::Svg) {
                self.shown.code.retain(|kind| *kind != Kind::Svg);
            } else {
                self.shown.code.push(Kind::Svg);
            }
            return self.sync_shows();
        }
        let Some(kind) = self.kind().filter(|_| self.undrawable().is_none()) else {
            return;
        };
        if kind == Kind::Log {
            // The same lines, in another view.
            let line = self.file_view().top_line();
            match self.shown.code.contains(&kind) {
                true => self.shown.code.retain(|other| *other != kind),
                false => self.shown.code.push(kind),
            }
            self.file_view_mut().show_from(line);
        } else if self.is_code_meant(kind) {
            let line = self.file.top_line();
            self.close_writing();
            self.shown.line_named = false;
            self.shown.code.retain(|other| *other != kind);
            self.go_to_line(line);
        } else {
            let line = self.line_read();
            self.shown.code.push(kind);
            if let Some(line) = line {
                self.file.show_from(line);
            }
        }
        self.sync_shows();
    }

    /// The line of the source he reads, where what he looks at is made of its lines.
    fn line_read(&self) -> Option<u32> {
        match self.look() {
            Look::Text => Some(self.shown.text.line()),
            Look::Table => Some(self.shown.table.line()),
            Look::Code | Look::Drawing | Look::Pages => None,
        }
    }

    /// A line of the file is meant: its code is shown, from what he reads now when `here`.
    pub(super) fn name_line(&mut self, here: bool) {
        if let Some(line) = self.line_read().filter(|_| here) {
            self.file.show_line(line);
        }
        self.shown.line_named = matches!(self.page(), Some(Page::File(_)));
    }

    /// Another file comes on the page, or the same once more; `line`: at a line of its code.
    pub(super) fn show_anew(&mut self, same: bool, line: bool) {
        self.shown.line_named = line;
        (self.shown.line, self.shown.heading) = (None, None);
        if !same {
            self.paper = Default::default();
            (self.shown.text, self.shown.drawn, self.shown.drawing) = (View::default(), None, None);
            self.shown.table = TableView::default();
            (self.shown.coloured, self.shown.colours) = (false, CodeView::default());
            (self.shown.plain, self.shown.unread) = (None, None);
        }
    }

    /// Laying out or drawing what is on the page failed, which is a mistake of ours: the file is its text until it changes, and
    /// where that is what failed, a line that says so.
    pub fn broke(&mut self) {
        const WHY: &str = "Shown as code: it cannot be laid out";
        let doc = self.file_doc().cloned();
        match (self.look(), doc) {
            (Look::Text | Look::Table | Look::Drawing, Some(doc)) => {
                (self.shown.text, self.shown.table) = (View::default(), TableView::default());
                (self.shown.drawing, self.shown.drawn) = (None, Some((doc, Some(WHY.to_owned()))));
                self.file.tell(Some(WHY.to_owned()));
            }
            (Look::Code, Some(doc)) if self.in_colours() => {
                (self.shown.coloured, self.shown.colours) = (false, CodeView::default());
                self.shown.plain = Some(doc);
                self.file.tell(Some(WHY.to_owned()));
            }
            (Look::Pages, _) => self.paper_broke(),
            (_, doc) => {
                self.shown.unread = doc;
                if let Some(view) = self.view_mut() {
                    view.give_up("It cannot be laid out");
                }
            }
        }
    }

    /// The heading `name` of the Markdown file on the page comes to the top; once it is drawn, when it is not yet.
    pub fn go_to_heading(&mut self, name: &str) {
        self.shown.heading = Some(name.to_owned());
        if self.is_drawn() {
            self.arrive();
        }
    }

    fn go_to_line(&mut self, line: u32) {
        self.shown.line = Some(line);
        if self.is_drawn() {
            self.arrive();
        }
    }

    /// Whether the file is drawn as it is now, or known not to be.
    pub fn is_drawn(&self) -> bool {
        let drawn = self.shown.drawn.as_ref();
        drawn.is_some_and(|(of, _)| self.file_doc().is_some_and(|doc| Arc::ptr_eq(doc, of)))
    }

    /// Goes where it was to go once it is drawn.
    fn arrive(&mut self) {
        let shown = &mut self.shown;
        if let Some(line) = shown.line.take() {
            shown.text.show_line(line);
            shown.table.show_line(line);
        }
        if let Some(at) = shown.heading.take().and_then(|name| shown.text.page().anchor(&name)) {
            shown.text.show(at);
        }
    }

    /// The file on the page that is to be drawn: the caller does it and gives it to [`Files::drawn`].
    pub fn undrawn(&mut self) -> Option<(Kind, Arc<Doc>)> {
        if self.shown.drawing.is_some() || !self.showing().page || self.is_drawn() {
            return None;
        }
        let drawn = |kind: &Kind| kind.look() != Look::Code && !self.is_code_meant(*kind);
        let kind = self.kind().filter(drawn)?;
        let found = (kind, Arc::clone(self.file_doc()?));
        self.shown.drawing = Some(Arc::clone(&found.1));
        Some(found)
    }

    /// The SVG on the page.
    pub fn svg(&self) -> Option<&Arc<Doc>> {
        self.file_doc().filter(|_| self.kind() == Some(Kind::Svg))
    }

    /// `doc` is drawn, or why it is not; its text when it has one. One that nobody waits for any more changes nothing.
    pub fn drawn(&mut self, doc: &Arc<Doc>, drawn: Result<Option<Arc<markdown::Page>>, String>) {
        let waited = self.shown.drawing.take_if(|of| Arc::ptr_eq(of, doc) || of == doc);
        let here = || self.file_doc().filter(|of| Arc::ptr_eq(of, doc)).cloned();
        let Some(of) = waited.or_else(here) else { return };
        let (page, why) = match drawn {
            Ok(page) => (page, None),
            Err(why) => (None, Some(format!("Shown as code: {why}"))),
        };
        self.shown.drawn = Some((of, why));
        if let Some(page) = page {
            self.shown.text.read(page);
        }
        if self.is_drawn() {
            self.arrive();
        }
        let why = self.undrawable().map(str::to_owned);
        self.file.tell(why);
    }

    /// `doc` is read as the table `table`. One that nobody waits for any more changes nothing.
    pub fn tabled(&mut self, doc: &Arc<Doc>, table: Arc<Table>) {
        let waited = self
            .shown
            .drawing
            .as_ref()
            .is_some_and(|of| Arc::ptr_eq(of, doc) || of == doc);
        if waited || self.file_doc().is_some_and(|of| Arc::ptr_eq(of, doc)) {
            self.shown.table.read(table);
            self.drawn(doc, Ok(None));
        }
    }

    /// The SVG `doc` was drawn, or `why` it was not: of the file on the page, unless `path` is one of its pictures.
    pub fn svg_drawn(&mut self, path: &str, doc: &Arc<Doc>, why: Option<String>) {
        let here = matches!(self.page(), Some(Page::File(of)) if of == path);
        if here && self.kind() == Some(Kind::Svg) {
            self.drawn(doc, why.map_or(Ok(None), Err));
        }
    }

    #[cfg(feature = "ui-test")]
    pub(super) fn is_drawing(&self) -> bool {
        self.shown.drawing.is_some() || !self.pictures.is_empty()
    }
}

#[cfg(test)]
#[path = "shown_tests.rs"]
mod tests;
