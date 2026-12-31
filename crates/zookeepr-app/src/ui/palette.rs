//! The palette overlay (M1.U19, M2.U2; mockups f3-palette, f3-new-worktree, f3-reuse; ui-spec `[metrics.palette]`,
//! R4, R14, R15).
//!
//! Paints [`Palette`] state: scrim, 560 px box at 64 px from the top, the query field (a [`TextInput`]) with a
//! `fg` hairline while focused and, in a text step, its muted path on the left (`New worktree ›`, AC-PAL-03); a
//! refusal line; then the rows: group headings when the rows mix kinds (AC-PAL-08), one- or two-line rows with a
//! lead icon slot, the title with its mono and muted spans and the R4 match highlight, a mono detail, and the
//! chord or end text right-aligned as plain muted text (AC-PAL-06); or one `No matches` line. Keys reach it
//! through the root dispatcher (`vm::keymap::dispatch`), which calls [`PaletteView::handle_key`]; ranking, steps
//! and outcomes live in `vm/palette.rs`. A click on a row chooses it as Enter does, and a click on the scrim closes
//! the palette as Escape does; the scrim takes every click, so nothing under it acts.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use zookeepr_proto::clone::ClonePlan;

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};

use crate::icons::Icon;
use crate::ui::files::ahead_behind;
use crate::ui::icons::icon;
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::pick_list;
use crate::ui::press;
use crate::ui::scrollbar::scrollbar;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::{mono_font, ui_font},
    icons,
    own_icon::tab_icon,
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme::{self, Color},
};
use crate::vm::notice::ended;
use crate::vm::{
    keymap::PaletteKey,
    new_worktree::Source,
    palette::{Answer, Face, Lead, Mode, Outcome, Palette, PaletteItem, Ranked, Span, clip, segments},
    tabs::TabStatus,
};

/// `metrics.palette.*`.
const WIDTH: f32 = 560.0;
const TOP: f32 = 64.0;
const QUERY_HEIGHT: f32 = 36.0;
const QUERY_PADDING_X: f32 = 12.0;
const PATH_MARGIN: f32 = 8.0;
const LIST_PADDING_Y: f32 = 4.0;
const GROUP_HEADING_HEIGHT: f32 = 24.0;
const GROUP_HEADING_MARGIN_TOP: f32 = 4.0;
const ROW_HEIGHT: f32 = 28.0;
const ROW_HEIGHT_TWO_LINE: f32 = 44.0;
const ROW_GAP: f32 = 8.0;
const ROW_PADDING_X: f32 = 12.0;
const TWO_LINE_GAP: f32 = 2.0;
/// `metrics.icon_box`: the lead slot.
const ICON_BOX: f32 = 14.0;
/// `type.roles.palette_query` / `palette_path`.
const QUERY_SIZE: f32 = 15.0;
const QUERY_LINE: f32 = 20.0;
/// `type.roles.row`.
const ROW_SIZE: f32 = 13.0;
/// The chrome line height every row line uses (f3:7 `line-height: 16px`).
const LINE: f32 = 16.0;
/// `type.roles.keyboard_hint`, `time`, `secondary`, `branch`, `path` and `palette_group_heading`.
const SMALL_SIZE: f32 = 12.0;
/// `type.roles.palette_group_heading` weight.
const HEADING_WEIGHT: u16 = 500;
/// `type.weight_emphasis` (R4 matched characters).
const MATCH_WEIGHT: f32 = 600.0;
/// `copy.palette_command_placeholder`.
pub use crate::vm::palette::COMMAND_PLACEHOLDER;
/// `copy.no_matches`.
pub const NO_MATCHES: &str = "No matches";

/// What the overlay tells its host besides key outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    /// The add-project text changed: ask `fs.complete` for this prefix and pass the answer to
    /// [`PaletteView::complete`].
    Complete(String),
    /// The folder for an address was typed: ask the core where the repository would go and pass the answer to
    /// [`PaletteView::answer_clone`].
    Clone(ClonePlan),
    /// A click chose a row, or closed the palette from the scrim: the outcome, for the host to apply as it applies a
    /// key's, with the mode the palette was in before it.
    Clicked(Mode, Outcome),
}

pub struct PaletteView {
    palette: Palette,
    input: Entity<TextInput>,
    /// The result list scrolls inside the box, which never runs past the window (`TOP` clear above and below).
    scroll: ScrollHandle,
    /// The selection the list last scrolled into view, so a wheel scroll is not undone by the next render.
    scrolled_to: Option<usize>,
    /// The open slide when the palette opened over nothing, and the close slide.
    slides: OverlaySlide,
}

impl EventEmitter<PaletteEvent> for PaletteView {}

impl Slides for PaletteView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl PaletteView {
    /// Builds the overlay; the host focuses [`Focusable::focus_handle`] (the query) after opening, and calls
    /// [`PaletteView::prefill`] for a step that starts with text.
    pub fn new(palette: Palette, cx: &mut Context<Self>) -> Self {
        let placeholder = SharedString::from(palette.mode().placeholder().into_owned());
        let input = cx.new(|cx| {
            let mut input = TextInput::new(placeholder, TextInputStyle::palette(), cx);
            input.set_name(palette.mode().name());
            input
        });
        cx.subscribe(&input, |this, input, _: &TextInputEvent, cx| {
            this.palette.set_query(input.read(cx).text());
            this.request_completion(cx);
            cx.notify();
        })
        .detach();
        Self {
            palette,
            input,
            scroll: ScrollHandle::new(),
            scrolled_to: None,
            slides: OverlaySlide::default(),
        }
    }

    /// The palette opened over nothing: it slides in (a step replacing an open palette does not).
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slides.open(cx);
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Asks the host what the core says about the add-project text: its completions, where its address would go (nothing for
    /// any other step).
    pub fn request_completion(&self, cx: &mut Context<Self>) {
        if let Some(prefix) = self.palette.completion_prefix() {
            cx.emit(PaletteEvent::Complete(prefix.to_owned()));
        }
        if let Some(question) = self.palette.clone_question() {
            cx.emit(PaletteEvent::Clone(question));
        }
    }

    /// Puts the step's starting text in the field, selected when `select` (a rename's current name, AC-TABS-23).
    pub fn prefill(&mut self, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.palette.query().to_owned();
        self.input.update(cx, |input, cx| {
            input.set_text(&text, window, cx);
            if select {
                input.select_all_text(window, cx);
            }
        });
    }

    /// `worktree.branches` answered: the open new-worktree step lists them; a Create held by an earlier Enter
    /// comes back as its outcome for the host to apply.
    pub fn set_source(&mut self, source: Source, cx: &mut Context<Self>) -> Option<Outcome> {
        let outcome = self.palette.set_source(source);
        cx.notify();
        outcome
    }

    /// The open chooser of `mode` lists `items` now.
    pub fn replace_chooser(&mut self, mode: &Mode, items: Vec<PaletteItem>, cx: &mut Context<Self>) {
        self.palette.replace_chooser(mode, items);
        cx.notify();
    }

    /// `worktree.branches` for `project` failed: a held or later Create shows `message`.
    pub fn branches_failed(&mut self, project: &str, message: &str, cx: &mut Context<Self>) {
        self.palette.branches_failed(project, message);
        cx.notify();
    }

    /// `fs.complete`'s answer for `prefix`.
    pub fn complete(&mut self, prefix: &str, paths: &[String], cx: &mut Context<Self>) {
        self.palette.complete(prefix, paths);
        cx.notify();
    }

    /// ↑/↓/Enter/Escape from the root dispatcher. A [`Outcome::Fill`] is applied here (the field takes the
    /// text, and a new step its placeholder); the host closes the overlay on the closing outcomes and restores
    /// focus to the invoker (AC-TERM-08 rule).
    pub fn handle_key(&mut self, key: PaletteKey, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let outcome = self.palette.handle(key);
        self.fill(&outcome, window, cx);
        outcome
    }

    /// The field takes the text of an [`Outcome::Fill`], and a new step its placeholder.
    fn fill(&mut self, outcome: &Outcome, window: &mut Window, cx: &mut Context<Self>) {
        if let Outcome::Fill(text) = outcome {
            let placeholder = SharedString::from(self.palette.mode().placeholder().into_owned());
            self.input.update(cx, |input, cx| {
                input.set_name(self.palette.mode().name());
                input.set_placeholder(placeholder, cx);
                input.set_text(text, window, cx);
            });
        }
        cx.notify();
    }

    /// The core's answer to `question`; an Enter that waited for it comes back as its outcome for the host to apply.
    pub fn answer_clone(
        &mut self,
        question: &ClonePlan,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Outcome> {
        let outcome = self.palette.answer_clone(question, answer);
        self.fill(outcome.as_ref().unwrap_or(&Outcome::Stay), window, cx);
        outcome
    }

    /// A click on row `id`: it becomes the selected row and runs as Enter runs it.
    fn click_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.palette.mode().clone();
        self.palette.select(id);
        let outcome = self.handle_key(PaletteKey::Enter, window, cx);
        cx.emit(PaletteEvent::Clicked(mode, outcome));
    }
}

impl Focusable for PaletteView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// `text` in runs of its faces, each with its share of the match `highlights` (R4: `fg_strong` at 600).
/// The runs give way with an ellipsis where the line is too narrow.
fn spans(
    text: &str,
    mono: &[Span],
    muted: &[Span],
    highlights: &[Span],
    plain: Color,
    size: f32,
) -> impl Iterator<Item = gpui::AnyElement> {
    let highlight = HighlightStyle {
        color: Some(theme::FG_STRONG.into()),
        font_weight: Some(FontWeight(MATCH_WEIGHT)),
        ..Default::default()
    };
    segments(text.len(), mono, muted)
        .into_iter()
        .filter_map(move |(range, face)| {
            let part = text.get(range.clone())?;
            let styled = StyledText::new(SharedString::from(part.to_owned()))
                .with_highlights(clip(highlights, &range).into_iter().map(|r| (r, highlight)));
            let (font, size, color) = match face {
                Face::Plain => (ui_font(400), size, plain),
                Face::Mono => (mono_font(false), SMALL_SIZE.min(size), plain),
                Face::Muted => (ui_font(400), size, theme::MUTED),
            };
            let run = div()
                .whitespace_nowrap()
                .font(font)
                .text_size(px(size))
                .line_height(px(LINE))
                .text_color(color)
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(styled);
            Some(run.into_any_element())
        })
}

/// A `colors.muted` icon in an `ICON_BOX` box.
fn lead_icon(asset: Icon) -> impl IntoElement {
    icons::icon(asset, ICON_BOX, theme::MUTED)
}

/// A `size` px slot holding row `key`'s status glyph (`palette.row.status:<key>`), empty without one.
fn status_slot(key: &str, status: Option<TabStatus>, size: f32, cx: &mut Context<PaletteView>) -> impl IntoElement {
    let slot = div().flex().flex_none().items_center().justify_center().size(px(size));
    let slot = match status {
        Some(state) => {
            let id = format!("palette.row.status:{key}");
            slot.child(ui_id(
                crate::ui::status::glyph(state, SharedString::from(id.clone()), cx),
                id,
            ))
        }
        None => slot,
    };
    ui_id(slot, format!("palette.row.glyph:{key}"))
}

fn row(item: &PaletteItem, ranked: &Ranked, selected: bool, cx: &mut Context<PaletteView>) -> impl IntoElement {
    let key = item.id.as_ref();
    let title_color = if selected { theme::FG_STRONG } else { theme::FG };
    let title = div().flex().min_w_0().items_center().children(spans(
        &item.title,
        &item.mono,
        &item.muted,
        &ranked.ranges,
        title_color,
        ROW_SIZE,
    ));
    let mut first = div()
        .flex()
        .items_center()
        .gap(px(ROW_GAP))
        .overflow_hidden()
        .child(ui_id(title, format!("palette.row.title:{key}")));
    if let Some(detail) = &item.detail {
        let all = [0..detail.len()];
        first = first.child(div().flex().min_w_0().items_center().children(spans(
            detail,
            &all,
            &[],
            &ranked.detail,
            theme::MUTED,
            SMALL_SIZE,
        )));
    }
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(TWO_LINE_GAP))
        .child(first);
    if let Some(second) = &item.second {
        text = text.child(div().flex().items_center().overflow_hidden().children(spans(
            &second.text,
            &second.mono,
            &[],
            &ranked.second,
            theme::MUTED,
            SMALL_SIZE,
        )));
    }
    let height = if item.second.is_some() {
        ROW_HEIGHT_TWO_LINE
    } else {
        ROW_HEIGHT
    };
    // A child of the scrolling list keeps its height (no flex shrink).
    let mut el = div()
        .flex_none()
        .h(px(height))
        .px(px(ROW_PADDING_X))
        .gap(px(ROW_GAP))
        .flex()
        .items_center();
    match &item.lead {
        Lead::None => {}
        Lead::Blank => el = el.child(div().flex_none().size(px(ICON_BOX))),
        Lead::Icon(asset) => el = el.child(lead_icon(*asset)),
        Lead::Own(icon, style) => el = el.child(tab_icon(*icon, style, theme::MUTED)),
        // In the kind slot, so the title lines up with the worktree rows without an agent (`Lead::Blank`).
        Lead::Status(state) => el = el.child(status_slot(key, Some(*state), ICON_BOX, cx)),
        // The status glyph slot (empty without a status, so titles align; AC-STAT-02), then the icon of what it is.
        Lead::Found { status, icon, style } => {
            el = el
                .child(status_slot(key, *status, theme::STATUS_LEAD_SLOT, cx))
                .child(tab_icon(*icon, style, theme::MUTED));
        }
    }
    el = el.child(text);
    let end = |id: String, text: AnyElement| {
        ui_id(
            div()
                .flex_none()
                .whitespace_nowrap()
                .font(ui_font(400))
                .text_size(px(SMALL_SIZE))
                .text_color(theme::MUTED)
                .child(text),
            id,
        )
    };
    if let Some(chord) = item.chord {
        el = el.child(end(
            format!("palette.row.chord:{key}"),
            chord.to_string().into_any_element(),
        ));
    } else if let Some(text) = &item.end {
        let text = SharedString::from(text.to_string());
        let text = if item.counted {
            ahead_behind(text).into_any_element()
        } else {
            text.into_any_element()
        };
        el = el.child(end(format!("palette.row.end:{key}"), text));
    }
    if item.checked == Some(true) {
        el = el.child(icon(Icon::Check, pick_list::ICON, theme::MUTED));
    }
    if selected {
        el = el.bg(theme::FILL_SELECTED);
    }
    let id = format!("palette.row:{key}");
    let clicked = key.to_owned();
    let el = el
        .id(SharedString::from(id.clone()))
        // R2 on the other rows; the selected row keeps its fill.
        .when(!selected, |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
        .role(Role::ListBoxOption)
        .aria_label(SharedString::from(item.title.to_string()))
        .when_some(item.detail.as_ref().or(item.end.as_ref()), |d, described| {
            d.aria_description(SharedString::from(described.to_string()))
        })
        .when_some(item.chord, |d, chord| {
            d.aria_keyshortcuts(SharedString::from(chord.to_string()))
        })
        .aria_selected(selected)
        .when_some(item.checked, |d, checked| d.aria_toggled(checked.into()))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            // Its next step has other rows there.
            if press::means(&clicked, event.click_count(), cx) {
                this.click_row(&clicked, window, cx);
            }
        }));
    ui_id(el, id)
}

impl Render for PaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        let path = self.palette.mode().path().map(|path| {
            ui_id(
                div()
                    .mr(px(PATH_MARGIN))
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(theme::MUTED)
                    .child(path.into_owned()),
                "palette.query.path",
            )
        });
        let query = div()
            .relative()
            .flex_none()
            .h(px(QUERY_HEIGHT))
            .px(px(QUERY_PADDING_X))
            .flex()
            .items_center()
            .text_size(px(QUERY_SIZE))
            .line_height(px(QUERY_LINE))
            .children(path)
            .child(ui_focus_id(
                div().flex_1().child(self.input.clone()),
                "palette.query.input",
                focused,
            ))
            .hairlines(
                theme::Sides::BOTTOM,
                if focused { theme::FG } else { theme::BG },
                window,
            );

        let row_line = || {
            div()
                .flex_none()
                .h(px(ROW_HEIGHT))
                .px(px(ROW_PADDING_X))
                .flex()
                .items_center()
        };
        let error = self.palette.error().map(|message| {
            ui_id(
                div().flex_none().py(px(LIST_PADDING_Y)).child(
                    // What git says has several lines.
                    div()
                        .min_h(px(ROW_HEIGHT))
                        .px(px(ROW_PADDING_X))
                        .py(px(LIST_PADDING_Y))
                        .flex()
                        .items_center()
                        .line_height(px(LINE))
                        .text_color(theme::ERROR.color)
                        .child(div().flex_1().min_w_0().child(ended(message.to_owned()))),
                ),
                "palette.error",
            )
        });

        let results = self.palette.results();
        let text_step = self.palette.mode().path().is_some();
        let mut list = div().flex().flex_col();
        if results.is_empty() && !text_step {
            list = list.child(ui_id(
                row_line().text_color(theme::MUTED).child(NO_MATCHES),
                "palette.empty",
            ));
        }
        let headings = self.palette.headings();
        let mut group = None;
        // The list child the selected row is (headings are children too).
        let mut children = usize::from(results.is_empty() && !text_step);
        let mut selected_child = None;
        for (row_index, ranked) in results.iter().enumerate() {
            let Some(item) = self.palette.items().get(ranked.index) else {
                continue;
            };
            if headings && group != Some(item.group) {
                group = Some(item.group);
                if let Some(heading) = item.group.heading() {
                    list = list.child(ui_id(
                        div()
                            .flex_none()
                            .mt(px(GROUP_HEADING_MARGIN_TOP))
                            .h(px(GROUP_HEADING_HEIGHT))
                            .px(px(ROW_PADDING_X))
                            .flex()
                            .items_center()
                            .font(ui_font(HEADING_WEIGHT))
                            .text_size(px(SMALL_SIZE))
                            .text_color(theme::MUTED)
                            .child(heading),
                        format!("palette.group:{}", item.group.slug()),
                    ));
                    children += 1;
                }
            }
            let selected = self.palette.selected_index() == Some(row_index);
            if selected {
                selected_child = Some(children);
            }
            list = list.child(row(item, ranked, selected, cx));
            children += 1;
        }
        if selected_child != self.scrolled_to {
            if let Some(child) = selected_child {
                self.scroll.scroll_to_item(child);
            }
            self.scrolled_to = selected_child;
        }
        // A text step without rows ends at the query hairline; any other list keeps its padding.
        let list = (!(results.is_empty() && text_step)).then(|| {
            list.id("palette.list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .py(px(LIST_PADDING_Y))
        });

        let panel = div()
            .relative()
            .flex()
            .flex_col()
            .max_h_full()
            .w(px(WIDTH))
            .max_w(window.viewport_size().width)
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .text_size(px(ROW_SIZE))
            // A click inside the box is not a click on the scrim.
            .occlude()
            .child(ui_id(query, "palette.query"))
            .children(error)
            .children(list)
            .child(scrollbar("palette.scrollbar", &self.scroll))
            .hairline_frame(theme::LINE_STRONG, window);
        let panel = self.slides.place(panel, window, cx);

        div()
            .absolute()
            .inset_0()
            .children(
                self.slides.scrim(ui_id(
                    div()
                        .id("palette.scrim")
                        .absolute()
                        .inset_0()
                        .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
                        .occlude()
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            // The step that a row led to may be lower, and leave this under the pointer.
                            if !press::means("palette.scrim", event.click_count(), cx) {
                                return;
                            }
                            let mode = this.palette.mode().clone();
                            cx.emit(PaletteEvent::Clicked(mode, Outcome::Close));
                        })),
                    "palette.scrim",
                )),
            )
            .child(
                // `TOP` from the top, and as much clear below: the box never runs past the window.
                div()
                    .absolute()
                    .top(px(TOP))
                    .bottom(px(TOP))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .child(ui_id(panel, "palette")),
            )
    }
}
