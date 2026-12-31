//! The bar of the page: what is shown, and the buttons for it.

use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, container_query, div, px,
};

use zookeepr_proto::model::LineCount;

use super::super::hub::HubEvent;
use super::super::list::FilesList;
use super::super::look;
use super::super::rows::{Tool, counts, counts_width, name, plain, tool, with_menu};
use super::{FilesPage, LOOK, LOOK_KEY, NEXT, PREV, SEND, SPACING, SPLIT, TITLE_WEIGHT};
use crate::icons::Icon;
use crate::ui::button::{Kind, MORE, button};
use crate::ui::fonts::ui_font;
use crate::ui::menu;
use crate::ui::root::UiZoom;
use crate::ui::tabs::{keep_focus, text_width, tooltip};
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y::{self, activates};
use crate::vm::files::comments::send_label;
use crate::vm::files::state::{Files, Page};
use crate::vm::files::tree;
use crate::vm::files::view::CodeView;
use crate::vm::keymap::Chord;
use crate::vm::metrics::ZoomStep;

const TIP_SPLIT: &str = "Show side by side";
const TIP_SPLIT_ON: &str = "Show in one column";
const TIP_NO_ROOM: &str = "Side by side needs a wider window";
const TIP_SPACING: &str = "Hide spacing changes";
const TIP_SPACING_ON: &str = "Show spacing changes";
const SPACING_HIDDEN: &str = "Spacing hidden";
const MOVED: &str = "Moved";
const TIP_MOVED: &str = "Lines on blue only moved: they stand unchanged at another place";
const TIP_SEND: &str = "Send your comments to an agent of this worktree";
const TIP_CODE: &str = "Show code";
const TIP_RENDERED: &str = "Show rendered";
const SENDING: &str = "Goes when the agent is done";

/// Of a PDF the page he reads and how large, `3 / 38`; before that how much of a large one is here.
fn pages_told(files: &Files) -> Option<String> {
    let pages = files.pages()?;
    if let Some((came, of)) = files.paper_comes()
        && pages.count() == 0
    {
        return Some(format!("{} of {} MB", came >> 20, of.div_ceil(1 << 20)));
    }
    let number = (pages.count() > 0).then(|| format!("{} / {}", pages.current(), pages.count()))?;
    Some(match pages.zoom() {
        100 => number,
        zoom => format!("{zoom}%   {number}"),
    })
}

/// What the bar over the changes says beside its buttons, in the `room` they leave: the number of files goes first, then the
/// lines, then what blue means; at last the title is cut.
fn told_there(
    title: String,
    files: Option<String>,
    lines: LineCount,
    moved: bool,
    zoom: ZoomStep,
    room: f32,
    window: &Window,
) -> impl IntoElement + use<> {
    let text = zoom.scaled(look::ROW_TEXT);
    let wide = |text: f32| if text > 0.0 { look::CODE_PADDING + text } else { 0.0 };
    let mut left = room - text_width(window, &title, text);
    let legend = look::ICON_SMALL + look::LEAD_GAP + text_width(window, MOVED, text);
    // What stays longest takes its place first.
    let mut fits = |of: f32| {
        left -= wide(of);
        left >= 0.0
    };
    let moved = moved && fits(legend);
    let lines = fits(counts_width(lines, zoom, window)).then_some(lines);
    let files = files.filter(|files| fits(text_width(window, files, text)));
    let muted = |text: SharedString| name(text).font(ui_font(400)).text_color(theme::MUTED);
    let moved = moved.then(|| {
        let swatch = div().size(px(look::ICON_SMALL)).flex_none().bg(look::MOVED).hairlines(
            theme::Sides::ALL,
            look::MOVED_NUMBER,
            window,
        );
        let legend = div()
            .id("page.moved")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(look::LEAD_GAP))
            .child(swatch)
            .child(muted(MOVED.into()))
            .tooltip(|_, cx| tooltip(TIP_MOVED, cx));
        ui_id(legend, "page.moved")
    });
    div()
        .size_full()
        .flex()
        .items_center()
        .gap(px(look::CODE_PADDING))
        .child(ui_id(div().min_w_0().truncate().child(title), "page.title"))
        .children(files.map(|files| ui_id(muted(files.into()).flex_none(), "page.count")))
        .children(
            lines
                .and_then(|lines| counts(lines, zoom))
                .map(|lines| ui_id(lines, "page.lines")),
        )
        .children(moved)
}

impl FilesPage {
    pub(super) fn bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let files = hub.files();
        let zoom = UiZoom::get(cx);
        let bar = div()
            .relative()
            .w_full()
            .h(px(zoom.scaled(look::HEADER)))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(look::CODE_PADDING))
            .pl(px(look::PADDING))
            .pr(px(look::LEAD_GAP))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .font(ui_font(TITLE_WEIGHT))
            .text_color(theme::FG_STRONG)
            .hairlines(theme::Sides::BOTTOM, theme::LINE, window);
        let muted = |text: SharedString| name(text).font(ui_font(400)).text_color(theme::MUTED);
        let run = |id: &'static str| {
            let hub = self.hub.clone();
            move |_: &mut Window, cx: &mut App| hub.update(cx, |_, cx| cx.emit(HubEvent::Run(id)))
        };
        let send = self.send_button(files, zoom, window, cx);
        match files.page()? {
            Page::File(path) => {
                let hub = self.hub.clone();
                let of = path.clone();
                let menu = move |_: &mut Window, cx: &mut App| {
                    menu::under("page.more", cx);
                    hub.update(cx, |_, cx| cx.emit(HubEvent::Menu(of.clone())));
                };
                let more = Tool {
                    id: "page.more",
                    tip: MORE.into(),
                    icon: Icon::More,
                    on: false,
                    off: false,
                };
                let look = files.kind().map(|_| {
                    let code = files.shows_code();
                    let tip = if code { TIP_RENDERED } else { TIP_CODE };
                    let chord = self.chords[4].map_or_else(|| LOOK_KEY.to_uppercase(), |chord| chord.to_string());
                    let look = Tool {
                        id: "page.look",
                        tip: files
                            .undrawable()
                            .map_or_else(|| format!("{tip}  {chord}"), str::to_owned)
                            .into(),
                        icon: Icon::Code,
                        on: code,
                        off: files.undrawable().is_some(),
                    };
                    tool(look, &self.tools[1], window, run(LOOK))
                });
                let bar = bar
                    .child(ui_id(div().flex_none().child(plain(tree::name(path))), "page.title"))
                    .child(muted(plain(tree::parent(path))))
                    .child(div().flex_1())
                    .children(pages_told(files).map(|told| ui_id(muted(told.into()).flex_none(), "page.number")))
                    .children(send)
                    .children(look)
                    .child(with_menu("page.more", tool(more, &self.tools[0], window, menu), cx));
                Some(ui_id(bar, "page.bar").into_any_element())
            }
            Page::Changes => {
                let count = files.list.count();
                let more = files.list.more();
                let told = if more {
                    format!("{count}+ files")
                } else if count == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{count} files")
                };
                let step = |id, action, label: &str, chord: Option<Chord>, icon, focus: &FocusHandle| {
                    let look = Tool {
                        id,
                        tip: a11y::tooltip(label, chord).into(),
                        icon,
                        on: false,
                        off: count == 0,
                    };
                    tool(look, focus, window, run(action))
                };
                let spaced = !files.ignore_spacing();
                let spacing = Tool {
                    id: "page.spacing",
                    tip: a11y::tooltip(if spaced { TIP_SPACING } else { TIP_SPACING_ON }, self.chords[2]).into(),
                    icon: Icon::Whitespace,
                    on: !spaced,
                    off: false,
                };
                let split_tip = match (self.fits, self.split) {
                    (false, _) => TIP_NO_ROOM,
                    (true, true) => TIP_SPLIT_ON,
                    (true, false) => TIP_SPLIT,
                };
                let split = Tool {
                    id: "page.split",
                    tip: a11y::tooltip(split_tip, self.chords[3]).into(),
                    icon: Icon::SplitView,
                    on: self.split && self.fits,
                    off: !self.fits,
                };
                let of = self.hub.clone();
                let open_menu = move |_: &mut Window, cx: &mut App| {
                    menu::under("page.menu", cx);
                    of.update(cx, |_, cx| cx.emit(HubEvent::PageMenu));
                };
                let menu = Tool {
                    id: "page.menu",
                    tip: MORE.into(),
                    icon: Icon::More,
                    on: false,
                    off: false,
                };
                // Said only while one is in sight.
                let moved = files.view().is_some_and(CodeView::moved_in_sight);
                let lines = if more { LineCount::default() } else { files.list.lines() };
                let told = (count > 0).then_some(told);
                let told = container_query({
                    let title = FilesList::scope(hub);
                    move |room, window, _| told_there(title, told, lines, moved, zoom, room.width.into(), window)
                });
                let bar = bar
                    .child(div().flex_1().min_w_0().h_full().child(told))
                    .children(send)
                    .child(step(
                        "page.prev",
                        PREV,
                        "Previous change",
                        self.chords[0],
                        Icon::ChevronUp,
                        &self.tools[0],
                    ))
                    .child(step(
                        "page.next",
                        NEXT,
                        "Next change",
                        self.chords[1],
                        Icon::ChevronDown,
                        &self.tools[1],
                    ))
                    .children((!spaced).then(|| muted(SPACING_HIDDEN.into())))
                    .child(tool(spacing, &self.tools[2], window, run(SPACING)))
                    .child(tool(split, &self.tools[3], window, run(SPLIT)))
                    .child(with_menu(
                        "page.menu",
                        tool(menu, &self.tools[5], window, open_menu),
                        cx,
                    ));
                Some(ui_id(bar, "page.bar").into_any_element())
            }
        }
    }

    /// `Send 3 comments`; while they are on their way, what they wait for.
    fn send_button(&self, files: &Files, zoom: ZoomStep, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        if files.sending().is_some() {
            let told = div()
                .flex_none()
                .font(ui_font(400))
                .text_color(theme::MUTED)
                .child(SENDING);
            return Some(ui_id(told, "page.sending").into_any_element());
        }
        let drafts = files.comments.drafts();
        if drafts == 0 {
            return None;
        }
        let label = send_label(drafts);
        let focus = &self.tools[4];
        let focused = focus.is_focused(window);
        let ring = focused && window.last_input_was_keyboard();
        let button = keep_focus(button("page.send", label, Kind::Main, ring, window))
            .track_focus(focus)
            .h(px(look::TOOL))
            .px(px(look::CODE_PADDING))
            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
            .children(menu::stand("page.send", cx))
            .tooltip(|_, cx| tooltip(TIP_SEND, cx))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                    cx.stop_propagation();
                    menu::under("page.send", cx);
                    this.hub.update(cx, |_, cx| cx.emit(HubEvent::Run(SEND)));
                }
            }))
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    menu::under("page.send", cx);
                    this.hub.update(cx, |_, cx| cx.emit(HubEvent::Run(SEND)));
                }
            }));
        Some(ui_focus_id(button, "page.send", focused).into_any_element())
    }
}
