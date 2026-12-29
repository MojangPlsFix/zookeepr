//! The root's rendering: the reconnect and exited bars, the panel and its tools, the tab strip, the tree and the
//! connected work column.

use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px,
};

use super::batch::Drawn;
use super::{
    BANNER_HEIGHT, COLLAPSED_LABEL_PADDING_LEFT, COLLAPSED_LABEL_PADDING_RIGHT, COLLAPSED_TOGGLE_WIDTH, HEAD_HEIGHT,
    ICON_BOX, PANEL_TOOL, RAIL_WIDTH, RootView, Session, TERM_PADDING_X, TERM_PADDING_Y, UI_TEXT_SIZE, UiZoom, bar,
    bar_action, search,
};
use crate::icons::Icon;
use crate::ui::env_chooser::notice_row;
use crate::ui::icons::icon;
use crate::ui::motion::Leaving;
use crate::ui::projects::{EMPTY_ACTION, EMPTY_LINE};
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::Hairlines as _;
use crate::ui::window::dev_mark;
use crate::ui::{fonts, panel, panel_search, press, tabs, theme, titlebar};
use crate::vm::a11y::{Name, activates};
use crate::vm::conn_state::Banner;
use crate::vm::palette::NEW_TAB_PLACEHOLDER;
use crate::vm::rail::TOOLTIP_ENV_MENU;
use crate::vm::rail::env_label;
use crate::vm::resume::{self, Bar, BarKind};
use crate::vm::server_state::ServerBanner;
use crate::vm::tabs::{TOOLTIP_HIDE_PANEL, TOOLTIP_NEW_TAB, TOOLTIP_SHOW_PANEL};

/// Above and below the lines of a banner that wraps.
const BANNER_PADDING_Y: f32 = 4.0;
/// Between the line and the action of a work column without a project.
const EMPTY_GAP: f32 = 4.0;

impl RootView {
    /// The connection banner above the terminal (`term.banner:<key>`).
    fn banner_row(&self, banner: &Banner, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Banner::Server(banner) = banner {
            return self.server_banner(banner, window, cx).into_any_element();
        }
        let actions: Vec<AnyElement> = banner
            .actions()
            .into_iter()
            .map(|label| {
                let id = format!("term.banner.action:{label}");
                let action = label.clone();
                bar_action(
                    id,
                    label,
                    cx.listener(move |this, _, window, cx| this.banner_action(&action, window, cx)),
                )
            })
            .collect();
        ui_id(
            bar(window)
                .child(banner_glyph())
                .child(div().flex_1().text_color(theme::FG).child(banner.text()))
                .children(actions),
            format!("term.banner:{}", banner.key()),
        )
        .into_any_element()
    }

    /// The banner of a server, whose text wraps: it has a reason and a next step.
    fn server_banner(
        &self,
        banner: &ServerBanner,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let actions: Vec<AnyElement> = banner
            .actions
            .iter()
            .map(|(label, act)| {
                let act = act.clone();
                bar_action(
                    format!("term.banner.action:{label}"),
                    (*label).to_owned(),
                    cx.listener(move |this, _, window, cx| this.server_banner_act(&act, window, cx)),
                )
            })
            .collect();
        ui_id(
            bar(window)
                .h_auto()
                .min_h(px(BANNER_HEIGHT))
                .py(px(BANNER_PADDING_Y))
                .child(banner_glyph())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme::FG)
                        .child(banner.text.clone()),
                )
                .children(actions),
            format!("term.banner:{}", banner.key),
        )
    }

    /// The visible tab's bar: the exited bar (`term.exited`, AC-STATE-16) with its text and actions, or the
    /// resume-failed banner (`term.banner:resume_failed`, AC-STATE-15) in the connection banners' dress.
    fn tab_bar(&self, id: &str, tab_bar: Bar, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (action_id, root_id) = match tab_bar.kind {
            BarKind::Exited => ("term.exited.action".to_owned(), "term.exited".to_owned()),
            BarKind::Banner(key) => ("term.banner.action".to_owned(), format!("term.banner:{key}")),
        };
        let actions: Vec<AnyElement> = tab_bar
            .actions
            .into_iter()
            .map(|label| {
                let tab = id.to_owned();
                bar_action(
                    format!("{action_id}:{label}"),
                    label.to_owned(),
                    cx.listener(move |this, _, window, cx| this.exited_action(label, &tab, window, cx)),
                )
            })
            .collect();
        let row = match tab_bar.kind {
            BarKind::Exited => bar(window),
            BarKind::Banner(_) => bar(window).child(banner_glyph()),
        };
        ui_id(
            row.child(div().flex_1().text_color(theme::FG).child(tab_bar.text))
                .children(actions),
            root_id,
        )
    }

    /// The work column's terminal slot once connected: the connection banner, the exited bar of the visible tab
    /// when its program exited non-zero, then the tab's view (its last screen stays).
    fn connected_term(
        &self,
        s: &Session,
        banner: Option<Banner>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut term = div().flex_1().min_h_0().w_full().flex().flex_col();
        if let Some(banner) = &banner {
            term = term.child(self.banner_row(banner, window, cx));
        }
        term = term.children(self.config_banner(window, cx));
        if let Some(notice) = self.notice() {
            term = term.child(self.notice_row(notice, window, cx));
        }
        term = term.children(self.clone_row(s, window, cx));
        term = term.children(self.setup_bar(s, window, cx));
        let visible = s
            .active
            .as_deref()
            .and_then(|id| s.env().terminals.iter().find(|t| t.id.as_str() == id));
        if let Some(info) = visible.filter(|_| self.settings.is_none() && !self.files_page_shown())
            && let Some(tab_bar) = resume::bar(info)
        {
            term = term.child(self.tab_bar(info.id.as_str(), tab_bar, window, cx));
        }
        // The terminal area, measured each frame: a new tab's terminal starts at the grid it will show.
        let area = s.area.clone();
        let body = div().relative().flex_1().min_h_0().w_full().child(
            canvas(
                move |bounds, window, _| {
                    let size = bounds.size;
                    area.set(Some((
                        f32::from(size.width),
                        f32::from(size.height),
                        window.scale_factor(),
                    )));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        // The settings page takes the terminal's place; the area stays measured, so a new tab still fits it.
        if let Some(page) = self.settings() {
            let body = body.child(page.clone()).children(self.held_note(s, window, cx));
            return ui_id(term.child(body), "term");
        }
        // So does the page of a file or the changes.
        if self.files_page_shown() {
            let body = body.child(self.files.page.clone()).children(self.zoom_pill(window, cx));
            let body = body.children(self.held_note(s, window, cx));
            return ui_id(term.child(body), "term");
        }
        let body = match s.active.as_deref().and_then(|id| s.mirrors.element(id)) {
            Some(view) => body.child(view),
            None => body.py(px(TERM_PADDING_Y)).px(px(TERM_PADDING_X)),
        }
        .children(self.zoom_pill(window, cx))
        .children(self.held_note(s, window, cx));
        // A current worktree without tabs (AC-STATE-05): one centred text action, its chord in the tooltip.
        let body = if s.active.is_none() && self.projects.read(cx).tree().selected_id().is_some() {
            body.flex()
                .items_center()
                .justify_center()
                .child(self.new_tab_action(cx))
        } else if !self.panel_shown() && self.projects.read(cx).tree().count().is_none() {
            // The panel says so while it is shown.
            body.flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(EMPTY_GAP))
                .child(ui_id(div().text_color(theme::MUTED).child(EMPTY_LINE), "term.empty"))
                .child(Self::add_project_action(cx))
        } else {
            body
        };
        // Frozen frames are dimmed under the banner; the banner itself keeps its glyph colour (AC-STATE-08).
        let body = if s.env().state.frozen() || s.taken().is_some() {
            body.relative().child(theme::dim())
        } else {
            body
        };
        ui_id(term.child(body.children(self.sending_row(s, window, cx))), "term")
    }

    /// `New tab` (`term.new_tab`): runs `tab.new`; the tooltip carries the chord (`copy.tooltip_new_tab`).
    fn new_tab_action(&self, cx: &mut Context<Self>) -> impl IntoElement {
        ui_id(
            div()
                .id("term.new_tab")
                .text_color(theme::FG)
                .hover(|s| s.text_color(theme::FG_STRONG))
                .child(NEW_TAB_PLACEHOLDER)
                .tooltip(|_, cx| tabs::tooltip(TOOLTIP_NEW_TAB, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.run_action("tab.new", window, cx);
                })),
            "term.new_tab",
        )
    }

    /// `Add project…` (`term.add_project`) while the panel, which has it otherwise, is hidden.
    fn add_project_action(cx: &mut Context<Self>) -> impl IntoElement {
        ui_id(
            div()
                .id("term.add_project")
                .role(Role::Button)
                .aria_label(EMPTY_ACTION)
                .text_color(theme::FG)
                .hover(|s| s.text_color(theme::FG_STRONG))
                .child(EMPTY_ACTION)
                .on_click(cx.listener(|this, _, window, cx| this.open_add_project(window, cx))),
            "term.add_project",
        )
    }

    /// The panel toggle (`panel.head.hide`, or `tabs.show_panel` while disconnected).
    fn panel_toggle(
        &self,
        id: &'static str,
        width: f32,
        tooltip: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let look = (id, width, tooltip, Icon::PanelToggle);
        self.tool(look, &self.tool_focus, |this, _, cx| this.toggle_panel(cx), window, cx)
    }

    /// The selected environment's `⋯`, drawn like a tree row's only while the pointer is on the head or it has the focus.
    fn env_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = ("panel.head.more", PANEL_TOOL, TOOLTIP_ENV_MENU, Icon::More);
        let press = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(id) = this.selected_env().map(str::to_owned) {
                this.open_env_menu(&id, window, cx);
            }
        };
        let shown = self.menu_focus.is_focused(window) && window.last_input_was_keyboard();
        div()
            .flex_none()
            .opacity(if shown { 1.0 } else { 0.0 })
            .group_hover(panel::HEAD_GROUP, |d| d.opacity(1.0))
            .child(self.tool(look, &self.menu_focus, press, window, cx))
    }

    /// A tool of the panel's head: one Tab stop, the 1 px ring while focused, `Enter`/`Space` or a click runs `press`.
    fn tool(
        &self,
        (id, width, tooltip, glyph): (&'static str, f32, &'static str, Icon),
        focus: &FocusHandle,
        press: fn(&mut Self, &mut Window, &mut Context<Self>),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = Name::of(tooltip);
        let focused = focus.is_focused(window);
        ui_focus_id(
            tabs::keep_focus(div().id(id))
                .role(Role::Button)
                .aria_label(name.label)
                .when_some(name.chord, |d, chord| d.aria_keyshortcuts(chord))
                .track_focus(focus)
                .relative()
                .w(px(width))
                .h(px(PANEL_TOOL))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::FILL_HOVER))
                .child(icon(glyph, ICON_BOX, theme::MUTED))
                .when(focused && window.last_input_was_keyboard(), |d| {
                    d.child(theme::focus_ring(window))
                })
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                        cx.stop_propagation();
                        press(this, window, cx);
                    }
                }))
                // Enter and Space act on key down; GPUI's key-up click for them is ignored.
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        press(this, window, cx);
                    }
                }))
                .tooltip(move |_, cx| tabs::tooltip(tooltip, cx)),
            id,
            focused,
        )
    }

    /// The panel; `env` is the selected environment's label for the head (AC-PANEL-02), `None` before connecting;
    /// `search` says whether the search row is drawn (there is something to find); `body` is the project list or the
    /// environment's notice.
    fn panel(
        &self,
        env: Option<SharedString>,
        search: bool,
        body: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search = search.then(|| self.search_row(window, cx));
        panel::slot(
            self.shown_panel_width(),
            UiZoom::get(cx),
            panel::Head {
                menu: env.is_some().then(|| self.env_menu(window, cx)),
                name: env,
                dev: dev_mark(cx).label(),
                tool: self.panel_toggle("panel.head.hide", PANEL_TOOL, TOOLTIP_HIDE_PANEL, window, cx),
            },
            search,
            body,
            window,
        )
    }

    /// The project list, which keeps the search row's gap to the head when there is no `search` row above it.
    fn project_list(&self, search: bool, cx: &Context<Self>) -> AnyElement {
        let list = self.projects.clone();
        if search {
            return list.into_any_element();
        }
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .pt(UiZoom::px(cx, panel_search::MARGIN_BOTTOM))
            .child(list)
            .into_any_element()
    }

    /// The panel body of the selected environment: the notice of a stopped or starting distro (`Arch is stopped`, whose
    /// start is in the banner, or `Starting Arch`; AC-STATE-06, AC-STATE-07) over its cached tree when it has one
    /// (AC-STATE-25), else the project list.
    fn panel_body(
        &self,
        s: &Session,
        search: bool,
        layout: crate::vm::sections::Layout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = &s.env().spec.id;
        let now = self.now_ms_at(s, cx);
        let notice = s.rail_state(id, cx).and_then(|state| s.env().panel_notice(state, now));
        let body = match notice {
            Some(notice) => {
                let root = cx.entity().downgrade();
                let id = id.clone();
                let row = notice_row(&notice, &self.notice_focus, window, move |window, cx| {
                    // The root may be gone with its window; then nothing is started.
                    let _ = root.update(cx, |root, cx| root.start_asked(&id, window, cx));
                });
                // Without a snapshot there is no tree to show, and no project can be added to a stopped distro.
                let cached = (!s.env().projects().is_empty()).then(|| self.projects.clone());
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(row)
                    .children(cached)
                    .into_any_element()
            }
            None => self.project_list(search, cx),
        };
        // Without projects the panel shows only its empty state (no Attention or Agents) below what is pinned elsewhere.
        if self.projects.read(cx).tree().count().is_none() {
            let column = div().w_full().flex_1().min_h_0().flex().flex_col();
            return column.child(self.lists.pinned.clone()).child(body).into_any_element();
        }
        // The sections never shrink below their minimums: past that the panel scrolls (AC-PANEL-28).
        let filter = self.filter_height(window, cx);
        ui_id(
            div().id("panel.body").flex_1().min_h_0().overflow_y_scroll().child(
                div()
                    .w_full()
                    .h_full()
                    .min_h(px(filter + layout.min_body))
                    .flex()
                    .flex_col()
                    .child(self.lists.pinned.clone())
                    .child(body)
                    .child(self.lists.agents.clone()),
            ),
            "panel.body",
        )
        .into_any_element()
    }

    /// The running panel slide: whether it opens, and how far left of its place the panel is drawn now. A slide
    /// that has ended is dropped.
    fn panel_slide_now(&mut self, cx: &Context<Self>) -> Option<(bool, f32)> {
        let width = self.shown_panel_width() as f32;
        match &self.panel_slide {
            Some(p) if p.slide.running(cx) => {
                let left = p.slide.remaining(width, cx);
                Some((p.opening, if p.opening { left } else { width - left }))
            }
            _ => {
                self.panel_slide = None;
                None
            }
        }
    }

    /// The panel `slot` as it slides (`motion.panel_slide_ms`). Opening, the slot takes its width at once and
    /// the panel moves in from the left inside it, so the terminal resizes once; collapsing, the work column has
    /// the room at once and the panel moves out over its left edge, drawn after the work column, on `bg`, taking
    /// the pointer. Collapsing, the clip is only as wide as the part of the panel still in: the terminal shows to its
    /// right in every frame, not only once the slide ends (the user's "smooth then abruptly stopped").
    fn sliding(&self, slot: impl IntoElement, slide: Option<(bool, f32)>) -> AnyElement {
        let Some((opening, offset)) = slide else {
            return slot.into_any_element();
        };
        let width = self.shown_panel_width() as f32;
        let panel = div().relative().left(px(-offset)).w(px(width)).h_full().child(slot);
        let clip = div().h_full().flex_none().overflow_hidden().child(panel);
        if opening {
            clip.w(px(width)).into_any_element()
        } else {
            ui_id(
                clip.w(px((width - offset).max(0.0)))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(RAIL_WIDTH + theme::HAIRLINE))
                    .bg(theme::BG)
                    .occlude(),
                "panel.closing",
            )
            .into_any_element()
        }
    }

    fn strip(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut strip = div()
            .relative()
            .w_full()
            .h(UiZoom::px(cx, HEAD_HEIGHT))
            .flex_none()
            .flex();
        if !self.panel_shown() && !self.squeezed() {
            strip = strip.child(ui_id(
                div()
                    .relative()
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(COLLAPSED_LABEL_PADDING_LEFT))
                    .pr(px(COLLAPSED_LABEL_PADDING_RIGHT))
                    .child(self.panel_toggle(
                        "tabs.show_panel",
                        COLLAPSED_TOGGLE_WIDTH,
                        TOOLTIP_SHOW_PANEL,
                        window,
                        cx,
                    ))
                    .hairlines(theme::Sides::RIGHT, theme::LINE, window),
                "tabs.worktree",
            ));
        }
        ui_id(strip.hairlines(theme::Sides::BOTTOM, theme::LINE, window), "tabs")
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_spinner(window, cx);
        self.fit_panel(window, cx);
        self.sync_files(window, cx);
        self.time_notice(cx);
        self.fit_settings(window, cx);
        self.sync_cell(window.scale_factor());
        let tree = self.render_tree(window, cx);
        // Linux client-side decorations resize from the window edges (M1.U5).
        titlebar::resize_frame(tree, window)
    }
}

impl RootView {
    fn render_tree(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let root = div()
            .id("window.root")
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .capture_key_down(cx.listener(Self::capture_key))
            .capture_key_up(cx.listener(Self::capture_key_up))
            .capture_any_mouse_down(cx.listener(Self::note_press))
            // Nor does a press on what has no focus of its own (a banner's button, an empty place) take the keys away.
            // On the settings page it ends the typing in a field.
            .on_any_mouse_down(cx.listener(|this, _, window, _| {
                if this.settings.is_none() {
                    window.prevent_default();
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .bg(theme::BG)
            .child(press::watch());
        if !self.snapshot {
            return ui_id(root, "window.root").into_any_element();
        }
        if let Some(s) = self.session.take() {
            self.drawn = Drawn::of(&s, cx);
            let element = self.render_connected(root, &s, window, cx);
            self.session = Some(s);
            return element;
        }
        let mut row = root
            .relative()
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::resize_release))
            .flex()
            .flex_row()
            .text_color(theme::FG)
            .font(fonts::ui_font(400))
            .text_size(UiZoom::px(cx, UI_TEXT_SIZE))
            .child(ui_id(div().w(px(RAIL_WIDTH)).h_full().flex_none(), "rail"))
            .child(
                div()
                    .relative()
                    .w(px(theme::HAIRLINE))
                    .h_full()
                    .flex_none()
                    .child(theme::right_hairline(window)),
            );
        let slide = self.panel_slide_now(cx);
        let mut closing = None;
        if self.panel_shown() || slide.is_some() {
            let search = self.projects.read(cx).tree().count().is_some();
            let body = self.project_list(search, cx);
            let slot = self.sliding(self.panel(None, search, body, window, cx), slide);
            if self.panel_shown() {
                row = row.child(slot);
            } else {
                closing = Some(slot);
            }
        }
        let work = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.strip(window, cx))
            .child(ui_id(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(px(TERM_PADDING_Y))
                    .px(px(TERM_PADDING_X))
                    .children(self.zoom_pill(window, cx)),
                "term",
            ));
        row = row.child(work).children(closing);
        if self.panel_shown() {
            row = row.child(panel::resize_handle(
                self.panel_width(),
                cx.listener(Self::resize_press),
            ));
        }
        row = row.children(Leaving::drawn(&mut self.leaving, cx));
        if let Some(palette) = &self.palette {
            row = row.child(palette.clone());
        }
        if let Some(modal) = self.edit_modal() {
            row = row.child(modal.clone());
        }
        let row = row.children(self.drag_layer(cx));
        ui_id(row, "window.root").into_any_element()
    }
}

impl RootView {
    /// The layout once connected: the rail view, the panel, the tab strip view over the terminal. While the selected
    /// environment is disconnected the terminal and the tree are frozen and dimmed, and nothing that can be used.
    fn render_connected(
        &mut self,
        root: gpui::Stateful<gpui::Div>,
        s: &Session,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = self.now_ms_at(s, cx);
        let state = &s.env().state;
        let banner = s.banner(now);
        let frozen = state.frozen();
        let mut row = root
            .relative()
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::resize_release))
            .flex()
            .flex_row()
            .text_color(theme::FG)
            .font(fonts::ui_font(400))
            .text_size(UiZoom::px(cx, UI_TEXT_SIZE))
            .child(s.rail.clone());
        let slide = self.panel_slide_now(cx);
        let mut closing = None;
        if self.panel_shown() || slide.is_some() {
            let env = env_label(&s.env().spec.id, &s.env().spec.name);
            let layout = self.layout_sections(window, cx);
            let search = search::searchable(s, cx);
            let slot = div().relative().h_full().flex_none().child(self.panel(
                Some(env.into()),
                search,
                self.panel_body(s, search, layout, window, cx),
                window,
                cx,
            ));
            let slot = self.sliding(slot, slide);
            if self.panel_shown() {
                row = row.child(slot);
            } else {
                closing = Some(slot);
            }
        }
        let term = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.connected_term(s, banner, window, cx));
        // Under the strip, which goes on over the sidebar.
        let beside = div().w(px(self.files_width(cx) as f32)).flex_none();
        let term = div().flex_1().min_h_0().w_full().flex().child(term).child(beside);
        let work = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(s.tabs.clone())
            .child(term)
            .children(self.files_sidebar(s, cx));
        let closing_over = closing.is_some();
        row = row.child(work).children(closing);
        if self.panel_shown() {
            row = row.child(panel::resize_handle(
                self.panel_width(),
                cx.listener(Self::resize_press),
            ));
        }
        if let Some(usage) = self.usage_popover() {
            row = row.child(usage.clone());
        }
        row = row.children(self.update_card().cloned());
        // Everything that can be over the terminal while the pointer still reaches it: a link there tells its address. What
        // follows covers the window and takes the pointer.
        let leaving = Leaving::drawn(&mut self.leaving, cx);
        let floated = frozen
            || s.taken().is_some()
            || closing_over
            || !leaving.is_empty()
            || self.zoom_pill.is_some()
            || self.usage_popover().is_some()
            || self.update_card().is_some();
        if let Some(view) = s.active.as_deref().and_then(|id| s.mirrors.view(id)) {
            view.update(cx, |view, _| view.set_floated(floated));
        }
        row = row.children(leaving);
        if let Some(skills) = &self.skills {
            row = row.child(skills.clone());
        }
        row = row.children(self.errors.view().cloned());
        if let Some(palette) = &self.palette {
            row = row.child(palette.clone());
        }
        row = row.children(self.server_dialog().cloned());
        if let Some(dialog) = &self.dialog {
            row = row.child(dialog.clone());
        }
        if let Some(modal) = self.edit_modal() {
            row = row.child(modal.clone());
        }
        row = row.children(self.ask_view().cloned());
        let row = row.children(self.drag_layer(cx));
        ui_id(row, "window.root").into_any_element()
    }

    pub(super) fn now_ms_at(&self, s: &Session, cx: &gpui::App) -> u64 {
        let elapsed = cx.background_executor().now().saturating_duration_since(s.epoch);
        u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
    }
}

/// The icon at the start of a banner (`icons.disconnected` in `colors.error`).
pub(super) fn banner_glyph() -> impl IntoElement {
    icon(Icon::Disconnected, ICON_BOX, theme::ERROR.color)
}
