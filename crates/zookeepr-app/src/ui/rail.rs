//! The environment rail (M1.U16, D26, R11): a 44 px column of environment buttons with attention badges, usage and
//! settings at the bottom, the search on top while the panel is hidden, and a 1 px hairline on its right edge.
//!
//! Layout follows `docs/mockups/layout-c3.html`; every value comes from `vm::rail` (the `ui-spec` metrics) and
//! `ui::theme`. This file only paints `RailModel` and forwards input: which buttons exist, their ink, the
//! badge text and what a key does are decided in `vm/rail.rs`. The view emits [`RailAction`]s; the root view
//! subscribes (the settings page, the search and the usage popover are wired by their own tasks).
//!
//! The badge and usage numbers and the tooltip text follow the UI zoom ([`UiZoom`]); the usage button grows by
//! what its number line grew. The rail width and the icons stay.

use std::collections::BTreeMap;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle,
    HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::menu;
use crate::ui::theme::Hairlines as _;
use crate::{
    icons::Icon,
    ui::{
        actions::is_menu_key,
        fonts::{tabular_font, ui_font},
        icons,
        picture::picture,
        root::UiZoom,
        scrollbar::scrollbar,
        tabs::keep_focus,
        test_ids::{ui_focus_id, ui_id},
        theme::{self, Color, RowState},
    },
    vm::a11y::Name,
    vm::rail::{
        BADGE_BOTTOM, BADGE_RIGHT, BUTTON, BUTTON_RADIUS, DIVIDER_BOTTOM, DONE_DOT, ENV_ICON, EnvButton, EnvIcon, GAP,
        GROUP_SPACING, Mark, Nav, NavKey, PADDING_BOTTOM, PADDING_TOP, RailModel, SERVER_ICON_WIDTH, SERVER_LETTERS,
        Stop, Tone, Tooltip, USAGE_BUTTON_HEIGHT, USAGE_BUTTON_WIDTH, USAGE_GAP, USAGE_ICON, WIDTH,
    },
    vm::tree::IconDraw,
    vm::usage::{provider_icon, provider_id},
};

pub use crate::vm::rail::RailAction;

/// Rail line height of the 11 px badge and usage numbers (`type.roles.rail_number`, c3:45).
const NUMBER_LINE: f32 = 12.0;
const NUMBER_SIZE: f32 = 11.0;
/// Tooltip text (`type.roles.secondary` size) and padding (spacing scale 4/8).
const TOOLTIP_SIZE: f32 = 12.0;

/// A usage button's height at the current UI zoom: its number line grows with the text.
pub fn usage_button_height(cx: &App) -> f32 {
    USAGE_BUTTON_HEIGHT + (UiZoom::get(cx).scaled(NUMBER_LINE) - NUMBER_LINE)
}

/// `tone` as a theme colour.
fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::FgStrong => theme::FG_STRONG,
        Tone::Fg => theme::FG,
        Tone::Muted => theme::MUTED,
        Tone::Faint => theme::FAINT,
        Tone::Blocked => theme::BLOCKED.color,
        Tone::Error => theme::ERROR.color,
    }
}

/// How much of the user's picture shows while its environment is not connected; a glyph is `faint` then.
const DIMMED_IMAGE: f32 = 0.4;

/// The icon an environment has by itself: its system's, or a server's letters in a frame, which no distro has.
pub(crate) fn env_icon(icon: EnvIcon, ink: Color, window: &Window) -> AnyElement {
    let EnvIcon::Server(mark) = icon else {
        return icons::icon(icon.icon().unwrap_or(Icon::EnvLinux), ENV_ICON, ink).into_any_element();
    };
    letters(mark, ink).hairline_frame(ink, window).into_any_element()
}

/// [`env_icon`] in the middle of a picture's place, where no window is at hand.
fn env_icon_box(icon: EnvIcon, ink: Color) -> impl Fn() -> AnyElement {
    move || {
        let own = match icon {
            EnvIcon::Server(mark) => letters(mark, ink).border_1().border_color(ink).into_any_element(),
            icon => icons::icon(icon.icon().unwrap_or(Icon::EnvLinux), ENV_ICON, ink).into_any_element(),
        };
        let place = div().size_full().flex().items_center().justify_center();
        place.child(own).into_any_element()
    }
}

fn letters(mark: Mark, ink: Color) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .w(px(SERVER_ICON_WIDTH))
        .h(px(ENV_ICON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(BUTTON_RADIUS))
        .font(ui_font(600))
        .text_size(px(SERVER_LETTERS))
        .line_height(px(ENV_ICON))
        .text_color(ink)
        .child(mark.text())
}

/// The rail view. Owns one focus handle per button; the root owns the data and calls [`Rail::set_model`].
pub struct Rail {
    model: RailModel,
    focus: BTreeMap<Stop, FocusHandle>,
    /// How much of the search button is in, 0 to 1: it comes as the panel goes, and what is below it moves along.
    search_part: f32,
    /// The environments and `+`: they scroll where the window is too low for all.
    scroll: ScrollHandle,
    /// The button that had the keyboard in the last frame.
    focused: Option<Stop>,
    /// The environment being dragged, and the place it would get.
    drag: Option<(String, usize)>,
}

/// The GPUI drag payload of an environment; the rail shows it at its new place meanwhile.
struct DraggedEnv;

/// What GPUI draws at the pointer while dragging: nothing.
struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl EventEmitter<RailAction> for Rail {}

impl Rail {
    pub fn new(model: RailModel, cx: &mut Context<Self>) -> Rail {
        let mut rail = Rail {
            model,
            focus: BTreeMap::new(),
            search_part: 1.0,
            scroll: ScrollHandle::new(),
            focused: None,
            drag: None,
        };
        rail.sync_focus_handles(cx);
        rail.reveal(rail.shown_env());
        rail
    }

    pub fn model(&self) -> &RailModel {
        &self.model
    }

    /// Replaces what the rail shows (a status event, a selection change, discovery); focus handles of buttons
    /// that survive are kept, so keyboard focus stays put.
    pub fn set_model(&mut self, model: RailModel, cx: &mut Context<Self>) {
        if self.model != model {
            let before = self.shown_env();
            self.model = model;
            if self.shown_env() != before {
                self.reveal(self.shown_env());
            }
            self.sync_focus_handles(cx);
            cx.notify();
        }
    }

    fn shown_env(&self) -> Option<Stop> {
        self.model.selected().map(|env| Stop::Env(env.id.clone()))
    }

    /// Scrolls the button of `stop` into view, if it is one of those that scroll.
    fn reveal(&self, stop: Option<Stop>) {
        let envs = &self.model.envs;
        let at = match stop {
            Some(Stop::Env(id)) => envs.iter().position(|env| env.id == id),
            Some(Stop::Add) => Some(envs.len()),
            _ => None,
        };
        if let Some(at) = at {
            self.scroll.scroll_to_item(at);
        }
    }

    /// Shows the search button with `tooltip`, or takes it away: the panel was hidden or shown (AC-RAIL-20).
    pub fn set_search(&mut self, tooltip: Option<String>, cx: &mut Context<Self>) {
        if self.model.search != tooltip {
            self.model.search = tooltip;
            self.sync_focus_handles(cx);
            cx.notify();
        }
    }

    pub fn set_search_part(&mut self, part: f32, cx: &mut Context<Self>) {
        if self.search_part != part {
            self.search_part = part;
            cx.notify();
        }
    }

    /// Shows the count of new errors above the gear; none at 0.
    pub fn set_errors(&mut self, errors: usize, cx: &mut Context<Self>) {
        if self.model.errors != errors {
            self.model.errors = errors;
            self.sync_focus_handles(cx);
            cx.notify();
        }
    }

    /// The environments in the order they would have if the drag ended now.
    fn drawn_envs(&self) -> Vec<EnvButton> {
        let mut envs = self.model.envs.clone();
        if let Some((id, to)) = &self.drag
            && let Some(from) = envs.iter().position(|env| env.id == *id)
        {
            let env = envs.remove(from);
            envs.insert((*to).min(envs.len()), env);
        }
        envs
    }

    /// The pointer drags an environment `y` px below the top of the first one.
    fn drag_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let Some((_, to)) = self.drag.as_mut() else { return };
        let place = (y / (BUTTON + GAP)).max(0.0) as usize;
        let place = place.min(self.model.envs.len().saturating_sub(1));
        if std::mem::replace(to, place) != place {
            cx.notify();
        }
    }

    /// The button came up, `on_envs` or beside them. GPUI takes a press that travels a few px for a drag and drops its
    /// click, so one that ends at its own place selects like a click.
    fn finish_drag(&mut self, on_envs: bool, cx: &mut Context<Self>) {
        let Some((id, to)) = self.drag.take() else { return };
        match self.model.envs.get(to) {
            Some(env) if env.id != id => cx.emit(RailAction::Move { id, to }),
            Some(_) if on_envs => cx.emit(RailAction::SelectEnv(id)),
            _ => {}
        }
        cx.notify();
    }

    /// Moves keyboard focus to `stop`, as the arrow keys do; false when the rail has no such button.
    pub fn focus_stop(&self, stop: &Stop, window: &mut Window, cx: &mut App) -> bool {
        match self.focus.get(stop) {
            Some(handle) => {
                handle.focus(window, cx);
                true
            }
            None => false,
        }
    }

    /// The button that has keyboard focus, if any (the keyboard-walk scenarios record it).
    pub fn focused_stop(&self, window: &Window) -> Option<Stop> {
        self.focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(stop, _)| stop.clone())
    }

    fn sync_focus_handles(&mut self, cx: &mut Context<Self>) {
        let stops = self.model.stops();
        self.focus.retain(|stop, _| stops.contains(stop));
        for stop in stops {
            self.focus
                .entry(stop)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
    }

    /// One 32-wide button of the rail: fill, keyboard ring, tooltip, click and key handling around `content`.
    fn button(
        &self,
        stop: Stop,
        size: (f32, f32),
        selected: bool,
        content: Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let handle = self
            .focus
            .get(&stop)
            .cloned()
            .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
        let id = stop.element_id();
        let state = RowState {
            selected,
            hovered: menu::held(&id, cx),
            cursor: handle.is_focused(window) && window.last_input_was_keyboard(),
        };
        let (owner, key_owner) = (id.clone(), id.clone());
        let tooltip = self.model.tooltip(&stop);
        let name = Name::of(&tooltip.title);
        let focused = handle.is_focused(window);
        let dragged = match &stop {
            Stop::Env(id) if self.model.envs.len() > 1 => Some(id.clone()),
            _ => None,
        };
        let weak = cx.entity().downgrade();
        let click_stop = stop.clone();
        let menu = match &stop {
            Stop::Env(id) => Some(id.clone()),
            _ => None,
        };
        let key_menu = menu.clone();
        let key_stop = stop;
        let button = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(name.label.to_string())
            .when_some(name.chord, |d, chord| d.aria_keyshortcuts(chord.to_string()))
            .when(selected, |d| d.aria_selected(true))
            .track_focus(&handle)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(size.0))
            .h(px(size.1))
            .rounded(px(BUTTON_RADIUS))
            .when_some(state.fill(), |d, fill| d.bg(fill))
            .when(state.fill().is_none(), |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
            .children(content)
            .children(menu::stand(&id, cx))
            .when_some(state.outline(), |d, outline| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(px(BUTTON_RADIUS))
                        .border(theme::hairline(window))
                        .border_color(outline),
                )
            })
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                // Enter and Space are handled on key down (so one press is one action); GPUI's own
                // key-up click for them is ignored.
                if !event.is_keyboard() {
                    cx.emit(click_stop.action());
                }
            }))
            .when_some(dragged, |d, id| {
                d.on_drag(DraggedEnv, move |_, _, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let at = this.model.envs.iter().position(|env| env.id == id);
                        this.drag = at.map(|at| (id.clone(), at));
                        cx.notify();
                    });
                    cx.new(|_| DragGhost)
                })
            })
            // As on a row of the tree.
            .when_some(menu, |d, id| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        menu::from(&owner, cx);
                        cx.emit(RailAction::Menu(id.clone()));
                    }),
                )
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if is_menu_key(&event.keystroke)
                    && let Some(id) = &key_menu
                {
                    cx.stop_propagation();
                    menu::from(&key_owner, cx);
                    cx.emit(RailAction::Menu(id.clone()));
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                let plain = !modifiers.modified();
                if modifiers == Modifiers::alt()
                    && let Some(down) = match event.keystroke.key.as_str() {
                        "up" => Some(false),
                        "down" => Some(true),
                        _ => None,
                    }
                {
                    cx.stop_propagation();
                    if let Nav::Act(action) = this.model.shift(&key_stop, down) {
                        cx.emit(action);
                    }
                    return;
                }
                let Some(key) = NavKey::parse(&event.keystroke.key, plain) else {
                    return;
                };
                cx.stop_propagation();
                match this.model.navigate(&key_stop, key) {
                    Nav::Focus(next) => {
                        this.focus_stop(&next, window, cx);
                    }
                    Nav::Act(action) => cx.emit(action),
                    Nav::Stay => {}
                }
            }))
            .tooltip(move |_, cx| cx.new(|_| RailTooltip(tooltip.clone())).into());
        ui_focus_id(button, id, focused).into_any_element()
    }

    fn icon(icon: Icon, size: f32, tone: Tone, id: String) -> AnyElement {
        ui_id(icons::icon(icon, size, tone_color(tone)), id).into_any_element()
    }

    fn env_buttons(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let zoom = UiZoom::get(cx);
        let envs = self.drawn_envs();
        envs.into_iter()
            .map(|env| {
                let id = format!("rail.env.icon:{}", env.id);
                let ink = env.tint().map_or_else(|| tone_color(env.tone()), Color::hex);
                let icon = match &env.look.icon {
                    None => env_icon(env.icon, ink, window),
                    Some(IconDraw::Glyph(c)) => icons::glyph(*c, ENV_ICON, ink).into_any_element(),
                    Some(IconDraw::Image(path)) => {
                        // A file that is gone or no picture leaves the environment its own icon.
                        let own = env_icon_box(env.icon, ink);
                        picture(path, ENV_ICON)
                            .with_fallback(own)
                            .when(env.dimmed(), |d| d.opacity(DIMMED_IMAGE))
                            .into_any_element()
                    }
                };
                let mut content = vec![ui_id(div().flex_none().child(icon), id).into_any_element()];
                if let Some(badge) = env.badge() {
                    content.push(
                        ui_id(
                            div()
                                .absolute()
                                .right(px(BADGE_RIGHT))
                                .bottom(px(BADGE_BOTTOM))
                                .h(px(zoom.scaled(NUMBER_LINE)))
                                .line_height(px(zoom.scaled(NUMBER_LINE)))
                                .font(tabular_font(500))
                                .text_size(px(zoom.scaled(NUMBER_SIZE)))
                                .text_color(tone_color(Tone::Blocked))
                                .child(badge),
                            format!("rail.env.badge:{}", env.id),
                        )
                        .into_any_element(),
                    );
                } else if env.done_dot() {
                    content.push(
                        ui_id(
                            div()
                                .absolute()
                                .right(px(BADGE_RIGHT))
                                .bottom(px(BADGE_BOTTOM))
                                .size(px(DONE_DOT))
                                .rounded_full()
                                .bg(theme::DONE.color),
                            format!("rail.env.done:{}", env.id),
                        )
                        .into_any_element(),
                    );
                }
                self.button(
                    Stop::Env(env.id.clone()),
                    (BUTTON, BUTTON),
                    env.selected,
                    content,
                    window,
                    cx,
                )
            })
            .collect()
    }

    fn usage_buttons(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let zoom = UiZoom::get(cx);
        let number_line = zoom.scaled(NUMBER_LINE);
        let height = usage_button_height(cx);
        let usage = self.model.usage.clone();
        usage
            .into_iter()
            .map(|u| {
                let mut content = vec![Self::icon(
                    provider_icon(u.provider),
                    USAGE_ICON,
                    u.icon_tone,
                    format!("rail.usage.icon:{}", provider_id(u.provider)),
                )];
                if let Some(value) = u.value {
                    content.push(
                        ui_id(
                            div()
                                .flex_none()
                                .mt(px(USAGE_GAP))
                                .h(px(number_line))
                                .line_height(px(number_line))
                                .font(tabular_font(400))
                                .text_size(px(zoom.scaled(NUMBER_SIZE)))
                                .text_color(tone_color(u.value_tone))
                                .child(value),
                            format!("rail.usage.value:{}", provider_id(u.provider)),
                        )
                        .into_any_element(),
                    );
                }
                self.button(
                    Stop::Usage(u.provider),
                    (USAGE_BUTTON_WIDTH, height),
                    u.open,
                    content,
                    window,
                    cx,
                )
            })
            .collect()
    }

    fn update_button(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.model.update.as_ref()?.open;
        let tone = if open { Tone::FgStrong } else { Tone::Fg };
        let icon = Self::icon(Icon::Update, ENV_ICON, tone, "rail.update.icon".to_owned());
        Some(self.button(Stop::Update, (BUTTON, BUTTON), open, vec![icon], window, cx))
    }

    /// The count of new errors: the error glyph over its number, like a usage button.
    fn errors_button(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let line = px(zoom.scaled(NUMBER_LINE));
        let number = div()
            .flex_none()
            .mt(px(USAGE_GAP))
            .h(line)
            .line_height(line)
            .font(tabular_font(500))
            .text_size(px(zoom.scaled(NUMBER_SIZE)))
            .text_color(tone_color(Tone::Error))
            .child(self.model.errors.to_string());
        let content = vec![
            Self::icon(Icon::Error, USAGE_ICON, Tone::Error, "rail.errors.icon".to_owned()),
            ui_id(number, "rail.errors.count").into_any_element(),
        ];
        let size = (USAGE_BUTTON_WIDTH, usage_button_height(cx));
        self.button(Stop::Errors, size, false, content, window, cx)
    }

    fn simple_button(
        &self,
        stop: Stop,
        glyph: Icon,
        open: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tone = if open { Tone::FgStrong } else { Tone::Muted };
        let icon = Self::icon(glyph, ENV_ICON, tone, format!("{}.icon", stop.element_id()));
        self.button(stop, (BUTTON, BUTTON), open, vec![icon], window, cx)
    }
}

impl Render for Rail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focused_stop(window);
        if focused != self.focused {
            self.reveal(focused.clone());
            self.focused = focused;
        }
        let envs = self.env_buttons(window, cx);
        let add = self
            .model
            .add
            .map(|_| self.simple_button(Stop::Add, Icon::Add, false, window, cx));
        let usage = self.usage_buttons(window, cx);
        let search = self
            .model
            .search
            .is_some()
            .then(|| self.simple_button(Stop::Search, Icon::Search, false, window, cx));
        let update = self.update_button(window, cx);
        let errors = (self.model.errors > 0).then(|| self.errors_button(window, cx));
        let config = self.simple_button(Stop::Config, Icon::Config, self.model.settings_open, window, cx);

        let group = || div().flex().flex_col().items_center();
        // The search, then the environments; at the bottom the usage group with its line (absent until a reading exists),
        // the update
        // (only while there is one), settings.
        let top = group()
            .min_h_0()
            .children(search.map(|search| {
                // It comes down from under the rail's upper end, where it is cut.
                let whole = group().absolute().bottom_0().pb(px(GROUP_SPACING)).child(search);
                group()
                    .relative()
                    .flex_none()
                    .w(px(BUTTON))
                    .h(px((BUTTON + GROUP_SPACING) * self.search_part))
                    .when(self.search_part < 1.0, |d| d.overflow_hidden())
                    .child(whole)
            }))
            .child(ui_id(
                group()
                    .id("rail.envs")
                    .w(px(WIDTH))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap(px(GAP))
                    .children(envs)
                    .children(add)
                    .on_drag_move::<DraggedEnv>(cx.listener(|this, event: &DragMoveEvent<DraggedEnv>, _, cx| {
                        let top = event.bounds.origin.y + this.scroll.offset().y;
                        this.drag_to(f32::from(event.event.position.y - top), cx);
                    }))
                    .on_drop(cx.listener(|this, _: &DraggedEnv, _, cx| this.finish_drag(true, cx)))
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_drag(false, cx)),
                    ),
                "rail.envs",
            ));
        let usage = (!usage.is_empty()).then(|| {
            let line = div()
                .absolute()
                .bottom(px(DIVIDER_BOTTOM))
                .w(px(BUTTON))
                .h(theme::hairline(window))
                .bg(theme::LINE);
            group()
                .relative()
                .gap(px(GAP))
                .pb(px(GROUP_SPACING))
                .children(usage)
                .child(ui_id(line, "rail.divider"))
        });
        let update = update.map(|update| group().pb(px(GAP)).child(update));
        let errors = errors.map(|errors| group().pb(px(GAP)).child(errors));
        let bottom = group()
            .flex_none()
            .children(usage)
            .children(update)
            .children(errors)
            .child(config);

        keep_focus(div())
            .relative()
            .flex()
            .flex_row()
            .flex_none()
            .h_full()
            .w(px(WIDTH + theme::HAIRLINE))
            .bg(theme::BG)
            .child(ui_id(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .w(px(WIDTH))
                    .h_full()
                    .pt(px(PADDING_TOP))
                    .pb(px(PADDING_BOTTOM))
                    .bg(theme::BG)
                    .child(top)
                    .child(div().flex_1())
                    .child(bottom)
                    .child(scrollbar("rail.scrollbar", &self.scroll)),
                "rail",
            ))
            .child(theme::right_hairline(window))
    }
}

/// The hover surface (R12 edge, R15 chord): `#000` with a 1 px `line_strong` edge, 12 px text, the chord and
/// the optional note in `muted`.
pub(crate) struct RailTooltip(pub(crate) Tooltip);

impl Render for RailTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::ui::tabs::is_covered(window, cx) {
            return div().into_any_element();
        }
        let title = StyledText::new(self.0.title.clone()).with_highlights(self.0.chord().map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(theme::MUTED.into()),
                    ..HighlightStyle::default()
                },
            )
        }));
        ui_id(
            div()
                .flex()
                .flex_col()
                .px(px(8.0))
                .py(px(4.0))
                .relative()
                .bg(theme::BG)
                .rounded(px(theme::RADIUS_MAX))
                .font(ui_font(400))
                .text_size(UiZoom::px(cx, TOOLTIP_SIZE))
                .text_color(theme::FG)
                .child(title)
                .children(
                    self.0
                        .note
                        .iter()
                        .flat_map(|note| note.lines())
                        .map(|line| div().text_color(theme::MUTED).child(line.to_string())),
                )
                .hairline_frame(theme::LINE_STRONG, window),
            "tooltip",
        )
        .into_any_element()
    }
}

/// Builds the view, for hosts that open it directly (`cx.new(|cx| Rail::new(model, cx))`).
pub fn open(model: RailModel, cx: &mut App) -> Entity<Rail> {
    cx.new(|cx| Rail::new(model, cx))
}
