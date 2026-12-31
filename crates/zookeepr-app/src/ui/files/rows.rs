//! What the rows of the sidebar and the bars of the page are made of.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, FocusHandle, HighlightStyle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Point, Render, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};
use zookeepr_proto::files::ChangeKind;
use zookeepr_proto::model::LineCount;
use zookeepr_proto::text::hidden;

use super::look;
use crate::icons::Icon;
use crate::ui::button;
use crate::ui::fonts::{mono_font, tabular_font, ui_font};
use crate::ui::icons::icon;
use crate::ui::menu;
use crate::ui::root::UiZoom;
use crate::ui::tabs::{keep_focus, said_tooltip, text_width};
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::{self, Color, Hairlines as _, RowState};
use crate::vm::a11y::{Name, activates};
use crate::vm::ahead::{Way, counters};
use crate::vm::files::{changes, tree};
use crate::vm::metrics::ZoomStep;

/// `name` as it can be shown: nothing in it hides or turns the text around it.
pub fn plain(name: &str) -> SharedString {
    let odd = |c: char| c.is_control() || hidden(c);
    let shown: Cow<'_, str> = if name.contains(odd) {
        name.replace(odd, "\u{fffd}").into()
    } else {
        name.into()
    };
    SharedString::from(shown.into_owned())
}

/// The letter that says how a file changed.
pub fn letter(kind: ChangeKind) -> Div {
    let color = match kind {
        ChangeKind::Added => look::PLUS,
        ChangeKind::Modified | ChangeKind::Renamed | ChangeKind::Changed => look::CHANGED,
        ChangeKind::Deleted | ChangeKind::Conflicted => look::MINUS,
    };
    div()
        .w(px(look::LEAD))
        .flex_none()
        .flex()
        .justify_center()
        .font(mono_font(false))
        .text_size(px(look::SMALL_TEXT))
        .text_color(color)
        .child(changes::letter(kind))
}

/// Something in the folder changed: where a file has its letter.
pub fn dot() -> Div {
    let dot = div().size(px(look::DOT)).rounded_full().bg(theme::MUTED);
    div()
        .w(px(look::LEAD))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(dot)
}

/// At a file with comments that wait.
pub fn comment_mark() -> Div {
    div()
        .flex_none()
        .child(icon(Icon::Comment, look::ICON_SMALL, theme::MUTED))
}

/// `+12 −3`; a side without lines is not there.
pub fn counts(lines: LineCount, zoom: ZoomStep) -> Option<Div> {
    let side = |n: u32, sign: &str, color: Color| (n > 0).then(|| div().text_color(color).child(format!("{sign}{n}")));
    let (added, removed) = (
        side(lines.added, "+", look::PLUS),
        side(lines.removed, "−", look::MINUS),
    );
    (added.is_some() || removed.is_some()).then(|| {
        div()
            .flex_none()
            .flex()
            .gap(px(look::LEAD_GAP))
            .font(tabular_font(400))
            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
            .children(added)
            .children(removed)
    })
}

/// How wide [`counts`] are.
pub fn counts_width(lines: LineCount, zoom: ZoomStep, window: &Window) -> f32 {
    let side = |n: u32| match n {
        0 => None,
        _ => Some(text_width(window, &format!("+{n}"), zoom.scaled(look::SMALL_TEXT))),
    };
    match (side(lines.added), side(lines.removed)) {
        (Some(added), Some(removed)) => added + look::LEAD_GAP + removed,
        (added, removed) => added.or(removed).unwrap_or(0.0),
    }
}

/// `text` with the counters of a branch in it coloured: what it is ahead of the other as added lines are, what it is behind
/// as removed ones, as git's own short status does.
pub fn ahead_behind(text: impl Into<SharedString>) -> StyledText {
    let text = text.into();
    let marks = counters(&text).into_iter().map(|(at, way)| {
        let color = match way {
            Way::Ahead => look::PLUS,
            Way::Behind => look::MINUS,
        };
        (at, HighlightStyle::color(color.into()))
    });
    let marks: Vec<_> = marks.collect();
    StyledText::new(text).with_highlights(marks)
}

/// The chevron of what opens and folds.
pub fn chevron(open: bool) -> Div {
    let glyph = if open { Icon::ChevronDown } else { Icon::ChevronRight };
    div()
        .w(px(look::LEAD))
        .flex_none()
        .flex()
        .justify_center()
        .child(icon(glyph, look::ICON_SMALL, theme::MUTED))
}

/// A name that is cut where there is no room.
pub fn name(text: SharedString) -> Div {
    div().flex_shrink(1.0).min_w_0().truncate().child(text)
}

/// An empty row of the sidebar, `level` deep.
pub fn row(id: &str, level: usize, state: RowState, zoom: ZoomStep) -> Stateful<Div> {
    div()
        .id(SharedString::from(id.to_owned()))
        .relative()
        .w_full()
        .h(px(zoom.scaled(look::ROW)))
        .flex()
        .items_center()
        .gap(px(look::LEAD_GAP))
        .px(px(look::PADDING))
        .whitespace_nowrap()
        .text_size(px(zoom.scaled(look::ROW_TEXT)))
        .text_color(state.label())
        .when_some(state.fill(), |d, fill| d.bg(fill))
        .when(level > 0, |d| {
            let indent = level as f32 * look::INDENT - look::LEAD_GAP;
            d.child(div().w(px(indent)).flex_none())
        })
}

/// The keyboard cursor over its row.
pub fn cursor(state: RowState, window: &Window) -> Option<Div> {
    state.outline().map(|ink| {
        div()
            .absolute()
            .inset_0()
            .border(theme::hairline(window))
            .border_color(ink)
    })
}

/// A file or folder of the worktree that is dragged out of the sidebar: a terminal takes its path.
pub struct DraggedFile {
    /// From the worktree's root.
    pub path: String,
}

/// The name of what is dragged, beside the pointer.
pub struct Ghost {
    pub name: SharedString,
    /// Where the row was pressed: GPUI draws this where the row would be.
    pub pressed: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let label = div()
            .flex_none()
            .h(px(zoom.scaled(look::ROW)))
            .px(px(look::CODE_PADDING))
            .flex()
            .items_center()
            .relative()
            .bg(theme::FILL_SELECTED)
            .font(ui_font(400))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .text_color(theme::FG_STRONG)
            .whitespace_nowrap()
            .child(self.name.clone())
            .hairlines(theme::Sides::ALL, theme::LINE_STRONG, window);
        div()
            .flex()
            .pl(self.pressed.x + px(look::PADDING))
            .pt(self.pressed.y + px(look::CODE_PADDING))
            .child(label)
    }
}

/// `row` can be dragged as the file or folder `path`.
pub fn dragged(row: Stateful<Div>, path: &str) -> Stateful<Div> {
    let file = DraggedFile { path: path.to_owned() };
    row.on_drag(file, |file, pressed, _, cx| {
        let name = plain(tree::name(&file.path));
        cx.new(|_| Ghost { name, pressed })
    })
}

/// A line instead of rows.
pub fn note(id: &'static str, text: impl Into<SharedString>, error: bool, zoom: ZoomStep) -> AnyElement {
    let color = if error { theme::ERROR.color } else { theme::MUTED };
    let line = div()
        .w_full()
        .flex_none()
        .px(px(look::PADDING))
        .py(px(look::LEAD_GAP))
        .text_size(px(zoom.scaled(look::ROW_TEXT)))
        .text_color(color)
        .child(text.into());
    ui_id(line, id).into_any_element()
}

/// How a button looks: its id, the tooltip that names it, its icon.
pub struct Tool {
    pub id: &'static str,
    pub tip: SharedString,
    pub icon: Icon,
    /// What it switches is on.
    pub on: bool,
    /// It cannot do anything now.
    pub off: bool,
}

thread_local! {
    /// What each tool says now: a press may turn it while its tooltip is there or about to come.
    static TIPS: RefCell<HashMap<&'static str, SharedString>> = RefCell::default();
}

/// A button of a bar: a Tab stop with the 1 px ring, `Enter`, `Space` or a click runs `press`.
pub fn tool(
    tool: Tool,
    focus: &FocusHandle,
    window: &Window,
    press: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let Tool {
        id,
        tip,
        icon: glyph,
        on,
        off,
    } = tool;
    let named = Name::of(&tip);
    TIPS.with_borrow_mut(|tips| tips.insert(id, tip.clone()));
    let focused = focus.is_focused(window);
    let tips =
        move |_: &mut Window, cx: &mut App| said_tooltip(move || TIPS.with_borrow(|tips| tips.get(id).cloned()), cx);
    if off {
        let off = button::Off {
            id: id.into(),
            focus: Some(focus.clone()),
            sign: glyph,
            size: (look::TOOL, look::ICON),
            label: tip,
        };
        return button::off(off, window, tips);
    }
    let color = if on { theme::FG_STRONG } else { theme::MUTED };
    let click = press.clone();
    let button = keep_focus(div().id(id))
        .role(Role::Button)
        .aria_label(named.label.to_owned())
        .aria_selected(on)
        .when_some(named.chord, |d, chord| d.aria_keyshortcuts(chord.to_owned()))
        .track_focus(&focus.clone().tab_stop(true))
        .relative()
        .size(px(look::TOOL))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.bg(theme::FILL_SELECTED))
        .hover(|s| s.bg(theme::FILL_HOVER))
        .child(icon(glyph, look::ICON, color))
        .when(focused && window.last_input_was_keyboard(), |d| {
            d.child(theme::focus_ring(window))
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                cx.stop_propagation();
                press(window, cx);
            }
        })
        .on_click(move |event: &ClickEvent, window, cx| {
            if !event.is_keyboard() {
                click(window, cx);
            }
        })
        .tooltip(tips);
    ui_focus_id(button, id, focused).into_any_element()
}

/// The button `id`, which opens a menu under itself.
pub fn with_menu(id: &'static str, button: AnyElement, cx: &App) -> Div {
    div()
        .relative()
        .flex_none()
        .rounded(px(theme::RADIUS_MAX))
        .bg(if menu::held(id, cx) {
            theme::FILL_HOVER
        } else {
            theme::BG
        })
        .child(button)
        .children(menu::stand(id, cx))
}
