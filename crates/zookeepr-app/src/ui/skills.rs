//! The Agents page (M3.U12, D47; `docs/mockups/skills-page.html`): a modal over the dimmed window with one section per
//! environment and, for a connected one, a row for each harness found there; under them `Set up all` and what it did,
//! and `Update agents`. In a narrow window a row's status and action go below its name, and the footer's buttons below
//! its line.
//!
//! Paints a [`Page`] and decides nothing: which stops exist, what Enter on one asks for and how the answers merge
//! are in `vm/skills.rs`. The view emits [`SkillsEvent::Run`] for a click or Enter that asks for a request or for
//! a distro start, and [`SkillsEvent::Close`] for Escape, the close button and the scrim; the root view sends
//! the requests and restores focus to the invoker.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, prelude::FluentBuilder as _, px,
};
use zookeepr_proto::setup::SetupState;

use crate::icons::Icon;
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::scrollbar::scrollbar;
use crate::ui::tabs;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::{mono_font, tabular_font, ui_font},
    icons::icon,
    test_ids::ui_id,
    theme,
};
use crate::vm::harness_versions::Shown;
use crate::vm::setup::{RUNNING, Run, SET_UP_ALL, SUMMARY_MS};
use crate::vm::skills::{
    ABOUT, Body, CANCEL, COPY, Command, NONE, Page, PageKey, Row, Section, Stop, TITLE, UPDATE, UPDATE_ALL,
    UPDATE_SESSIONS, status_label,
};

// `skills-page.html`: `.modal.skills` and its children.
const WIDTH: f32 = 736.0;
const TOP: f32 = 160.0;
/// In a window lower than the mockup's the box starts at the same share of its height.
const TOP_SHARE: f32 = 0.2;
/// Space kept beside the box in a window narrower than it.
const SIDE_MARGIN: f32 = 16.0;
/// A box narrower than this has no room for a row's status and action beside its name.
const NARROW: f32 = 560.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 15.0;
const TITLE_WEIGHT: u16 = 600;
const BODY_SIZE: f32 = 13.0;
const NOTE_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 20.0;
const NOTE_LINE_HEIGHT: f32 = 16.0;
const SECTION_GAP: f32 = 16.0;
const HEADER_HEIGHT: f32 = 24.0;
const ROW_GAP: f32 = 8.0;
const COLUMN_GAP: f32 = 8.0;
const STATUS_WIDTH: f32 = 136.0;
/// Fits the longest labels, `Update setup` and `Update agents`.
const ACTION_WIDTH: f32 = 104.0;
const ACTION_HEIGHT: f32 = 28.0;
const NOTICE_HEIGHT: f32 = 24.0;
const ICON_BOX: f32 = 14.0;
const ICON_GAP: f32 = 4.0;
/// Space kept below the modal.
const BOTTOM_MARGIN: f32 = 24.0;
/// Codicon `close`, `check`, `arrow-circle-up`-like `ebff`, `edit`-like `ea73` (skills-page.html `STATUS`).
const LOADING: &str = "Reading agents";
/// Between the sections and the footer.
const FOOTER_GAP: f32 = 12.0;

/// What the page tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillsEvent {
    /// A request or a start the host carries out.
    Run(Command),
    Close,
}

pub struct SkillsView {
    page: Page,
    focus: FocusHandle,
    /// The open and close slides.
    slides: OverlaySlide,
    /// The sections' list, which scrolls in a short window.
    scroll: ScrollHandle,
    /// A key moved the focus: its row scrolls into view with the next frame.
    reveal: bool,
    /// The next look at the versions of an environment that is updated from elsewhere.
    rereads: BTreeMap<usize, Task<()>>,
    /// The end of a summary that goes by itself, while it shows.
    passing: Option<Task<()>>,
}

impl SkillsView {
    /// Builds the overlay over `page`; the host focuses [`Focusable::focus_handle`] after opening.
    pub fn new(page: Page, cx: &mut Context<Self>) -> Self {
        Self {
            page,
            focus: cx.focus_handle(),
            slides: OverlaySlide::default(),
            scroll: ScrollHandle::new(),
            reveal: false,
            rereads: BTreeMap::new(),
            passing: None,
        }
    }

    /// The page opened: it slides in.
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slides.open(cx);
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    /// Changes the page (an answer arrived, an environment changed) and repaints.
    pub fn update_page<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Page) -> R) -> R {
        let result = f(&mut self.page);
        cx.notify();
        result
    }

    /// `task` reads the versions of environment `env` later; it replaces the one before, and `None` ends it.
    pub fn reread(&mut self, env: usize, task: Option<Task<()>>) {
        match task {
            Some(task) => self.rereads.insert(env, task),
            None => self.rereads.remove(&env),
        };
    }

    /// The page closes: it still slides out, but reads nothing more and changes no more.
    pub fn end_timers(&mut self) {
        self.rereads.clear();
        self.passing = None;
    }

    /// A "Set up all" started (`None`), or ended: what it did shows, for [`SUMMARY_MS`] when nothing in it needs the
    /// user.
    pub fn ran(&mut self, ended: Option<&Run>, cx: &mut Context<Self>) {
        self.page.ran(ended);
        self.passing = self.page.summary_passes().then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(SUMMARY_MS)).await;
                crate::ui::press::released(cx).await;
                // The page may be gone, and the summary with it.
                let _ = this.update(cx, |this, cx| {
                    this.page.drop_summary();
                    this.passing = None;
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    /// Whether a summary is about to go by itself, for tests.
    pub fn summary_timed(&self) -> bool {
        self.passing.is_some()
    }

    /// What the page asked for goes to the host; a summary it took away needs no timer.
    fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.page.summary().is_none() {
            self.passing = None;
        }
        cx.emit(SkillsEvent::Run(command));
    }

    /// Whether the versions of an environment are read again on their own, for tests.
    pub fn rereads(&self) -> bool {
        !self.rereads.is_empty()
    }

    /// A key from the root dispatcher (see [`PageKey::from_chord`]).
    pub fn handle_key(&mut self, key: PageKey, cx: &mut Context<Self>) {
        match key {
            PageKey::Next => self.page.step(true),
            PageKey::Prev => self.page.step(false),
            PageKey::Activate => {
                if let Some(command) = self.page.activate_focused() {
                    self.run(command, cx);
                }
            }
            PageKey::Close => cx.emit(SkillsEvent::Close),
        }
        self.reveal = true;
        cx.notify();
    }

    /// A click on `stop`: focuses it and runs it.
    fn click(&mut self, stop: &Stop, cx: &mut Context<Self>) {
        self.page.focus_on(stop);
        if let Some(command) = self.page.activate(stop) {
            self.run(command, cx);
        }
        cx.notify();
    }

    fn focused(&self, stop: &Stop) -> bool {
        self.page.focused().as_ref() == Some(stop)
    }

    fn header(&self, section: &Section) -> impl IntoElement {
        let stopped = matches!(section.body, Body::Stopped(_) | Body::Starting(_));
        ui_id(
            div()
                .h(px(HEADER_HEIGHT))
                .flex()
                .items_center()
                .font(ui_font(500))
                .text_size(px(NOTE_SIZE))
                .text_color(if stopped { theme::FAINT } else { theme::MUTED })
                .child(SharedString::from(section.label.clone())),
            format!("skills.env:{}", section.env),
        )
    }

    fn icons(row: &Row) -> impl IntoElement {
        div().flex_none().flex().gap(px(ICON_GAP)).children(
            row.icons()
                .iter()
                .map(|harness| icon(harness.icon(), ICON_BOX, theme::MUTED)),
        )
    }

    fn status(env: &str, row: &Row, narrow: bool) -> impl IntoElement {
        let (glyph, ink) = match row.state {
            SetupState::NotInstalled => (None, theme::MUTED),
            SetupState::Installed => (Some(Icon::Check), theme::DONE.color),
            SetupState::UpdateAvailable => (Some(Icon::Update), theme::BLOCKED.color),
            SetupState::Modified => (Some(Icon::Modified), theme::MUTED),
            SetupState::Failed => (Some(Icon::Disconnected), theme::ERROR.color),
            SetupState::Unknown => (None, theme::MUTED),
        };
        ui_id(
            div()
                .when(!narrow, |d| d.w(px(STATUS_WIDTH)))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(COLUMN_GAP))
                .text_color(if glyph.is_some() { theme::FG } else { theme::MUTED })
                .children(glyph.map(|g| icon(g, ICON_BOX, ink)))
                .child(status_label(row.state)),
            format!("skills.row.status:{env}:{}", row.key),
        )
    }

    /// The setup's action; it waits while the harness itself is updated.
    fn action(
        &self,
        section: &Section,
        row: &Row,
        updating: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(action) = row.action else {
            return div().w(px(ACTION_WIDTH)).flex_none().into_any_element();
        };
        let stop = Stop::Action {
            env: section.env.clone(),
            key: row.key.clone(),
        };
        let label = action.label();
        let name = action.name(&format!("{} in {}", row.name, section.label));
        self.button(stop, (label, name), (ACTION_WIDTH, row.busy || updating), window, cx)
    }

    /// The button of `stop`; muted while what it asked for runs (`busy`).
    fn button(
        &self,
        stop: Stop,
        (label, name): (&'static str, String),
        (width, busy): (f32, bool),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let focused = self.focused(&stop);
        let id = stop.id();
        ui_id(
            div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(name)
                .relative()
                .w(px(width))
                .h(px(ACTION_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_color(if focused { theme::FG_STRONG } else { theme::FG })
                .when(busy, |d| d.text_color(theme::MUTED))
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(label)
                .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click(&stop, cx))),
            id,
        )
        .into_any_element()
    }

    /// A small button without a frame, beside what it acts on: the harness's own `Update` and `Copy`, which the framed
    /// setup button is not to be mistaken for.
    fn word(
        &self,
        stop: Stop,
        (label, name): (&'static str, String),
        busy: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let focused = self.focused(&stop);
        let id = stop.id();
        ui_id(
            div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(name)
                .relative()
                .h(px(LINE_HEIGHT))
                .px(px(COLUMN_GAP))
                .flex_none()
                .flex()
                .items_center()
                .rounded(px(theme::RADIUS_MAX))
                .text_size(px(BODY_SIZE))
                .font(ui_font(400))
                .text_color(if busy { theme::MUTED } else { theme::FG })
                .when(!busy, |d| {
                    d.hover(|s| s.bg(theme::FILL_HOVER).text_color(theme::FG_STRONG))
                })
                .child(label)
                .when(focused, |d| d.child(theme::focus_ring(window)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click(&stop, cx))),
            id,
        )
        .into_any_element()
    }

    /// The harness's version behind its name, and its `Update` or how far that is.
    fn version(
        &self,
        section: &Section,
        row: &Row,
        shown: &Shown,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let (env, key) = (&section.env, &row.key);
        let version = shown.version.clone().map(|version| {
            ui_id(
                div()
                    .font(tabular_font(400))
                    .text_size(px(NOTE_SIZE))
                    .text_color(theme::MUTED)
                    .child(version),
                format!("skills.row.version:{env}:{key}"),
            )
            .into_any_element()
        });
        let place = format!("{} in {}", row.name, section.label);
        let label = shown.word().map(|word| {
            let to = shown.update_to.as_deref().unwrap_or_default();
            let name = match word {
                CANCEL => format!("{word} the update of {place}"),
                UPDATE_SESSIONS => format!("{word}: {place} to {to}, {} open", shown.sessions),
                UPDATE => format!("{word} {place} to {to}"),
                _ => format!("{word} {place}"),
            };
            (word, name)
        });
        let update = label.map(|label| {
            let stop = Stop::Update {
                env: env.clone(),
                key: key.clone(),
            };
            self.word(stop, label, shown.progress.is_some() || row.busy, window, cx)
        });
        version.into_iter().chain(update).collect()
    }

    /// A line under a row's name.
    fn note(id: String, text: String, alert: bool, detail: String) -> gpui::AnyElement {
        ui_id(
            div()
                .id(SharedString::from(id.clone()))
                .text_size(px(NOTE_SIZE))
                .line_height(px(NOTE_LINE_HEIGHT))
                .text_color(if alert { theme::BLOCKED.color } else { theme::MUTED })
                .child(SharedString::from(text))
                .when(!detail.is_empty(), |d| {
                    d.tooltip(move |_, cx| tabs::tooltip(&detail, cx))
                }),
            id,
        )
        .into_any_element()
    }

    fn row(
        &self,
        section: &Section,
        row: &Row,
        narrow: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (env, key) = (&section.env, &row.key);
        let shown = section.shown(key).unwrap_or_default();
        // A row without an action is itself the stop.
        let stop = Stop::Row {
            env: env.to_owned(),
            key: row.key.clone(),
        };
        let cursor = row.action.is_none() && self.focused(&stop);
        let setup = row.error.as_ref().or(row.note.as_ref()).map(|note| {
            let what = if row.error.is_some() { "error" } else { "note" };
            let alert = row.error.is_some() || row.state == SetupState::Failed;
            Self::note(
                format!("skills.row.{what}:{env}:{key}"),
                note.clone(),
                alert,
                String::new(),
            )
        });
        let version = self.version(section, row, &shown, window, cx);
        let notes = shown.notes.into_iter().enumerate().map(|(i, note)| {
            let id = format!("skills.row.version.note:{env}:{key}:{i}");
            Self::note(id, note.text, note.alert, note.detail)
        });
        let command = shown.command.map(|command| {
            let stop = Stop::Copy {
                env: env.clone(),
                key: key.clone(),
            };
            let name = format!("{COPY} the command that updates {} in {}", row.name, section.label);
            let text = div()
                .min_w_0()
                .font(mono_font(false))
                .text_size(px(NOTE_SIZE))
                .line_height(px(NOTE_LINE_HEIGHT))
                .text_color(theme::FG)
                .child(command);
            div()
                .flex()
                .items_center()
                .child(ui_id(text, format!("skills.row.command:{env}:{key}")))
                .child(self.word(stop, (COPY, name), false, window, cx))
        });
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(px(LINE_HEIGHT))
                    .line_height(px(LINE_HEIGHT))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(COLUMN_GAP))
                    .text_color(theme::FG)
                    .child(SharedString::from(row.name.clone()))
                    .children(version),
            )
            .children(setup)
            .children(notes)
            .children(command);
        // The files it is made of: there to look up, not to read past.
        let files = row.files(&section.home);
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .child(Self::icons(row))
            .child(names);
        let updating = shown.progress.is_some();
        let controls = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .child(Self::status(env, row, narrow))
            .child(self.action(section, row, updating, window, cx));
        ui_id(
            div()
                .id(SharedString::from(format!("skills.row:{env}:{key}")))
                .relative()
                .flex()
                .map(|d| {
                    if narrow {
                        d.flex_col()
                    } else {
                        d.items_center().gap(px(COLUMN_GAP))
                    }
                })
                .py(px(4.0))
                .text_size(px(BODY_SIZE))
                .child(if narrow { main.flex_none() } else { main })
                .child(if narrow {
                    controls.pl(px(ICON_BOX + COLUMN_GAP))
                } else {
                    controls
                })
                .when(cursor, |d| d.child(theme::focus_ring(window)))
                .when(!files.is_empty(), |d| d.tooltip(move |_, cx| tabs::tooltip(&files, cx)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.page.focus_on(&stop);
                    cx.notify();
                })),
            format!("skills.row:{env}:{key}"),
        )
        .into_any_element()
    }

    /// The line of a section that has no rows: loading, failed, starting, or the stopped distro's start line.
    fn line(&self, section: &Section, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let env = &section.env;
        match &section.body {
            Body::Rows(_) => div().into_any_element(),
            Body::Loading => Self::muted_line(format!("skills.loading:{env}"), LOADING.to_owned()),
            Body::Failed(message) => Self::muted_line(format!("skills.failed:{env}"), message.clone()),
            Body::Starting(text) => Self::muted_line(format!("skills.starting:{env}"), text.clone()),
            Body::Stopped(text) => {
                let stop = Stop::Notice { env: env.clone() };
                let cursor = self.focused(&stop);
                let id = stop.id();
                ui_id(
                    div()
                        .id(SharedString::from(id.clone()))
                        .relative()
                        .h(px(NOTICE_HEIGHT))
                        .px(px(COLUMN_GAP))
                        .flex()
                        .items_center()
                        .text_color(theme::FG)
                        .hover(|s| s.bg(theme::FILL_HOVER))
                        .child(SharedString::from(text.clone()))
                        .when(cursor, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                    .border(theme::hairline(window))
                                    .border_color(theme::MUTED),
                            )
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.click(&stop, cx))),
                    id,
                )
                .into_any_element()
            }
        }
    }

    fn muted_line(id: String, text: String) -> gpui::AnyElement {
        ui_id(
            div()
                .h(px(NOTICE_HEIGHT))
                .px(px(COLUMN_GAP))
                .flex()
                .items_center()
                .text_color(theme::MUTED)
                .child(SharedString::from(text)),
            id,
        )
        .into_any_element()
    }

    /// What the list holds, top to bottom: each section's head, then its rows. Every row is a child of the scrolling
    /// list, so that it can be scrolled to; with it, the index of the one the focus is in.
    fn list(&self, narrow: bool, window: &Window, cx: &mut Context<Self>) -> (Vec<gpui::AnyElement>, Option<usize>) {
        let focus = self.page.focused();
        let mut list: Vec<gpui::AnyElement> = Vec::new();
        let mut focused = None;
        for section in self.page.sections() {
            let head = div()
                .flex()
                .flex_col()
                .gap(px(ROW_GAP))
                .when(!list.is_empty(), |d| d.pt(px(SECTION_GAP)))
                .child(self.header(section))
                .children(section.note.map(|note| {
                    ui_id(
                        div()
                            .text_size(px(NOTE_SIZE))
                            .line_height(px(NOTE_LINE_HEIGHT))
                            .text_color(theme::MUTED)
                            .child(note),
                        format!("skills.env.note:{}", section.env),
                    )
                }));
            list.push(head.into_any_element());
            let rows: Vec<(Option<&str>, gpui::AnyElement)> = match &section.body {
                Body::Rows(rows) if rows.is_empty() => {
                    let id = format!("skills.none:{}", section.env);
                    vec![(None, Self::muted_line(id, NONE.to_owned()))]
                }
                Body::Rows(rows) => rows
                    .iter()
                    .map(|row| (Some(row.key.as_str()), self.row(section, row, narrow, window, cx)))
                    .collect(),
                _ => vec![(None, self.line(section, window, cx))],
            };
            for (key, row) in rows {
                if focus.as_ref().is_some_and(|stop| stop.is_in(&section.env, key)) {
                    focused = Some(list.len());
                }
                list.push(div().flex_none().pt(px(ROW_GAP)).child(row).into_any_element());
            }
        }
        (list, focused)
    }

    /// Under the sections: what the last "Set up all" did, its button and `Update agents`, each while there is
    /// something to do.
    fn footer(&self, narrow: bool, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let running = self.page.running();
        let summary = if running { Some(RUNNING) } else { self.page.summary() };
        if summary.is_none() && !self.page.offers_all() && !self.page.offers_updates() {
            return None;
        }
        let line = summary.map(|line| ui_id(div().child(SharedString::from(line.to_owned())), "skills.summary"));
        let mut buttons = Vec::new();
        for (stop, label, offered, busy) in [
            (
                Stop::UpdateAll,
                UPDATE_ALL,
                self.page.offers_updates(),
                self.page.updates_run(),
            ),
            (Stop::InstallAll, SET_UP_ALL, self.page.offers_all(), running),
        ] {
            if offered {
                buttons.push(self.button(stop, (label, label.to_owned()), (ACTION_WIDTH, busy), window, cx));
            }
        }
        Some(
            div()
                .mt(px(FOOTER_GAP))
                .flex_none()
                .min_h(px(ACTION_HEIGHT))
                .flex()
                .map(|d| if narrow { d.flex_col() } else { d.items_center() })
                .gap(px(COLUMN_GAP))
                .text_size(px(BODY_SIZE))
                .line_height(px(LINE_HEIGHT))
                .children(line.map(|line| div().min_w_0().when(!narrow, |d| d.flex_1()).child(line)))
                .when(!buttons.is_empty(), |d| {
                    let row = div().flex_none().ml_auto().flex().gap(px(COLUMN_GAP));
                    d.child(row.children(buttons))
                }),
        )
    }
}

impl EventEmitter<SkillsEvent> for SkillsView {}

impl Slides for SkillsView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl Focusable for SkillsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SkillsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = ui_id(
            div()
                .font(ui_font(TITLE_WEIGHT))
                .text_size(px(TITLE_SIZE))
                .line_height(px(LINE_HEIGHT))
                .text_color(theme::FG_STRONG)
                .child(TITLE),
            "skills.title",
        );
        let close = ui_id(
            div()
                .id("skills.close")
                .role(Role::Button)
                .aria_label("Close")
                .absolute()
                .top(px(14.0))
                .right(px(12.0))
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(icon(Icon::Close, 12.0, theme::MUTED))
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SkillsEvent::Close))),
            "skills.close",
        );
        let about = div()
            .text_size(px(BODY_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(theme::MUTED)
            .child(ABOUT);
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 2.0 * SIDE_MARGIN).min(WIDTH);
        let top = (f32::from(viewport.height) * TOP_SHARE).min(TOP);
        let narrow = width < NARROW;
        let (list, focused) = self.list(narrow, window, cx);
        if std::mem::take(&mut self.reveal)
            && let Some(row) = focused
        {
            self.scroll.scroll_to_item(row);
        }
        let footer = self.footer(narrow, window, cx);
        let room = f32::from(viewport.height) - top - BOTTOM_MARGIN;
        let body = div()
            .id("skills.body")
            .mt(px(PADDING))
            .min_h(px(HEADER_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .children(list);
        let modal = div()
            .id("skills.page")
            .relative()
            .w(px(width))
            .max_h(px(room))
            .flex()
            .flex_col()
            .p(px(PADDING))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .text_size(px(BODY_SIZE))
            .text_color(theme::FG)
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(title)
            .child(close)
            .child(about)
            .child(body)
            .children(footer)
            .child(scrollbar("skills.scrollbar", &self.scroll))
            .hairline_frame(theme::LINE_STRONG, window);
        let modal = self.slides.place(modal, cx);
        div()
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .children(
                self.slides.scrim(ui_id(
                    div()
                        .id("skills.scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(SkillsEvent::Close))),
                    "skills.scrim",
                )),
            )
            .child(
                div()
                    .absolute()
                    .top(px(top))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .child(ui_id(modal, "skills.page")),
            )
    }
}
