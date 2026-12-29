//! The find line of the page: what it looks for, in whatever way the file on the page is shown.

use super::shown::Look;
use super::{Files, Page};
use crate::vm::files::view::Tally;
use crate::vm::needle::Needle;

impl Files {
    /// Whether the page has text to look in: a picture has none, and a PDF is one picture for each page.
    pub fn can_look(&self) -> bool {
        match self.page() {
            Some(Page::Changes) => true,
            Some(Page::File(_)) => self.picture.is_none() && !matches!(self.look(), Look::Drawing | Look::Pages),
            None => false,
        }
    }

    /// Looks for `text` on the page.
    pub fn look_for(&mut self, text: &str) {
        self.needle = Needle::new(text);
        self.pass_needle();
    }

    /// Whether something is looked for.
    pub fn looks(&self) -> bool {
        self.needle.is_some()
    }

    /// The line is closed: the place he went to is selected, so that it is not lost.
    pub fn stop_looking(&mut self) {
        match self.look() {
            Look::Text => self.shown.text.select_hit(),
            Look::Table => self.shown.table.select_hit(),
            Look::Code | Look::Drawing | Look::Pages => {
                if let Some(view) = self.view_mut() {
                    view.select_hit();
                }
            }
        }
        self.look_for("");
    }

    /// What is on the page now looks for it, and nothing else does.
    pub(super) fn pass_needle(&mut self) {
        if !std::mem::replace(&mut self.looking, self.needle.is_some()) && self.needle.is_none() {
            return;
        }
        let needle = self.needle.clone();
        let (page, look) = (self.page.clone(), self.look());
        let of = |shown: bool| needle.as_ref().filter(|_| shown);
        let file = matches!(page, Some(Page::File(_)));
        self.shown.text.look_for(of(file && look == Look::Text));
        self.shown.table.look_for(of(file && look == Look::Table));
        self.changes.look_for(of(page == Some(Page::Changes)));
        if file {
            self.file_view_mut().look_for(of(look == Look::Code));
        }
    }

    /// Goes to the next place, or the one before.
    pub fn step_sought(&mut self, forward: bool) {
        match self.look() {
            Look::Text => self.shown.text.step_hit(forward),
            Look::Table => self.shown.table.step_hit(forward),
            Look::Code | Look::Drawing | Look::Pages => {
                if let Some(view) = self.view_mut() {
                    view.step_hit(forward);
                }
            }
        }
    }

    /// How often it was found.
    pub fn tally(&self) -> Tally {
        let whole = |total, at| Tally {
            total,
            at,
            reading: false,
            more: self.file.tally().more,
        };
        match self.look() {
            Look::Text => {
                let hits = self.shown.text.hits();
                whole(hits.all().len(), hits.at())
            }
            Look::Table => {
                let hits = self.shown.table.hits();
                whole(hits.all().len(), hits.at())
            }
            Look::Code | Look::Drawing | Look::Pages => {
                let mut tally = self.view().map(super::CodeView::tally).unwrap_or_default();
                tally.more |= self.page() == Some(&Page::Changes) && self.list.more();
                tally
            }
        }
    }
}
