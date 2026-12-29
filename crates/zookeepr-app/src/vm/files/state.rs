//! The files and changes of one worktree: what is shown of it, what has to be asked for that, and what the answers do.
//! It decides alone; the window sends what [`Files::take_asks`] returns and gives the answers back.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zookeepr_proto::files::{Against, Bases, ChangeGroup, ChangeId, ChangeKind, FileEntries, FoundFiles};
use zookeepr_proto::model::LineCount;
use zookeepr_proto::notes::SendWhen;

use super::ask::{Ask, Call, Comparison};
use super::block::{Key, reason};
use super::changes::{self, ChangeList};
use super::code::Dress;
use super::comments::{Comments, Message};
use super::compare::Of;
use super::doc::Doc;
use super::find::Find;
use super::pace::{Heard, IDLE_POLL_MS, Topic};
use super::reply::{Content, Reply};
use super::tree::{self, FileTree};
use super::view::{CodeView, Taken};

mod old_base;
pub mod paper;
pub mod shown;
mod talk;
mod versions;

/// The two sides of the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Files,
    Changes,
}

/// What the tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    File(String),
    Changes,
}

/// What of it is on the screen. Nothing is asked for what is not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Showing {
    /// The sidebar, on the side it has.
    pub list: Option<Side>,
    pub page: bool,
}

/// What the core says about the worktree by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub git: bool,
    pub checked_at_ms: u64,
    pub lines: Option<LineCount>,
    /// How many files it counted, staged and not.
    pub counts: Option<(u32, u32)>,
    /// An agent works in it.
    pub working: bool,
    /// The user is at the window.
    pub focused: bool,
    /// The core keeps comments.
    pub comments: bool,
    /// The core gives the old and new side of a changed file.
    pub versions: bool,
}

/// A list asked no longer ago than that is as good as the core's first look, if both count the same files.
const FRESH_MS: u64 = 2_000;
/// How long after rows moved a press may still be meant for what stood there.
const MOVED_MS: u64 = 500;
/// How far the pointer goes, in px, before it is on another place.
const SAME_PLACE: f32 = 4.0;

#[derive(Clone, Debug, Default)]
pub struct Files {
    worktree: String,
    showing: Showing,
    status: Status,
    /// Its core is connected.
    live: bool,
    asks: Vec<Ask>,

    pub tree: FileTree,
    pub find: Find,

    pub list: ChangeList,
    /// The list was answered since the comparison was chosen, or why it could not be.
    listed: Option<Result<(), String>>,
    listing: Topic,
    /// The first look came while the list was on its way: what it counted.
    looked: Option<Option<(u32, u32)>>,
    of: Comparison,
    bases: Option<Bases>,
    /// The branch compared with last.
    base: Option<String>,
    basing: Topic,

    page: Option<Page>,
    pub changes: CodeView,
    /// The question about diffs that is on its way.
    comparing: Option<u64>,
    /// The file to go to once the list knows it.
    going: Option<(ChangeId, bool)>,
    pub file: CodeView,
    picture: Option<Arc<[u8]>>,
    /// What is drawn of the file, when that is more than its code.
    pub shown: shown::Shown,
    /// A PDF.
    paper: paper::Paper,
    /// The pictures of the page that are on their way.
    pictures: HashSet<Of>,
    reading: Topic,
    /// The line to go to once the file is here.
    line: Option<u32>,
    /// Colours are being made.
    dressing: bool,

    pub comments: Comments,
    commenting: Topic,
    /// What the comments were placed for: theirs and the views' revisions.
    placed: (u64, u64, u64, bool),
    /// A message that is on its way into an agent.
    sending: Option<(u64, Message, SendWhen)>,
    /// Lines given to git, until the diff they are from was read again; whether git took them.
    parts: Vec<(Taken, bool)>,
    /// Since git took a file or lines, the list and the page are still to be read anew.
    unread: (bool, bool),
    /// Another comparison was chosen, whose list is still to come.
    switched: bool,
    /// When rows moved for that.
    moved: Option<u64>,
    /// Where a stage button was pressed last.
    pressed: Option<(f32, f32)>,
}

impl Files {
    pub fn new(worktree: &str, open: impl IntoIterator<Item = String>) -> Files {
        Files {
            worktree: worktree.to_owned(),
            tree: FileTree::new(open),
            ..Files::default()
        }
    }

    pub fn worktree(&self) -> &str {
        &self.worktree
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    fn ask(&mut self, call: Call) -> u64 {
        let serial = super::ask::unique();
        self.asks.push(Ask {
            worktree: self.worktree.clone(),
            serial,
            call,
        });
        serial
    }

    // What is shown.

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    pub fn showing(&self) -> Showing {
        self.showing
    }

    pub fn picture(&self) -> Option<&Arc<[u8]>> {
        self.picture.as_ref()
    }

    pub fn git(&self) -> bool {
        self.status.git
    }

    pub fn against(&self) -> &Against {
        &self.of.against
    }

    /// Why there is nothing among the changes; whether it is a failure.
    pub fn no_changes(&self) -> Option<(String, bool)> {
        if !self.list.files().is_empty() {
            return None;
        }
        Some(match self.listed() {
            None => (super::changes::comparing(&self.of.against), false),
            Some(Err(why)) => (why.to_owned(), true),
            Some(Ok(())) => (super::changes::nothing(&self.of), false),
        })
    }

    pub fn ignore_spacing(&self) -> bool {
        self.of.ignore_spacing
    }

    /// The branch to compare with again: the one chosen last, else the usual one.
    pub fn base(&self) -> Option<&str> {
        let usual = || self.bases.as_ref()?.usual.as_deref();
        self.base.as_deref().or_else(usual)
    }

    pub fn bases(&self) -> Option<&Bases> {
        self.bases.as_ref()
    }

    /// `None` until the list was answered once, then whether that worked.
    pub fn listed(&self) -> Option<Result<(), &str>> {
        self.listed
            .as_ref()
            .map(|listed| listed.as_ref().copied().map_err(String::as_str))
    }

    /// Lines since the last commit, for the button in the tab strip.
    pub fn lines(&self) -> LineCount {
        // A list that was cut has not all of them: no number rather than a wrong one.
        let whole = self.of.against == Against::Commit && !self.list.more();
        let own = || whole.then(|| self.list.lines());
        self.status
            .lines
            .or_else(own)
            .filter(|_| self.status.git)
            .unwrap_or_default()
    }

    /// The view in the tab.
    pub fn view(&self) -> Option<&CodeView> {
        match self.page.as_ref()? {
            Page::File(_) => Some(self.file_view()),
            Page::Changes => Some(&self.changes),
        }
    }

    pub fn view_mut(&mut self) -> Option<&mut CodeView> {
        match self.page.as_ref()? {
            Page::File(_) => Some(self.file_view_mut()),
            Page::Changes => Some(&mut self.changes),
        }
    }

    /// Everything on the screen is there: no question is on its way, and no colours are being made.
    #[cfg(feature = "ui-test")]
    pub fn at_rest(&self) -> bool {
        let asked = [&self.listing, &self.basing, &self.reading, &self.commenting]
            .iter()
            .any(|topic| topic.waits());
        !asked
            && self.comparing.is_none()
            && !self.dressing
            && !self.is_drawing()
            && !self.tree.waits()
            && !self.find.waits()
    }

    // What happens to it.

    /// Another worktree is looked at. What is on its way to an agent stays on its way.
    pub fn leave(&mut self, now: u64) {
        let sending = self.sending.take();
        self.set_live(false, now);
        self.sending = sending;
    }

    /// The message `serial` arrived, or was refused.
    pub fn sent(&mut self, serial: u64) {
        self.sending.take_if(|(of, _, _)| *of == serial);
    }

    pub fn set_live(&mut self, live: bool, now: u64) {
        if self.live == live {
            return;
        }
        self.live = live;
        if live {
            self.tree.retry();
            self.refresh(now);
            if self.find.is_on() {
                self.want_found(now);
            }
            return;
        }
        // What was asked is not answered any more.
        self.asks.clear();
        self.pictures.clear();
        self.tree.dropped();
        for topic in [
            &mut self.listing,
            &mut self.basing,
            &mut self.reading,
            &mut self.commenting,
        ] {
            topic.replace();
        }
        self.looked = None;
        self.comparing = None;
        self.sending = None;
        self.comments.dropped();
        self.changes.outdate();
    }

    pub fn show(&mut self, showing: Showing, now: u64) {
        let listed = self.list_shown();
        let before = std::mem::replace(&mut self.showing, showing);
        if before == showing || showing == Showing::default() {
            return;
        }
        if before == Showing::default() {
            self.refresh(now);
            return;
        }
        // The rest was kept up to date: only what came in sight is asked for.
        if !listed && self.list_shown() {
            self.want_list(now);
        }
        match showing.list.filter(|_| showing.list != before.list) {
            Some(Side::Files) => {
                self.want_dirs(self.tree.read(), now);
                self.want_unread(now);
            }
            Some(Side::Changes) => self.want_bases(now),
            None => {}
        }
        if showing.page && !before.page && !self.reading.waits() {
            self.want_file(now);
        }
        self.pump();
    }

    pub fn set_status(&mut self, status: Status, now: u64) {
        let before = std::mem::replace(&mut self.status, status);
        if !before.comments && status.comments {
            self.want_comments(now);
        }
        self.sync_shows();
        if before.git != status.git {
            self.listed = None;
            if !status.git && self.page == Some(Page::Changes) {
                self.close();
            }
            self.refresh(now);
        } else if before.checked_at_ms != status.checked_at_ms {
            // The first look the app hears of: the list asked just now may be as new.
            let first = before.checked_at_ms == 0 && self.listing.is_fresh(now, FRESH_MS);
            // While an agent works it changes all the time, and the poll knows how long an answer takes.
            let waits = status.working && self.listing.due(self.least()).is_none_or(|due| due > now);
            if first && self.listing.waits() {
                self.looked = Some(status.counts);
            } else if !(waits || first && self.has_counted(status.counts)) {
                self.want_list(now);
            }
            if matches!(self.page, Some(Page::File(_))) && self.showing.page {
                self.want_file(now);
            }
        }
    }

    /// Whether a look of the core that counted `counts` files found what the list has.
    fn has_counted(&self, counts: Option<(u32, u32)>) -> bool {
        let staged = |file: &&zookeepr_proto::files::Change| file.group == ChangeGroup::Staged;
        let staged = self.list.files().iter().filter(staged).count();
        let rest = self.list.files().len() - staged;
        let same = |(a, b): (u32, u32)| (a as usize, b as usize) == (staged, rest);
        self.of.against == Against::Commit && self.listed == Some(Ok(())) && counts.is_some_and(same)
    }

    /// Asks for everything on the screen.
    pub fn refresh(&mut self, now: u64) {
        self.want_list(now);
        self.want_comments(now);
        if self.showing.list == Some(Side::Files) {
            self.want_dirs(self.tree.read(), now);
            self.want_unread(now);
        }
        if self.showing.list == Some(Side::Changes) {
            self.want_bases(now);
        }
        if self.showing.page && matches!(self.page, Some(Page::File(_))) {
            self.want_file(now);
        }
        self.pump();
    }

    /// When what is shown is to be asked for again: only while an agent works on it.
    /// How long at least between two looks at what nobody tells of.
    fn least(&self) -> u64 {
        if self.status.working { 0 } else { IDLE_POLL_MS }
    }

    pub fn due(&self) -> Option<u64> {
        if !self.live || !(self.status.working || self.status.focused) {
            return None;
        }
        let least = self.least();
        let list = self.list_shown().then(|| self.listing.due(least)).flatten();
        let tree = (!self.status.git && self.showing.list == Some(Side::Files))
            .then(|| self.tree.due(least))
            .flatten();
        let file = (self.showing.page && matches!(self.page, Some(Page::File(_))))
            .then(|| self.reading.due(least))
            .flatten();
        [list, tree, file].into_iter().flatten().min()
    }

    /// Asks for what is due.
    pub fn poll(&mut self, now: u64) {
        if self.due().is_none_or(|due| due > now) {
            return;
        }
        let is = |due: Option<u64>| due.is_some_and(|due| due <= now);
        if is(self.listing.due(self.least())) {
            self.want_list(now);
        }
        if !self.status.git && self.showing.list == Some(Side::Files) && is(self.tree.due(self.least())) {
            self.want_dirs(self.tree.read(), now);
        }
        if self.showing.page && matches!(self.page, Some(Page::File(_))) && is(self.reading.due(self.least())) {
            self.want_file(now);
        }
    }

    /// The list is needed for the marks in the tree too.
    fn list_shown(&self) -> bool {
        self.status.git && (self.showing.list.is_some() || (self.showing.page && self.page == Some(Page::Changes)))
    }

    fn want_list(&mut self, now: u64) {
        if self.live && self.list_shown() && self.listing.want() {
            let serial = self.ask(Call::Changes(self.of.clone()));
            self.listing.sent(serial, now);
        }
    }

    /// The branches may be others by now: asked again whenever they are looked at.
    pub fn want_bases(&mut self, now: u64) {
        if self.live && self.status.git && self.basing.want() {
            let against = match &self.of.against {
                Against::Branch(base) => Some(base.clone()),
                _ => None,
            };
            let serial = self.ask(Call::Bases(against));
            self.basing.sent(serial, now);
        }
    }

    fn want_dirs(&mut self, dirs: Vec<String>, now: u64) {
        if !self.live {
            return;
        }
        for dir in dirs {
            if self.tree.want(&dir) {
                let serial = self.ask(Call::List(dir.clone()));
                self.tree.sent(&dir, serial, now);
            }
        }
    }

    /// Folders that came into sight.
    fn want_unread(&mut self, now: u64) {
        if self.showing.list == Some(Side::Files) {
            self.want_dirs(self.tree.unread(), now);
        }
    }

    fn want_file(&mut self, now: u64) {
        let Some(Page::File(path)) = self.page.clone() else {
            return;
        };
        if self.live && self.reading.want() {
            let serial = self.ask(match paper::is_paper(&path) {
                true => self.paper.call(path),
                false => Call::Read(path),
            });
            self.reading.sent(serial, now);
        }
    }

    /// Asks for the diffs near the view: after everything that moves it or changes its files.
    pub fn pump(&mut self) {
        self.place_comments();
        let shown = self.live && self.showing.page && self.page == Some(Page::Changes);
        if !shown || self.comparing.is_some() {
            return;
        }
        if let Some((files, context)) = self.changes.wanted() {
            let serial = self.ask(Call::Diff {
                of: self.of.clone(),
                files: files.clone(),
                context,
            });
            self.changes.asked(&files, serial);
            self.comparing = Some(serial);
        }
    }

    // Answers.

    /// The answer to `ask`; returned is what the user has to be told.
    pub fn answer(&mut self, ask: &Ask, reply: Result<Reply, String>, now: u64) -> Option<String> {
        match (&ask.call, reply) {
            (Call::List(dir), Ok(Reply::List(entries))) => self.dir_read(dir, ask.serial, Ok(entries), now),
            (Call::List(dir), Err(why)) => self.dir_read(dir, ask.serial, Err(why), now),
            (Call::Find(text), Ok(Reply::Find(found))) => self.found(text, ask.serial, Ok(found), now),
            (Call::Find(text), Err(why)) => self.found(text, ask.serial, Err(why), now),
            (Call::Changes(_), reply) => {
                let Heard::Fresh { again } = self.listing.answered(ask.serial, now) else {
                    return None;
                };
                match reply {
                    Ok(Reply::Changes(new)) => {
                        self.listed = Some(Ok(()));
                        self.list.set(new);
                        if std::mem::take(&mut self.unread.0) {
                            self.moved = Some(now);
                        }
                        self.list_changed(now);
                        // He may look at another comparison because he wants to.
                        if !std::mem::take(&mut self.switched) {
                            self.keep_box(now);
                        }
                        // Their lines may stand elsewhere now.
                        if !self.comments.is_empty() {
                            self.want_comments(now);
                        }
                    }
                    // What was listed before stays.
                    Err(why) if self.listed != Some(Ok(())) => self.listed = Some(Err(why)),
                    _ => {}
                }
                // It was read before that look, and something changed in between.
                let older = self.looked.take().is_some_and(|counts| !self.has_counted(counts));
                if again || older {
                    self.want_list(now);
                }
            }
            (Call::Diff { files, .. }, reply) => {
                if self.comparing != Some(ask.serial) {
                    return None;
                }
                self.comparing = None;
                if std::mem::take(&mut self.unread.1) {
                    self.moved = Some(now);
                }
                self.parts.retain(|(_, taken)| !taken);
                match reply {
                    Ok(Reply::Diff(docs)) => self.changes.compared(files, ask.serial, docs, None),
                    Err(why) => self.changes.compared(files, ask.serial, Vec::new(), Some(&why)),
                    Ok(_) => {}
                }
                self.renew(files);
                self.pump();
            }
            (Call::Read(path), reply) => {
                let Heard::Fresh { again } = self.reading.answered(ask.serial, now) else {
                    return None;
                };
                self.picture = None;
                match reply {
                    Ok(Reply::Read(Content::Text(doc))) => self.text_read(path, doc, None),
                    Ok(Reply::Read(Content::Coloured { raw, clean, dress })) => {
                        self.text_read(path, raw, Some((clean, *dress)));
                    }
                    Ok(Reply::Read(Content::Picture(data))) => {
                        self.file.read(Err(String::new()));
                        self.picture = Some(data);
                    }
                    Ok(Reply::Read(Content::Note(why))) => self.file.read(Err(why)),
                    Err(why) => self.file.read(Err(reason(path, why))),
                    Ok(_) => {}
                }
                if again {
                    self.want_file(now);
                }
            }
            (Call::Part { path, .. }, reply) => {
                if let Heard::Fresh { again } = self.reading.answered(ask.serial, now) {
                    let piece = reply.and_then(|reply| match reply {
                        Reply::Part(piece) => Ok(piece),
                        _ => Err(String::new()),
                    });
                    self.paper_came(piece.map_err(|why| reason(path, why)), now);
                    // Every part says whether the file is still the same.
                    if again && !self.reading.waits() {
                        self.want_file(now);
                    }
                }
            }
            (Call::Bases(_), reply) => {
                // One about another branch has an older number and the same branches.
                self.basing.answered(ask.serial, now);
                if let Ok(Reply::Bases(bases)) = reply {
                    self.bases = Some(bases);
                }
            }
            (Call::Stage { paths, part, .. }, reply) => {
                for (taken, done) in &mut self.parts {
                    *done |= Some(&taken.part) == part.as_ref();
                }
                if reply.is_err() {
                    self.parts.retain(|(_, taken)| !taken);
                } else {
                    // A page that is not open is read when it is opened, under no press.
                    self.unread = (true, self.showing.page);
                }
                self.want_list(now);
                return reply.err().map(|why| reason(&paths.concat(), why));
            }
            (_, reply) => return self.talked(ask, reply, now),
        }
        None
    }

    fn dir_read(&mut self, dir: &str, serial: u64, answer: Result<FileEntries, String>, now: u64) {
        if self.tree.listed(dir, serial, answer, now) {
            self.want_dirs(vec![dir.to_owned()], now);
        }
        self.want_unread(now);
    }

    fn found(&mut self, text: &str, serial: u64, answer: Result<FoundFiles, String>, now: u64) {
        if self.find.answered(text, serial, answer, now) {
            self.want_found(now);
        }
    }

    fn want_found(&mut self, now: u64) {
        if self.live {
            let serial = self.ask(Call::Find(self.find.text().to_owned()));
            self.find.sent(serial, now);
        }
    }

    /// New files, or another way of showing them.
    fn list_changed(&mut self, now: u64) {
        for file in self.list.files() {
            if file.kind == ChangeKind::Renamed
                && let Some(old) = &file.old_path
                && !self.list.files().iter().any(|other| other.path == *old)
            {
                self.comments.renamed(old, &file.path);
            }
        }
        let marks = self.list.marks();
        let came = came_or_went(self.tree.marks(), &marks);
        self.tree.set_marks(marks);
        if self.showing.list == Some(Side::Files) && !came.is_empty() {
            let read = self.tree.read();
            let mut dirs: Vec<String> = came.iter().filter_map(|path| nearest(path, &read)).collect();
            dirs.sort();
            dirs.dedup();
            self.want_dirs(dirs, now);
        }
        self.changes.show_changes(&self.list);
        if let Some((id, exact)) = self.going.take() {
            self.go(&id, exact);
        }
        self.pump();
    }

    // What the user does.

    /// The find field reads `text` now.
    pub fn set_find(&mut self, text: &str, now: u64) {
        if self.find.set(text) {
            self.want_found(now);
        }
    }

    /// Opens or folds a folder; one that opens is read anew.
    pub fn toggle_dir(&mut self, dir: &str, now: u64) {
        self.tree.toggle(dir);
        if self.tree.read().iter().any(|read| read == dir) {
            self.want_dirs(vec![dir.to_owned()], now);
        }
        self.want_unread(now);
    }

    pub fn reveal(&mut self, path: &str, now: u64) {
        self.tree.reveal(path);
        self.want_unread(now);
    }

    /// Folder `dir` opens in the tree, with the cursor on it.
    pub fn show_dir(&mut self, dir: &str, now: u64) {
        self.reveal(dir, now);
        if !self.tree.open().any(|open| open == dir) {
            self.toggle_dir(dir, now);
        }
    }

    /// Folds or opens a row of the list of changes.
    pub fn toggle_change(&mut self, key: &changes::Key) {
        self.list.toggle(key);
        self.changes.show_changes(&self.list);
        self.pump();
    }

    /// The tab shows file `path`, at `line`.
    pub fn open_file(&mut self, path: &str, line: Option<u32>, now: u64) {
        let page = Page::File(path.to_owned());
        let same = self.page.as_ref() == Some(&page);
        if !same {
            self.reading.replace();
            self.picture = None;
        }
        self.show_anew(same, line.is_some());
        self.page = Some(page);
        self.file.show_file(path);
        self.line = line;
        if let Some(line) = line.filter(|_| self.file.blocks.first().is_some_and(|block| block.doc.is_some())) {
            self.show_file_line(line);
        }
        self.want_file(now);
    }

    /// The tab shows the changes, at the file `id`; `exact`: of its group alone.
    pub fn open_changes(&mut self, id: Option<(ChangeId, bool)>, now: u64) {
        self.page = Some(Page::Changes);
        if let Some((id, exact)) = id
            && !self.go(&id, exact)
        {
            self.going = Some((id, exact));
        }
        if self.listed != Some(Ok(())) && !self.listing.waits() {
            self.want_list(now);
        }
        self.pump();
    }

    fn go(&mut self, id: &ChangeId, exact: bool) -> bool {
        let of = |file: &&zookeepr_proto::files::Change| file.path == id.path && (!exact || file.group == id.group);
        let Some(id) = self.list.files().iter().find(of).map(changes::id) else {
            return false;
        };
        self.list.reveal(&id);
        self.changes.show_changes(&self.list);
        self.changes.jump(&Key::File(id), None)
    }

    /// The tab is closed, and what it read forgotten.
    pub fn close(&mut self) {
        self.page = None;
        self.showing.page = false;
        self.rest();
    }

    /// Nobody looks at it for now: only what is cheap to keep stays.
    pub fn rest(&mut self) {
        self.showing = Showing::default();
        self.paper.rest();
        if self.page != Some(Page::Changes) {
            self.changes.forget();
            self.comparing = None;
            self.changes.show_changes(&self.list);
        }
        if !matches!(self.page, Some(Page::File(_))) {
            self.file = CodeView::default();
            self.picture = None;
            self.show_anew(false, false);
            self.reading.replace();
        }
    }

    pub fn compare_with(&mut self, against: Against, now: u64) {
        if self.of.against == against {
            return;
        }
        if let Against::Branch(base) = &against {
            self.base = Some(base.clone());
        }
        self.of.against = against;
        self.shown.comparison += 1;
        self.switched = true;
        self.listing.replace();
        self.listed = None;
        self.list = ChangeList::default();
        self.changes.forget();
        self.comparing = None;
        self.going = None;
        self.want_list(now);
        // How old that branch is; the list alone says it.
        if matches!(self.of.against, Against::Branch(_)) && self.showing.list == Some(Side::Changes) {
            self.basing.replace();
            self.want_bases(now);
        }
    }

    pub fn set_ignore_spacing(&mut self, ignore: bool, now: u64) {
        if self.of.ignore_spacing == ignore {
            return;
        }
        self.of.ignore_spacing = ignore;
        self.listing.replace();
        self.comparing = None;
        self.changes.outdate();
        self.want_list(now);
    }

    /// Whether the press on a stage button at `at` means what is under it `now`: just after a stage another row or change has
    /// moved there, and a second press on the same place was meant for the first.
    pub fn means(&mut self, at: (f32, f32), now: u64) -> bool {
        let near = |(x, y): (f32, f32)| (x - at.0).abs() <= SAME_PLACE && (y - at.1).abs() <= SAME_PLACE;
        if self.pressed.is_some_and(near) && self.moved.is_some_and(|moved| now < moved + MOVED_MS) {
            return false;
        }
        self.pressed = Some(at);
        true
    }

    /// Takes `paths` into the next commit, or out of it, but for those in conflict: git would take the marks in them for
    /// the resolved file. Returned is what the user has to be told when nothing else is among them.
    pub fn stage(&mut self, mut paths: Vec<String>, stage: bool) -> Option<&'static str> {
        let asked = paths.len();
        paths.retain(|path| !self.list.conflicted(path));
        if paths.is_empty() && asked > 0 {
            return Some(super::block::CONFLICT);
        }
        if self.live && !paths.is_empty() {
            self.ask(Call::Stage {
                paths,
                stage,
                part: None,
            });
        }
        None
    }

    /// As [`Files::stage`], some lines of a file.
    pub fn stage_part(&mut self, taken: Taken, stage: bool) {
        // A second press before the answer means the same lines.
        if self.live && !self.parts.iter().any(|(part, _)| *part == taken) {
            self.parts.push((taken.clone(), false));
            self.ask(Call::Stage {
                paths: vec![taken.id.path],
                stage,
                part: Some(taken.part),
            });
        }
    }

    /// Opens the unchanged lines around the changes of file `block` of the comparison further.
    pub fn widen(&mut self, block: usize) {
        if self.changes.widen(block) {
            // The next question is about it, whatever is on its way.
            self.comparing = None;
            self.pump();
        }
    }

    /// The next file on the screen without colours: the caller makes them and gives them to [`Files::dressed`].
    pub fn undressed(&mut self) -> Option<(Page, Key, Arc<Doc>)> {
        if self.dressing || !self.showing.page {
            return None;
        }
        let (key, doc) = self.view()?.undressed()?;
        self.dressing = true;
        Some((self.page.clone()?, key, doc))
    }

    pub fn dressed(&mut self, page: &Page, key: &Key, doc: &Arc<Doc>, dress: Dress) {
        self.dressing = false;
        match page {
            Page::File(_) => self.file.dress(key, doc, dress),
            Page::Changes => self.changes.dress(key, doc, dress),
        }
    }
}

/// The files that are new, gone or have another name in one of two lists alone.
fn came_or_went(old: &HashMap<String, ChangeKind>, new: &HashMap<String, ChangeKind>) -> Vec<String> {
    let there = |kind: Option<&ChangeKind>| match kind {
        Some(ChangeKind::Added | ChangeKind::Renamed) => Some(true),
        Some(ChangeKind::Deleted) => Some(false),
        _ => None,
    };
    let differs = |path: &&String| there(old.get(*path)) != there(new.get(*path));
    let mut paths: Vec<String> = old.keys().chain(new.keys()).filter(differs).cloned().collect();
    paths.sort();
    paths.dedup();
    paths
}

/// The innermost folder of `path` that is among `read`.
fn nearest(path: &str, read: &[String]) -> Option<String> {
    let mut dir = tree::parent(path);
    loop {
        if read.iter().any(|read| read == dir) {
            return Some(dir.to_owned());
        }
        if dir.is_empty() {
            return None;
        }
        dir = tree::parent(dir);
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
