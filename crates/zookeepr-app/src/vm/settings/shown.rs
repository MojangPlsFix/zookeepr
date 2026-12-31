//! What of the settings page is in view (AC-CONFIG-15, AC-CONFIG-16): the rows of one category, or those a search finds
//! in all of them, and where the keys move the focus there.

use std::collections::BTreeSet;

use super::catalog::{CONFIG_OPEN, SERVER_ADD};
use super::sheet::Kind;
use super::{Act, Cell, HIDDEN, Look, Page, Row, Section, Step};
use crate::vm::filter;

/// The search field's element id.
pub const SEARCH_ID: &str = "settings.search";
/// `copy.settings_search`.
pub const SEARCH_PLACEHOLDER: &str = "Search settings";

/// The element id of the category `title` in the list.
pub fn category_id(title: &str) -> String {
    format!("settings.category:{title}")
}

/// Whether one of `a` and `b` is a list and the other an entry of it, as the environments are.
fn related(a: &Row, b: &Row) -> bool {
    let holds = |list: &Row, row: &Row| row.id.strip_prefix(&list.id).is_some_and(|rest| rest.starts_with(':'));
    holds(a, b) || holds(b, a)
}

pub struct Shown {
    page: Page,
    /// The category chosen last; a search leaves it as it is.
    category: &'static str,
    /// The search field's text.
    query: String,
    /// The ids of the rows it found. A row stays when a change made on it takes the text out of it.
    found: BTreeSet<String>,
}

impl Shown {
    /// Starts at the category `last` shown. A key with a problem comes first, and with a broken file the category that
    /// leads to it.
    pub fn new(page: Page, last: Option<&'static str>) -> Shown {
        let first = page.sections.first().map_or("", |section| section.title);
        let wrong = |section: &&Section| section.rows.iter().any(|row| row.problem.is_some());
        let wrong: Vec<&'static str> = page.sections.iter().filter(wrong).map(|s| s.title).collect();
        let category = match last {
            _ if page.broken.is_some() => first,
            Some(last) if wrong.is_empty() || wrong.contains(&last) => last,
            _ => wrong.first().copied().unwrap_or(first),
        };
        Shown {
            page,
            category,
            query: String::new(),
            found: BTreeSet::new(),
        }
    }

    /// The lines of a category's sheet, behind its rows.
    pub const SHEET_LINES: usize = 3;

    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn category(&self) -> &'static str {
        self.category
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether the rows are what a search finds.
    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Whether the category `title` is the one in view.
    pub fn is_chosen(&self, title: &str) -> bool {
        !self.searching() && self.category == title
    }

    /// The page as the file is now. A problem it did not have before comes into view, unless the user is `busy` with a
    /// control. True when other rows are in view for that.
    pub fn set_page(&mut self, page: Page, busy: bool) -> bool {
        let before = std::mem::replace(&mut self.page, page);
        self.find();
        let known = |row: &Row| before.rows().any(|b| b.id == row.id && b.problem == row.problem);
        let new: Vec<&Row> = self
            .page
            .rows()
            .filter(|row| row.problem.is_some() && !known(row))
            .collect();
        if busy || new.iter().any(|row| self.holds(&row.id)) {
            return false;
        }
        let first = new.first().map(|row| row.id.clone());
        first.is_some_and(|id| self.reveal(&id))
    }

    /// Shows the category `title` in place of what was in view.
    pub fn choose(&mut self, title: &'static str) {
        self.category = title;
        self.query.clear();
        self.found.clear();
    }

    /// Shows what `text` finds, or with none the category again.
    pub fn search(&mut self, text: &str) {
        text.clone_into(&mut self.query);
        self.found.clear();
        self.find();
    }

    /// Brings the row `id` into view with its category; false when it is there already, or on no category.
    pub fn reveal(&mut self, id: &str) -> bool {
        if self.holds(id) {
            return false;
        }
        let holds = |section: &&Section| section.rows.iter().any(|row| row.holds(id));
        let Some(title) = self.page.sections.iter().find(holds).map(|s| s.title) else {
            return false;
        };
        self.choose(title);
        true
    }

    /// Adds the rows the query finds, as the project filter does, by title, explanation, category, group, shortcut, what an
    /// action's button says and what a select box offers.
    fn find(&mut self) {
        let query = self.query.trim();
        let hit = |text: &str| filter::find(text, query).is_some();
        let named = |row: &Row| {
            let buttons = row.cells.iter().filter(|cell| cell.look == Look::Action);
            let mut texts = [&row.about, &row.keys]
                .into_iter()
                .flatten()
                .chain(buttons.map(|cell| &cell.label));
            let offers = |cell: &Cell| match &cell.act {
                Some(Act::Select(choices)) => choices.iter().any(|choice| hit(&choice.label)),
                _ => false,
            };
            hit(&row.title) || row.group.is_some_and(hit) || texts.any(|text| hit(text)) || row.cells.iter().any(offers)
        };
        for section in &self.page.sections {
            let whole = hit(section.title);
            let found = section.rows.iter().filter(|row| {
                whole || named(row) || section.rows.iter().any(|other| related(row, other) && named(other))
            });
            self.found.extend(found.map(|row| row.id.clone()));
        }
    }

    /// The categories in view, each with its rows.
    pub fn sections(&self) -> Vec<(&Section, Vec<&Row>)> {
        let searching = self.searching();
        let in_view = |row: &&Row| !searching || self.found.contains(&row.id);
        let sections = self.page.sections.iter();
        sections
            .filter(|section| searching || section.title == self.category)
            .map(|section| (section, section.rows.iter().filter(in_view).collect::<Vec<_>>()))
            .filter(|(section, rows)| {
                // A list without rows of its own is found by its name.
                let named = !searching || filter::find(section.title, self.query.trim()).is_some();
                !rows.is_empty() || section.sheet.is_some() && named
            })
            .collect()
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.sections().into_iter().flat_map(|(_, rows)| rows)
    }

    fn holds(&self, id: &str) -> bool {
        self.rows().any(|row| row.holds(id))
    }

    /// The first row in view whose key has a problem.
    pub fn problem(&self) -> Option<&str> {
        let mut rows = self.rows();
        rows.find(|row| row.problem.is_some()).map(|row| row.id.as_str())
    }

    /// The place in the list of the row that is `wanted`, each category's heading being a line of it too.
    pub fn place(&self, wanted: impl Fn(&Row) -> bool) -> Option<usize> {
        let sections = self.sections().into_iter();
        let mut lines = sections.flat_map(|(section, rows)| {
            let sheet = std::iter::repeat_n(None, Self::sheet_lines(section));
            std::iter::once(None).chain(rows.into_iter().map(Some)).chain(sheet)
        });
        lines.position(|row| row.is_some_and(&wanted))
    }

    /// How many lines the list has, `No matches` being one; in a narrow page the version follows them.
    pub fn lines_in_view(&self) -> usize {
        let sections = self.sections();
        let lines = sections
            .iter()
            .map(|(section, rows)| rows.len() + 1 + Self::sheet_lines(section));
        lines.sum::<usize>().max(1)
    }

    fn sheet_lines(section: &Section) -> usize {
        if section.sheet.is_some() { Self::SHEET_LINES } else { 0 }
    }

    /// The place in the list of the first line of the sheet `kind`, where it is in view.
    pub fn sheet_place(&self, kind: Kind) -> Option<usize> {
        let mut place = 0;
        for (section, rows) in self.sections() {
            place += rows.len() + 1;
            if section.sheet == Some(kind) {
                return Some(place);
            }
            place += Self::sheet_lines(section);
        }
        None
    }

    /// The rows' focus stops, line by line.
    fn lines(&self) -> Vec<Vec<&Cell>> {
        let lines = self.rows().map(|row| row.stops().collect());
        lines.filter(|line: &Vec<&Cell>| !line.is_empty()).collect()
    }

    /// The controls that can be used now, in Tab order.
    pub fn controls(&self) -> impl Iterator<Item = &str> {
        let rows = self.lines().into_iter().flatten();
        let cells = rows.chain([&self.page.foot.cell, &self.page.close]);
        cells.map(|cell| cell.id.as_str())
    }

    /// Every focus stop's element id, in Tab order. The list of categories is one, which is at the last one chosen.
    pub fn stops(&self) -> Vec<String> {
        let head = [SEARCH_ID.to_owned(), category_id(self.category)];
        head.into_iter().chain(self.controls().map(str::to_owned)).collect()
    }

    /// The first control of the first row that has one; over a broken file the one that opens it.
    pub fn first_control(&self) -> Option<&str> {
        let mut cells = self.rows().flat_map(Row::stops);
        let opens = |cell: &&Cell| cell.act == Some(Act::Run(CONFIG_OPEN));
        let mends = self.page.broken.as_ref().and_then(|_| cells.find(opens));
        let first = mends.or_else(|| self.rows().find_map(|row| row.stops().next()));
        first.map(|cell| cell.id.as_str())
    }

    /// The stop that takes the focus of the vanished `stop` (a pressed Reset): the first of its row, or of the next
    /// row that has one. For a server that is gone it is the row that adds one.
    pub fn stand_in(&self, stop: &str) -> Option<&str> {
        let id = stop.split_once(':').map_or("", |(_, id)| id);
        // The row of a distro or a server is an entry of its list.
        let entry = |row: &Row| {
            let of = |list: &str| row.id.strip_prefix(list).and_then(|rest| rest.strip_prefix(':')) == Some(id);
            of(HIDDEN) || of(SERVER_ADD)
        };
        let from = |own: &dyn Fn(&Row) -> bool| {
            let mut rows = self.rows().skip_while(|row| !own(row));
            rows.find_map(|row| row.stops().next())
        };
        from(&|row| row.holds(id) || entry(row))
            .or_else(|| from(&|row| stop.starts_with("settings.server.") && row.id == SERVER_ADD))
            .map(|cell| cell.id.as_str())
            .or_else(|| self.first_control())
    }

    /// Where `key` moves the focus from `stop` among the rows: up and down by line, left and right within one.
    pub fn moved(&self, stop: &str, key: Step) -> Option<&str> {
        let lines = self.lines();
        let (line, at) = lines
            .iter()
            .enumerate()
            .find_map(|(i, line)| Some((i, line.iter().position(|cell| cell.id == stop)?)))?;
        let to = match key {
            Step::Up => lines[line.checked_sub(1)?].first(),
            Step::Down => lines.get(line + 1)?.first(),
            Step::Left => lines[line].get(at.checked_sub(1)?),
            Step::Right => lines[line].get(at + 1),
            Step::First => lines.first()?.first(),
            Step::Last => lines.last()?.first(),
        };
        to.map(|cell| cell.id.as_str())
    }

    /// The category `key` goes to from the last one chosen. The list may wrap, so left and right are up and down.
    pub fn next_category(&self, key: Step) -> Option<&'static str> {
        let sections = &self.page.sections;
        let at = sections.iter().position(|section| section.title == self.category)?;
        let to = match key {
            Step::Up | Step::Left => sections.get(at.checked_sub(1)?),
            Step::Down | Step::Right => sections.get(at + 1),
            Step::First => sections.first(),
            Step::Last => sections.last(),
        };
        to.map(|section| section.title)
    }
}
