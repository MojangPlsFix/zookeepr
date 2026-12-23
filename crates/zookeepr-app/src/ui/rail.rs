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
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::theme::Hairlines as _;
use crate::{
    icons::Icon,
    ui::{
        fonts::{tabular_font, ui_font},
        icons,
        root::UiZoom,
        test_ids::{ui_focus_id, ui_id},
        theme::{self, Color, RowState},
    },
    vm::a11y::Name,
    vm::rail::{
        BADGE_BOTTOM, BADGE_RIGHT, BUTTON, BUTTON_RADIUS, DIVIDER_BOTTOM, DONE_DOT, ENV_ICON, GAP, GROUP_SPACING, Nav,
        NavKey, PADDING_BOTTOM, PADDING_TOP, RailModel, Stop, Tone, Tooltip, USAGE_BUTTON_HEIGHT, USAGE_BUTTON_WIDTH,
        USAGE_GAP, USAGE_ICON, WIDTH,
    },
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

/// The rail view. Owns one focus handle per button; the root owns the data and calls [`Rail::set_model`].
pub struct Rail {
    model: RailModel,
    focus: BTreeMap<Stop, FocusHandle>,
}

impl EventEmitter<RailAction> for Rail {}

impl Rail {
    pub fn new(model: RailModel, cx: &mut Context<Self>) -> Rail {
        let mut rail = Rail {
            model,
            focus: BTreeMap::new(),
        };
        rail.sync_focus_handles(cx);
        rail
    }

    pub fn model(&self) -> &RailModel {
        &self.model
    }

    /// Replaces what the rail shows (a status event, a selection change, discovery); focus handles of buttons
    /// that survive are kept, so keyboard focus stays put.
    pub fn set_model(&mut self, model: RailModel, cx: &mut Context<Self>) {
        if self.model != model {
            self.model = model;
            self.sync_focus_handles(cx);
            cx.notify();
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

    /// Shows the count of new errors above the gear; none at 0.
    pub fn set_errors(&mut self, errors: usize, cx: &mut Context<Self>) {
        if self.model.errors != errors {
            self.model.errors = errors;
            self.sync_focus_handles(cx);
            cx.notify();
        }
    }

    /// Moves keyboard focus to `stop`, e.g. back to `rail.config` when the settings page closes
    /// (AC-RAIL-15). False when the rail has no such button.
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
        let state = RowState {
            selected,
            hovered: false,
            cursor: handle.is_focused(window) && window.last_input_was_keyboard(),
        };
        let id = stop.element_id();
        let tooltip = self.model.tooltip(&stop);
        let name = Name::of(&tooltip.title);
        let focused = handle.is_focused(window);
        let click_stop = stop.clone();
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
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let plain = !event.keystroke.modifiers.modified();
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
        let envs = self.model.envs.clone();
        envs.into_iter()
            .map(|env| {
                let mut content = vec![Self::icon(
                    env.icon.icon(),
                    ENV_ICON,
                    env.tone(),
                    format!("rail.env.icon:{}", env.id),
                )];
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
        let envs = self.env_buttons(window, cx);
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
            .children(search.map(|search| group().pb(px(GROUP_SPACING)).child(search)))
            .child(group().gap(px(GAP)).children(envs));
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
        let bottom = group().children(usage).children(update).children(errors).child(config);

        div()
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
                    .child(bottom),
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
    }
}

/// Builds the view, for hosts that open it directly (`cx.new(|cx| Rail::new(model, cx))`).
pub fn open(model: RailModel, cx: &mut App) -> Entity<Rail> {
    cx.new(|cx| Rail::new(model, cx))
}
