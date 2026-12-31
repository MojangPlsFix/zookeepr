//! "Files and changes" in the root: which worktree the sidebar and its tab show, their place in the window, what the
//! core is asked for them, and their actions. The page of the tab stands in the terminal's place like the settings page,
//! under which it lies: whoever shows a terminal leaves both ([`RootView::leave_settings`]).

use gpui::{
    AnyElement, AppContext as _, Context, CursorStyle, Entity, InteractiveElement as _, IntoElement as _, MouseButton,
    MouseDownEvent, ParentElement as _, Styled as _, Subscription, Window, div, px,
};
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, ChangeId};
use zookeepr_proto::model::{GitStatus, ProjectKind};

use super::focus::Focus;
use super::front::ByItself as _;
use super::panes::{Edge, cut};
use super::status::tab_status;
use super::{RootView, Session};
use crate::conn::env::EnvConn;
use crate::editor_plan::Editor;
use crate::icons::Icon;
use crate::ui::file_manager::{self, Found};
use crate::ui::files::hub::{Hub, HubEvent, Place};
use crate::ui::files::list::FilesList;
use crate::ui::files::page::{self, FilesPage};
use crate::ui::tabs::FilesStrip;
use crate::ui::test_ids::ui_id;
use crate::ui::theme::dim;
use crate::ui::window::AppConfig;
use crate::vm::app_asks;
use crate::vm::conn_state::Phase;
use crate::vm::files::ask::{self, Ask};
use crate::vm::files::goes::Goes;
use crate::vm::files::state::{Files, Page, Showing, Side, Status};
use crate::vm::files::{bar, tree};
use crate::vm::metrics::ZoomAction;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::panel;
use crate::vm::projects::tab_worktree;
use crate::vm::tabs::{Spot, StripButton, StripPage, TabStatus};
use crate::vm::trust;
use crate::vm::ui_state::PageTab;

pub(super) struct FilesUi {
    pub(super) hub: Entity<Hub>,
    pub(super) list: Entity<FilesList>,
    pub(super) page: Entity<FilesPage>,
    pub(super) resize: bar::Resize,
    /// The widest the sidebar may be now; `None` without room for it.
    pub(super) room: Option<u32>,
    /// Its tab is the one in front.
    pub(super) shown: bool,
    /// The tab he closed last, until a terminal closes after it.
    pub(super) closed: Option<(Place, PageTab)>,
    /// The worktree whose tab comes to the front once it is the current one.
    wanted: Option<Place>,
    /// What a notice of theirs said last.
    told: Option<String>,
    /// The file whose menu is the open palette.
    pub(super) menu: Option<String>,
    /// Whether the keyboard was on a row of the sidebar when the palette opened or the action ran.
    pub(super) on_rows: bool,
    /// The editor files open in, or why there is none, and the setting it was looked up for.
    editor: Found,
    editor_for: Option<String>,
    _asks: Subscription,
}

/// Said when the sidebar is asked for without room.
pub(super) const NARROW: &str = "This window is too narrow for the sidebar.";

/// `[files] editor`. The smoke run's window has no settings.
pub(super) fn editor_setting(cx: &gpui::App) -> &str {
    let config = cx.try_global::<AppConfig>();
    config.map_or("", |config| &config.config().files.editor)
}

/// The files the core counted, staged and not; unknown while it does not look for new ones.
fn counts(status: &GitStatus) -> Option<(u32, u32)> {
    let new = status.untracked?;
    Some((status.staged, status.unstaged + new + status.conflicted))
}

impl FilesUi {
    pub(super) fn new(
        ui: &crate::vm::ui_state::UiState,
        keymap: &crate::vm::keymap::Keymap,
        cx: &mut Context<RootView>,
    ) -> FilesUi {
        let hub = cx.new(|cx| {
            let mut hub = Hub::new(cx);
            hub.set_as_code(&ui.files.code);
            hub.set_as_list(ui.files.as_list);
            hub
        });
        let list = cx.new(|cx| FilesList::new(hub.clone(), ui.files.side, keymap.clone(), cx));
        let page = cx.new(|cx| FilesPage::new(hub.clone(), ui.files.split, cx));
        FilesUi {
            _asks: cx.subscribe(&hub, RootView::files_asked),
            hub,
            list,
            page,
            resize: bar::Resize::default(),
            room: None,
            shown: false,
            closed: None,
            wanted: None,
            told: None,
            menu: None,
            on_rows: false,
            editor: Ok(None),
            editor_for: None,
        }
    }

    /// Takes the file of the open menu, for a row of it to run.
    pub(super) fn take_menu(&mut self) -> Option<String> {
        self.menu.take()
    }

    pub(super) fn set_menu(&mut self, menu: Option<String>) {
        self.menu = menu;
    }
}

impl RootView {
    /// What the core is to be asked, and what the next start needs, go out with a window or without: an agent shows a file
    /// in the tray too, and a question that nobody sent would be waited for when the user is back.
    fn files_asked(&mut self, _: Entity<Hub>, event: &HubEvent, cx: &mut Context<Self>) {
        match event {
            HubEvent::Ask(env, asks) => self.ask_files(env, asks.clone(), cx),
            HubEvent::Keep(place, kept) => {
                let new = self.ui.files.record(&place.env, &place.worktree, (**kept).clone());
                if new {
                    self.changed(cx);
                }
            }
            _ => {}
        }
    }

    /// The window-bound subscriptions of the sidebar and the page.
    pub(super) fn files_subscription(&self, window: &Window, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe_in(&self.files.hub, window, |this, _, event: &HubEvent, window, cx| {
            this.files_event(event.clone(), window, cx)
        })
    }

    /// Whether the page of the files stands in the terminal's place.
    pub fn files_page_shown(&self) -> bool {
        self.files.shown
    }

    /// What is known of the files, for the UI harness.
    #[cfg(feature = "ui-test")]
    pub fn files_hub(&self) -> &Entity<Hub> {
        &self.files.hub
    }

    /// Whether the sidebar is drawn.
    pub fn files_open(&self, cx: &gpui::App) -> bool {
        self.ui.files.visible && self.files.room.is_some() && self.files.hub.read(cx).place().is_some()
    }

    /// The open sidebar's width, 0 without one.
    fn files_width(&self, cx: &gpui::App) -> u32 {
        if !self.files_open(cx) {
            return 0;
        }
        let width = self.files.resize.width(self.ui.files.width);
        self.files.room.map_or(0, |room| width.min(room))
    }

    /// The line of file `path` its editor would open at.
    pub fn files_line(&self, path: &str, cx: &gpui::App) -> Option<u32> {
        let line = self.files.page.read(cx).line_of(path, cx);
        line.filter(|_| self.files.shown)
    }

    /// The editor files open in, if there is one.
    pub(super) fn editor(&self) -> Option<&Editor> {
        self.files.editor.as_ref().ok()?.as_ref()
    }

    /// Looks again for the editor of the settings: the user may have installed one.
    pub(super) fn look_for_editor(&mut self, cx: &mut Context<Self>) {
        let setting = editor_setting(cx).to_owned();
        self.files.editor_for = Some(setting.clone());
        let looked = file_manager::find(cx, setting.clone());
        cx.spawn(async move |this, cx| {
            let found = looked.await;
            this.by_itself(cx, |this, cx| {
                if this.files.editor_for.as_ref() == Some(&setting) && this.files.editor != found {
                    this.files.editor = found;
                    this.sync_settings(cx);
                    cx.notify();
                }
            })
        })
        .detach();
    }

    /// Before each frame and after every change of the lists: the sidebar follows the window, the current worktree and
    /// what its core says of it.
    pub(super) fn sync_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = bar::room(f32::from(window.viewport_size().width), self.panel_width() as f32);
        if room.is_none() {
            self.files.resize.cancel();
        }
        self.files.room = room;
        if room.is_some() && self.files.told.as_deref() == Some(NARROW) {
            self.files_told_over(cx);
        }
        if self.files.editor_for.as_deref() != Some(editor_setting(cx)) {
            self.look_for_editor(cx);
        }
        let covered = self.overlay_focus(cx).is_some();
        let server = self.files_server();
        self.files.page.update(cx, |page, _| {
            page.covered = covered;
            page.set_server(server);
        });
        let Some(s) = self.session.as_ref() else { return };
        let conn = s.env();
        let env = conn.spec.id.clone();
        let worktree = self.projects.read(cx).tree().selected();
        let hub = self.files.hub.read(cx);
        let place = worktree.map(|worktree| Place {
            env: env.clone(),
            worktree: worktree.id.as_str().to_owned(),
        });
        // A core that is away is taken for what it was, and one that is still to answer for one that shows files: what the
        // user left open is there from the first frame and says that it loads.
        let starts = conn.linked && conn.state.phase() == Phase::Starting && !trust::is_server(&env);
        let away = |place: &Place| conn.welcome.is_none() && (starts || hub.place() == Some(place));
        let place = place.filter(|place| conn.shows_files() || away(place));
        let project = self.projects.read(cx).tree().selected_project();
        let of_git = project.is_some_and(|view| view.project.kind == ProjectKind::Git);
        // A core that keeps no comments tells nothing of them either.
        let connected = conn.state.phase() == Phase::Connected;
        let gone = conn.state.given_up(self.now_ms(cx)) || connected && !conn.has_comments();
        let status = worktree
            .filter(|_| place.is_some())
            .map_or(Status::default(), |worktree| {
                let works = |t: &&zookeepr_proto::msg::TerminalInfo| {
                    tab_worktree(&t.worktree, &t.cwd) == worktree.path.as_str()
                        && tab_status(conn, t) == Some(TabStatus::Working)
                };
                Status {
                    // A core that connected again has not read the status yet; that is no folder without git.
                    git: worktree.status.is_some() || of_git,
                    checked_at_ms: worktree.status.as_ref().map_or(0, |status| status.checked_at_ms),
                    lines: worktree.status.as_ref().and_then(|status| status.lines),
                    counts: worktree.status.as_ref().and_then(counts),
                    comments: conn.has_comments(),
                    versions: conn.has_versions(),
                    gone,
                    focused: window.is_window_active(),
                    working: conn.terminals.iter().any(|t| works(&t)),
                }
            });
        // Not yet while a core of another build decides whether it restarts: what is asked then is not sent.
        let live = conn.shows_files() && conn.admits();
        let moved = hub.place() != place.as_ref();
        let was = self.files.shown;
        if moved {
            self.files.shown = false;
        }
        let ui = &self.ui.files;
        self.files.hub.update(cx, |hub, cx| {
            hub.go(place, |place| ui.kept_in(&place.env, &place.worktree), status, live, cx);
        });
        if moved {
            self.files.list.update(cx, |list, cx| list.moved(window, cx));
            self.files.page.update(cx, |page, cx| page.moved(window, cx));
            self.files.set_menu(None);
            self.restore_page(cx);
        }
        if self.files.hub.read(cx).files().page().is_none() {
            self.files.shown = false;
        }
        let open = self.files_open(cx);
        if moved {
            self.panes.end();
        }
        // It goes or comes with its room beside the panel, or because of something else, which has no way.
        if self.panes.panel.moving() {
            self.panes.files.turn(open, true);
        } else {
            self.panes.files.set(open);
        }
        self.show_files(window, cx);
        // Its worktree or git went away under it.
        if was && !self.files.shown {
            self.refresh_tabs(window, cx);
            self.focus_shown(window, cx);
            self.push_views(window, cx);
        }
        let hub = self.files.hub.read(cx);
        if self.files.wanted.is_some() && self.files.wanted.as_ref() == hub.place() {
            self.files.wanted = None;
            if hub.files().page().is_some() {
                self.show_files_page(true, window, cx);
            }
        }
    }

    /// A program of environment `env` shows something in the tab of its worktree: `open` puts it there. With `focus` it
    /// comes to the front; without, nothing changes that the user has before him. `against` is what it compares with.
    pub(super) fn show_for_agent(
        &mut self,
        (env, worktree): (usize, &str),
        against: Option<&Against>,
        focus: bool,
        open: impl FnOnce(&mut Files, u64) + 'static,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), ErrorBody> {
        let conn = self.session.as_ref().map(|s| &s.envs[env]);
        let listed = |conn: &&EnvConn| conn.worktrees().iter().any(|w| w.id.as_str() == worktree);
        let Some(conn) = conn.filter(listed) else {
            return Err(ErrorBody::new(
                ErrorCode::WorktreeNotFound,
                "the app does not list this worktree",
            ));
        };
        let place = Place {
            env: conn.spec.id.clone(),
            worktree: worktree.to_owned(),
        };
        let server = trust::is_server(&place.env);
        let hub = self.files.hub.read(cx);
        if !focus && hub.place() == Some(&place) && window.is_some() {
            let other = against.is_some_and(|against| against != hub.files().against());
            // A server is not told what he reads: it gets the same answer, and nothing changes.
            if server && (self.files.shown || other) {
                return Ok(());
            }
            if self.files.shown {
                let what = match hub.files().page() {
                    Some(Page::File(path)) => path.clone(),
                    _ => "the changes".to_owned(),
                };
                return Err(app_asks::reads(&what));
            }
            if other && self.files_open(cx) && self.files_side(cx) == Side::Changes {
                return Err(app_asks::reads("another comparison"));
            }
        }
        let changes = against.is_some();
        let Some(window) = window else {
            self.open_there(&place, open, cx);
            // A server that he does not look at gets its mark, as with a window, and turns nothing here.
            let here = !server || self.selected_env() == Some(place.env.as_str());
            if focus {
                if here {
                    self.on_side(changes, cx);
                    self.files.wanted = Some(place);
                }
                self.focus_asked(Focus::worktree(env, worktree), None, cx);
            }
            return Ok(());
        };
        if !focus {
            self.open_there(&place, open, cx);
            self.files_page_changed(window, cx);
            return Ok(());
        }
        let come = move |this: &mut Self, front: bool, window: &mut Window, cx: &mut Context<Self>| {
            let Some(env) = this.env_index(&place.env) else { return };
            // What he reads now stays.
            if !front && this.files.shown && this.files.hub.read(cx).place() == Some(&place) {
                return;
            }
            this.open_there(&place, open, cx);
            if !front {
                this.files_page_changed(window, cx);
                return;
            }
            this.on_side(changes, cx);
            this.activate(Focus::worktree(env, &place.worktree), window, cx);
            // Only now: going to the worktree puts its terminal in front.
            this.files.wanted = Some(place);
            this.refresh_tabs(window, cx);
            // A server's may only wait there until the user comes.
            this.files.wanted = None;
        };
        if self.may_bring(env, window, cx) {
            self.bring(Box::new(come), window, cx);
        } else {
            come(self, false, window, cx);
        }
        Ok(())
    }

    pub(super) fn open_there(&mut self, place: &Place, open: impl FnOnce(&mut Files, u64), cx: &mut Context<Self>) {
        let ui = &self.ui.files;
        self.files.hub.update(cx, |hub, cx| {
            hub.act_on(place.clone(), |place| ui.kept_in(&place.env, &place.worktree), cx, open);
        });
    }

    fn on_side(&mut self, changes: bool, cx: &mut Context<Self>) {
        if changes {
            self.ui.files.side = Side::Changes;
            self.files.list.update(cx, |list, cx| list.set_side(Side::Changes, cx));
            self.changed(cx);
        }
    }

    /// What of the files is on the screen: the core is asked for nothing else.
    pub(super) fn show_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.files_open(cx).then(|| self.files_side(cx));
        let visible = self.window.is_some() && window.is_visible();
        let showing = Showing {
            list: list.filter(|_| visible),
            page: self.files.shown && self.settings.is_none() && visible,
        };
        if self.files.hub.read(cx).files().showing() != showing {
            self.files
                .hub
                .update(cx, |hub, cx| hub.act(cx, |files, now| files.show(showing, now)));
        }
        let zoom = self.ui.zoom_state().terminal;
        self.files
            .page
            .update(cx, |page, cx| page.set_font(self.font, zoom, cx));
        self.keep_page(cx);
        let strip = self.files_strip(cx);
        if let Some(s) = &self.session {
            s.tabs.update(cx, |tabs, cx| tabs.set_files(strip, cx));
        }
    }

    /// The window is gone.
    pub(super) fn hide_files(&mut self, cx: &mut Context<Self>) {
        self.files.shown = false;
        self.files.hub.update(cx, |hub, cx| {
            hub.close();
            hub.act(cx, |files, now| files.show(Showing::default(), now))
        });
    }

    pub(super) fn files_side(&self, cx: &gpui::App) -> Side {
        if self.files.hub.read(cx).files().git() {
            self.ui.files.side
        } else {
            Side::Files
        }
    }

    pub(super) fn files_strip(&self, cx: &gpui::App) -> FilesStrip {
        let hub = self.files.hub.read(cx);
        let files = hub.files();
        let page = files.page().map(|page| StripPage {
            title: page_title(page),
            whole: match page {
                Page::File(path) => crate::ui::files::plain(path).to_string(),
                Page::Changes => "Changes".to_owned(),
            },
            icon: match page {
                Page::File(_) => Icon::File,
                Page::Changes => Icon::Diff,
            },
            shown: self.files.shown,
            spot: hub
                .place()
                .and_then(|place| self.ui.files.tab_in(&place.env, &place.worktree))
                .map_or_else(Spot::default, |tab| tab.spot.clone()),
        });
        // A sidebar that goes for lack of room takes its button along.
        let room = self.files.room.is_some() || self.panes.files.moving();
        let button = (hub.place().is_some() && room).then(|| StripButton {
            lines: files.lines(),
            open: self.ui.files.visible,
        });
        FilesStrip {
            page,
            button,
            sidebar: self.files_in_strip(cx),
        }
    }

    /// The sidebar over the right end of the work column; the strip above goes on beneath its head.
    pub(super) fn files_sidebar(&self, s: &Session, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sides = self.panes.sides;
        if !self.panes.files.drawn() {
            return None;
        }
        // Over the terminal's scrollbar a press is the scrollbar's.
        let bar = self.shown_terminal().is_some_and(|view| view.read(cx).thumb_held());
        let handle = div()
            .id("files.resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-panel::RESIZE_HIT))
            .w(px(panel::HANDLE_WIDTH))
            .cursor(if bar {
                CursorStyle::Arrow
            } else {
                CursorStyle::ResizeColumn
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::files_resize_press));
        let sidebar = div()
            .relative()
            .w(px(sides.files_width))
            .h_full()
            .child(self.files.list.clone())
            .children(s.env().state.frozen().then(dim))
            .child(ui_id(handle, "files.resize"));
        let place = div().absolute().top_0().right_0().bottom_0();
        let place = if self.panes.files.moving() {
            place.child(cut(sidebar, Edge::Left, sides.files_width, sides.files))
        } else {
            place.child(sidebar)
        };
        Some(place.into_any_element())
    }

    // The drag on its edge.

    fn files_resize_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        // The band reaches over the terminal's scrollbar, which has the press as every other one under such a band.
        if let Some(view) = self.shown_terminal()
            && view.update(cx, |view, cx| view.press_lane(event.position, cx))
        {
            return;
        }
        self.panes.end();
        if event.click_count >= 2 {
            self.files.resize.cancel();
            self.ui.files.width = bar::DEFAULT_WIDTH;
            self.changed(cx);
        } else {
            let shown = self.files_width(cx);
            self.files.resize.press(f32::from(event.position.x), shown);
        }
        cx.notify();
    }

    pub(super) fn files_resizing(&self) -> bool {
        self.files.resize.active()
    }

    pub(super) fn files_resize_move(&mut self, x: f32) -> bool {
        self.files.resize.moved(x)
    }

    pub(super) fn files_resize_end(&mut self, cx: &mut Context<Self>) {
        if self.files.resize.active() {
            if let Some(width) = self.files.resize.release(self.ui.files.width) {
                self.ui.files.width = width;
                self.changed(cx);
            }
            cx.notify();
        }
    }

    // What the hub says, and the core.

    fn files_event(&mut self, event: HubEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            HubEvent::Ask(..) | HubEvent::Keep(..) => {}
            HubEvent::Say(env, why) => self.files_refused(&env, &why, cx),
            HubEvent::Tell(what) => self.files_notice(NoticeKind::Info, what, cx),
            HubEvent::Copied(done) => self.tell_copied(done, cx),
            HubEvent::Went => self.files_told_over(cx),
            HubEvent::OpenFile(path, line) => self.open_file(&path, line, true, window, cx),
            HubEvent::Follow(goes) => self.follow(goes, window, cx),
            HubEvent::OpenChange(id) => self.open_changes(Some((id, true)), true, window, cx),
            HubEvent::Side(side) => {
                if self.ui.files.side != side {
                    self.ui.files.side = side;
                    self.changed(cx);
                    self.sync_files(window, cx);
                }
            }
            HubEvent::Leave => self.focus_shown(window, cx),
            HubEvent::Back => {
                self.leave_files_page(window, cx);
                self.focus_shown(window, cx);
            }
            HubEvent::Menu(path) => self.open_file_menu(path, window, cx),
            HubEvent::PageMenu => self.open_changes_menu(window, cx),
            HubEvent::ListMenu => self.open_list_menu(window, cx),
            HubEvent::Run(id) => {
                self.run_action(id, window, cx);
            }
        }
    }

    /// The keys that zoom the terminal's text zoom the pages of a PDF that stand in its place; false without one.
    pub(super) fn zoom_pages(&mut self, action: ZoomAction, cx: &mut Context<Self>) -> bool {
        let steps = match action {
            ZoomAction::In => Some(1),
            ZoomAction::Out => Some(-1),
            ZoomAction::Reset => None,
        };
        self.files.page.update(cx, |page, cx| {
            let pages = page.has_pages(cx);
            if pages {
                page.zoom_pages(steps, false, cx);
            }
            pages
        })
    }

    /// A link in the file on the page was pressed.
    fn follow(&mut self, goes: Goes, window: &mut Window, cx: &mut Context<Self>) {
        match goes {
            Goes::Web(url) => {
                let server = self.files_server();
                match server.and_then(|server| crate::vm::links::refused(&url, &server)) {
                    Some(why) => self.files_notice(NoticeKind::Info, &why, cx),
                    None => cx.open_url(&url),
                }
            }
            Goes::Heading(name) => {
                self.files
                    .hub
                    .update(cx, |hub, cx| hub.act(cx, |files, _| files.go_to_heading(&name)));
            }
            Goes::File { path, line, heading } => {
                self.open_file(&path, line, true, window, cx);
                if let Some(name) = heading {
                    self.follow(Goes::Heading(name), window, cx);
                }
            }
            Goes::Folder(path) => {
                self.set_files_side(Side::Files, window, cx);
                self.files
                    .hub
                    .update(cx, |hub, cx| hub.act(cx, |files, now| files.show_dir(&path, now)));
            }
            Goes::Nowhere => {}
        }
    }

    /// The name of the server the files are on.
    fn files_server(&self) -> Option<String> {
        let spec = &self.session.as_ref()?.env().spec;
        trust::is_server(&spec.id).then(|| spec.name.clone())
    }

    /// What was refused went after all: the notice about it is no longer true.
    fn files_told_over(&mut self, cx: &mut Context<Self>) {
        let told = self.files.told.take();
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| Some(&notice.text) == told.as_ref())
        {
            self.notice = None;
            cx.notify();
        }
    }

    pub(super) fn files_notice(&mut self, kind: NoticeKind, text: &str, cx: &mut Context<Self>) {
        // Names of files and what a core says of them.
        let notice = Notice::new(kind, crate::ui::files::plain(text).to_string());
        self.files.told = Some(notice.text.clone());
        self.notice = Some(notice);
        cx.notify();
    }

    /// Something he did among the files of environment `env` came to nothing: `why`, with its name while another one shows.
    pub(super) fn files_refused(&mut self, env: &str, why: &str, cx: &mut Context<Self>) {
        let elsewhere = self
            .session
            .as_ref()
            .map(|s| s.env())
            .filter(|here| here.spec.id != env);
        let name = elsewhere.and_then(|_| self.session.as_ref()?.envs.iter().find(|conn| conn.spec.id == env));
        let text = match name.map(|conn| conn.spec.name.clone()) {
            Some(name) => Notice::new(ask::kind(why), why.to_owned()).from_elsewhere(&name).text,
            None => why.to_owned(),
        };
        self.files_notice(ask::kind(why), &text, cx);
    }

    fn ask_files(&mut self, env: &str, asks: Vec<Ask>, cx: &mut Context<Self>) {
        let mut unsent = Vec::new();
        if let Some(conn) = self
            .session
            .as_mut()
            .and_then(|s| s.envs.iter_mut().find(|conn| conn.spec.id == env))
        {
            for ask in asks {
                if !conn.ask_files(ask.clone()) {
                    let old = conn.too_old(&ask);
                    unsent.push((ask, old));
                }
            }
        }
        for (ask, old) in unsent {
            let why = Err(old.map_or_else(|| crate::vm::conn_state::not_connected(env), str::to_owned));
            self.files.hub.update(cx, |hub, cx| hub.answered(env, ask, why, cx));
        }
    }

    pub(super) fn files_answered(
        &mut self,
        env: usize,
        ask: Ask,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if matches!(ask.call, crate::vm::files::ask::Call::Icon(_)) {
            return self.icon_picture_came(env, result, cx);
        }
        let Some(env) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        self.files.hub.update(cx, |hub, cx| hub.answered(&env, ask, result, cx));
        self.files_counted(cx);
    }

    /// The core of environment `env` says that the comments of `worktree` changed.
    pub(super) fn comments_changed(&mut self, env: usize, worktree: &str, cx: &mut Context<Self>) {
        let id = self.session.as_ref().map(|s| s.envs[env].spec.id.as_str());
        let here = self.files.hub.read(cx).place();
        if here.is_some_and(|place| Some(place.env.as_str()) == id && place.worktree == worktree) {
            self.files
                .hub
                .update(cx, |hub, cx| hub.act(cx, |files, now| files.comments_changed(now)));
        }
    }

    /// The button's numbers and the tab's title may read otherwise now.
    fn files_counted(&self, cx: &mut Context<Self>) {
        let strip = self.files_strip(cx);
        if let Some(s) = &self.session {
            s.tabs.update(cx, |tabs, cx| tabs.set_files(strip, cx));
        }
    }

    /// Environment `env`'s core listed its worktrees: nothing of others is remembered.
    pub(super) fn prune_files(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(conn) = self.session.as_ref().map(|s| &s.envs[env]).filter(|conn| !conn.stale) else {
            return;
        };
        let id = &conn.spec.id;
        let listed = |worktree: &str| conn.worktrees().iter().any(|w| w.id.as_str() == worktree);
        self.ui.files.keep(id, listed);
        self.files.hub.update(cx, |hub, _| hub.forget(id, listed));
    }

    // The tab.

    /// The tab shows file `path`; `focus`: it comes to the front.
    pub(super) fn open_file(
        &mut self,
        path: &str,
        line: Option<u32>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files
            .hub
            .update(cx, |hub, cx| hub.act(cx, |files, now| files.open_file(path, line, now)));
        self.show_files_page(focus, window, cx);
    }

    /// The tab shows the changes, at the file of `id` when there is one, of its group alone when the second is true.
    pub(super) fn open_changes(
        &mut self,
        id: Option<(ChangeId, bool)>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files
            .hub
            .update(cx, |hub, cx| hub.act(cx, |files, now| files.open_changes(id, now)));
        self.show_files_page(focus, window, cx);
    }

    pub(super) fn files_page_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_files(window, cx);
        if self.session.is_some() {
            self.refresh_tabs(window, cx);
        }
        self.push_views(window, cx);
        cx.notify();
    }

    /// The keymap changed: the lists' keys and the tooltips follow.
    pub(super) fn files_keymap(&mut self, cx: &mut Context<Self>) {
        let keymap = self.keymap.clone();
        let chord = |id: &str| keymap.chord_for(id);
        let chords = [page::PREV, page::NEXT, page::SPACING, page::SPLIT, page::LOOK].map(chord);
        self.files.page.update(cx, |page, _| page.set_chords(chords));
        self.files.list.update(cx, |list, _| list.set_keymap(keymap));
    }
}

/// What the tab of the files is called.
pub(super) fn page_title(page: &Page) -> String {
    match page {
        Page::File(path) => crate::ui::files::plain(tree::name(path)).to_string(),
        Page::Changes => "Changes".to_owned(),
    }
}
