//! The actions on the comments of the changes: writing and going through them is the page's; here an agent is chosen for them.

use gpui::{Context, Window};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::notes::{Author, NoteState, SendWhen};

use super::RootView;
use super::status::{tab_harness, tab_status};
use crate::ui::files::page;
use crate::vm::files::ask;
use crate::vm::files::comments::{Comments, Item, Message, Stands, takers};
use crate::vm::files::state::Files;
use crate::vm::notice::NoticeKind;
use crate::vm::palette::{Group, Lead, Mode, Palette, PaletteItem};
use crate::vm::projects::tab_worktree;
use crate::vm::tabs::{Harness, TabStatus};

const ADD: &str = "comment.add";
const NEXT: &str = "comment.next";
const PREV: &str = "comment.prev";
const EDIT: &str = "comment.edit";
pub(super) const DONE: &str = "comment.done";
const REMOVE: &str = "comment.remove";
const SEND: &str = page::SEND;
const EXPLAIN: &str = "changes.explain";

/// The menu of the bar over the changes.
const MENU: &[&str] = &[
    "changes.base",
    page::SPLIT,
    page::SPACING,
    ADD,
    NEXT,
    PREV,
    SEND,
    EXPLAIN,
];

const PICK_SEND: &str = "Send comments to";
const PICK_EXPLAIN: &str = "Ask which agent to explain the changes";
/// The rows of that choice: what is sent, when, and to which terminal.
const SEND_ROW: &str = "send:";
const EXPLAIN_ROW: &str = "explain:";
const NOW: &str = "now:";
const IDLE: &str = "idle:";
const NOT_NOW: &str = "asks:";

pub(super) fn is_comment(id: &str) -> bool {
    [ADD, NEXT, PREV, EDIT, DONE, REMOVE, SEND, EXPLAIN].contains(&id)
}

impl RootView {
    /// The comment gone to, while its page is in front.
    fn comment_target<'a>(&self, files: &'a Files) -> Option<&'a Item> {
        let item = files.comments.current().filter(|_| self.files_page_shown())?;
        files.view()?.find_remark(item).map(|_| item)
    }

    pub(super) fn comment_handles(&self, id: &str, cx: &gpui::App) -> bool {
        let files = self.files.hub.read(cx).files();
        if self.files.hub.read(cx).place().is_none() || !files.commentable() {
            return false;
        }
        let target = self.comment_target(files);
        let note = target.and_then(|item| match item {
            Item::Note(id) => files.comments.note(id),
            Item::Writing(_) => None,
        });
        let users = note.is_some_and(|placed| placed.note.author == Author::User);
        match id {
            ADD => self.files_page_shown(),
            NEXT | PREV => !files.comments.is_empty(),
            EDIT => users || matches!(target, Some(Item::Writing(_))),
            DONE => note.is_some_and(|placed| !Comments::is_draft(&placed.note)),
            REMOVE => target.is_some(),
            SEND => files.comments.drafts() > 0 && files.sending().is_none(),
            EXPLAIN => !files.list.files().is_empty() && files.sending().is_none(),
            _ => false,
        }
    }

    pub(super) fn comment_is_done(&self, cx: &gpui::App) -> bool {
        let files = self.files.hub.read(cx).files();
        match self.comment_target(files) {
            Some(Item::Note(id)) => (files.comments.note(id)).is_some_and(|of| of.note.state == NoteState::Done),
            _ => false,
        }
    }

    pub(super) fn run_comment(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.comment_target(self.files.hub.read(cx).files()).cloned();
        match (id, target) {
            (SEND, _) => self.pick_taker(Message::Comments, window, cx),
            (EXPLAIN, _) => self.pick_taker(Message::Explain, window, cx),
            (NEXT | PREV, _) => {
                if !self.files_page_shown() {
                    let page = self.files.hub.read(cx).files().page().is_some();
                    if page {
                        self.show_files_page(true, window, cx);
                    } else {
                        self.open_changes(None, true, window, cx);
                    }
                }
                self.files.page.update(cx, |page, cx| page.step_comment(id == NEXT, cx));
            }
            (ADD, _) => self.on_page(window, cx, |files| {
                files.comment_here();
            }),
            (EDIT, Some(item)) => self.on_page(window, cx, |files| files.edit(&item)),
            (DONE, Some(Item::Note(id))) => self.on_page(window, cx, |files| files.mark(&id)),
            (REMOVE, Some(item)) => self.on_page(window, cx, |files| files.remove(&item)),
            _ => {}
        }
    }

    fn on_page(&mut self, window: &mut Window, cx: &mut Context<Self>, act: impl FnOnce(&mut Files)) {
        self.files.page.update(cx, |page, cx| page.write_with(window, cx, act));
    }

    pub(super) fn open_changes_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.menu_items(MENU, cx);
        self.open_palette(Palette::open(Mode::Commands, items), window, cx);
    }

    /// The agents of the current worktree and how each of them stands.
    fn agents_here(&self, cx: &gpui::App) -> Vec<(TerminalId, Lead, String, Stands)> {
        let tree = self.projects.read(cx).tree();
        let (Some(s), Some(worktree)) = (self.session.as_ref(), tree.selected()) else {
            return Vec::new();
        };
        let conn = s.env();
        let here = |t: &&zookeepr_proto::msg::TerminalInfo| {
            let own = tab_worktree(&t.worktree, &t.cwd) == worktree.path.as_str();
            own && t.running && tab_harness(t) != Harness::Shell
        };
        let agents = conn.terminals.iter().filter(here).map(|t| {
            let stands = match tab_status(conn, t) {
                Some(TabStatus::Blocked) => Stands::Asks,
                Some(TabStatus::Working | TabStatus::Resuming) => Stands::Works,
                _ => Stands::Free,
            };
            {
                let lead = Lead::Own(tab_harness(t).icon(), t.style.clone());
                (t.id.clone(), lead, t.title.clone(), stands)
            }
        });
        agents.collect()
    }

    /// Which agent, and whether now or once it is done.
    fn pick_taker(&mut self, message: Message, window: &mut Window, cx: &mut Context<Self>) {
        let agents = self.agents_here(cx);
        let leads: Vec<(TerminalId, Lead)> = agents.iter().map(|(id, lead, ..)| (id.clone(), lead.clone())).collect();
        let rows = takers(
            agents
                .into_iter()
                .map(|(id, _, title, stands)| (id, title, stands))
                .collect(),
        );
        if rows.is_empty() {
            self.files_notice(NoticeKind::Info, ask::NO_AGENT, cx);
            return;
        }
        let (what, prompt) = match message {
            Message::Comments => (SEND_ROW, PICK_SEND),
            Message::Explain => (EXPLAIN_ROW, PICK_EXPLAIN),
        };
        let items = rows.into_iter().map(|row| {
            let when = match row.when {
                Some(SendWhen::Now) => NOW,
                Some(SendWhen::Idle) => IDLE,
                None => NOT_NOW,
            };
            let title = crate::ui::files::plain(&row.title).to_string();
            let whole = 0..title.len();
            let mut item = PaletteItem::new(format!("{what}{when}{}", row.terminal), title).group(Group::Choices);
            item.end = Some(row.told.into());
            let lead = leads.iter().find(|(id, _)| *id == row.terminal);
            item.lead = lead.map_or(Lead::Blank, |(_, lead)| lead.clone());
            if row.when.is_none() {
                item.muted = vec![whole];
            }
            item
        });
        let items = items.collect();
        self.open_palette(Palette::open(Mode::Pick(prompt), items), window, cx);
    }

    /// A row of [`RootView::pick_taker`]; false for any other.
    pub(super) fn comment_pick(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let (message, rest) = match (key.strip_prefix(SEND_ROW), key.strip_prefix(EXPLAIN_ROW)) {
            (Some(rest), _) => (Message::Comments, rest),
            (_, Some(rest)) => (Message::Explain, rest),
            _ => return false,
        };
        let when = match (rest.strip_prefix(NOW), rest.strip_prefix(IDLE)) {
            (Some(id), _) => Some((id, SendWhen::Now)),
            (_, Some(id)) => Some((id, SendWhen::Idle)),
            _ => None,
        };
        let Some((terminal, when)) = when.and_then(|(id, when)| Some((id.parse().ok()?, when))) else {
            self.files_notice(NoticeKind::Waits, ask::WAITS, cx);
            return true;
        };
        self.files.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, _| files.send(message, terminal, when))
        });
        true
    }
}
