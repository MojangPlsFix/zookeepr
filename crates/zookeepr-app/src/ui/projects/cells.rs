//! The tree row cells (M2.U1, M3.U3): the lead slot, names with their filter match, folder and worktree cells and what
//! waits in a folded project or group. Split from `projects.rs` (file size).

use gpui::App;

use super::*;
use crate::ui::files::{ahead_behind, counts, look};
use crate::ui::picture::picture;
use crate::vm::rail::done_text;
use crate::vm::status::Inside;
use crate::vm::tabs::TabStatus;

/// The lead slot: `metrics.tree.lead` square with `lead_margin` after it; a chevron, or (M3) a status glyph.
fn lead(key: &str, content: Option<AnyElement>) -> impl IntoElement {
    ui_id(
        div()
            .w(px(LEAD))
            .h(px(LEAD))
            .mr(px(LEAD_MARGIN))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .children(content),
        format!("panel.tree.row.lead:{key}"),
    )
}

/// `text` with its filter match (R4, AC-PANEL-08): `fg_strong` at `type.roles.match` weight, no background.
fn matched(text: &str, range: Option<&Range<usize>>) -> StyledText {
    let highlight = HighlightStyle {
        color: Some(theme::FG_STRONG.into()),
        font_weight: Some(FontWeight(MATCH_WEIGHT)),
        ..Default::default()
    };
    let range = range.filter(|r| text.get((*r).clone()).is_some()).cloned();
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(range.map(|r| (r, highlight)))
}

/// The name cell: shrinks and ellipsizes after the branch has given way (AC-TREE-06).
fn name_cell(key: &str, name: &str, weight: u16, highlight: Option<&Range<usize>>) -> impl IntoElement {
    ui_id(
        div()
            .flex_shrink(1.0)
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .font(ui_font(weight))
            .child(matched(name, highlight)),
        format!("panel.tree.row.name:{key}"),
    )
}

/// chevron · icon · name (AC-TREE-02): the chevron `icon_small` `muted`; the icon in its `icon_box`, tinted by the
/// colour when it is a glyph (AC-TREE-08), the default folder `muted` (AC-TREE-07), an image untinted.
pub(super) fn folder_cells(key: &str, folder: &Folder, row: &Row, marks: &Marks) -> Vec<AnyElement> {
    let chevron = if folder.open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let ink = tint(folder.color.as_deref(), &theme::SWATCHES).map_or(theme::MUTED, Color::hex);
    let icon = match icon_draw(folder.icon.as_ref(), &theme::CURATED_ICONS) {
        Some(IconDraw::Glyph(c)) => icons::glyph(c, ICON_BOX, ink).into_any_element(),
        Some(IconDraw::Image(path)) => picture(&path, CUSTOM_ICON).into_any_element(),
        None => icons::icon(Icon::Folder, ICON_BOX, theme::MUTED).into_any_element(),
    };
    let weight = if marks.ancestor {
        ANCESTOR_WEIGHT
    } else if matches!(row.key, RowKey::Project(_)) {
        PROJECT_WEIGHT
    } else {
        ROW_WEIGHT
    };
    let chevron = ui_id(
        icons::icon(chevron, ICON_SMALL, theme::MUTED),
        format!("panel.tree.row.chevron:{key}"),
    );
    vec![
        lead(key, Some(chevron.into_any_element())).into_any_element(),
        ui_id(
            div()
                .w(px(ICON_BOX))
                .h(px(ICON_BOX))
                .mr(px(ICON_MARGIN))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
            format!("panel.tree.row.icon:{key}"),
        )
        .into_any_element(),
        name_cell(key, &folder.name, weight, marks.name.as_ref()).into_any_element(),
    ]
}

/// What waits in a folded project or group, right-aligned: its blocked agents as a number in `status.blocked.color`
/// without a plate (AC-TREE-21), then the done glyph where a result was not looked at yet (AC-TREE-25).
pub(super) fn waits_inside(key: &str, inside: Inside, zoom: ZoomStep, cx: &App) -> Option<gpui::Div> {
    let blocked = (inside.blocked > 0).then(|| {
        ui_id(
            div()
                .font(ui_font(COUNT_WEIGHT))
                .text_size(px(zoom.scaled(HEADER_SIZE)))
                .text_color(theme::BLOCKED.color)
                .child(inside.blocked.to_string()),
            format!("panel.tree.row.count:{key}"),
        )
    });
    let done = done_text(inside.done).map(|tip| {
        let id = format!("panel.tree.row.done:{key}");
        let glyph = status::glyph(TabStatus::Done, SharedString::from(id.clone()), cx);
        ui_id(glyph.tooltip(move |_, cx| tooltip(&tip, cx)), id)
    });
    (blocked.is_some() || done.is_some()).then(|| {
        div()
            .ml_auto()
            .pl(px(COUNTERS_PADDING))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(LEAD_MARGIN))
            .children(blocked)
            .children(done)
    })
}

/// `text`, a worktree's branch, dim beside its name: `type.roles.branch`, muted; it gives way before the name does and
/// is cut with an ellipsis (AC-TREE-06).
pub(crate) fn dim_branch(text: impl IntoElement, zoom: ZoomStep) -> gpui::Div {
    div()
        .font(mono_font(false))
        .text_size(px(zoom.scaled(MONO_SIZE)))
        .text_color(theme::MUTED)
        .ml(px(BRANCH_MARGIN))
        .flex_shrink(BRANCH_SHRINK)
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .child(text)
}

/// The width of `text` in `font` at `size`.
fn text_width(text: &str, font: gpui::Font, size: f32, window: &Window) -> f32 {
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: theme::FG.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().layout_line(text, px(size), &[run], None);
    f32::from(line.width)
}

/// `+214 −31`: the lines that changed in a worktree, as the strip shows them, and what stands beside them, where both leave
/// its whole name in the `room` its cells have (AC-TREE-28); the branch gives way to them.
fn changed_lines(worktree: &WorktreeRow, room: f32, zoom: ZoomStep, window: &Window) -> Option<gpui::Div> {
    let lines = worktree.lines?;
    let beside = Some(worktree.beside_lines()).filter(|text| !text.is_empty());
    let small = |text: &str| text_width(text, tabular_font(400), zoom.scaled(look::SMALL_TEXT), window);
    let side = |sign: &str, n: u32| if n > 0 { small(&format!("{sign}{n}")) } else { 0.0 };
    let both = lines.added > 0 && lines.removed > 0;
    let taken = text_width(&worktree.name, ui_font(ROW_WEIGHT), zoom.scaled(ROW_TEXT_SIZE), window)
        + COUNTERS_PADDING
        + side("+", lines.added)
        + side("−", lines.removed)
        + if both { look::LEAD_GAP } else { 0.0 }
        + beside.map_or(0.0, |text| {
            look::LEAD_GAP + text_width(text, mono_font(false), zoom.scaled(MONO_SIZE), window)
        });
    (taken.ceil() <= room).then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(look::LEAD_GAP))
            .children(counts(lines, zoom))
            .children(beside.map(|text| ahead_behind(text.to_owned())))
    })
}

/// glyph slot · name · branch · counters (AC-TREE-04, AC-TREE-05): a worktree without an agent leaves its slot
/// empty (D27); the branch shows only where the name does not say it; the counters only when non-zero, right-aligned, with
/// the changed lines in place of the `*` where the `room` for the cells after the slot allows it. The counters keep their
/// place while the row's actions stand over them (`acts`).
pub(super) fn worktree_cells(
    key: &str,
    worktree: &WorktreeRow,
    glyph: Option<AnyElement>,
    marks: &Marks,
    (room, acts): (f32, bool),
    window: &Window,
    zoom: ZoomStep,
) -> Vec<AnyElement> {
    let mono = |d: gpui::Div| {
        d.font(mono_font(false))
            .text_size(px(zoom.scaled(MONO_SIZE)))
            .text_color(theme::MUTED)
    };
    let branch = worktree.branch.as_ref().map(|branch| {
        ui_id(
            dim_branch(matched(branch, marks.branch.as_ref()), zoom),
            format!("panel.tree.row.branch:{key}"),
        )
        .into_any_element()
    });
    let counters = (!worktree.counters.is_empty()).then(|| {
        let counters = changed_lines(worktree, room, zoom, window)
            .unwrap_or_else(|| div().child(ahead_behind(worktree.counters.clone())));
        ui_id(
            mono(div())
                .ml_auto()
                .pl(px(COUNTERS_PADDING))
                .flex_none()
                .when(acts, |d| d.invisible())
                .child(counters),
            format!("panel.tree.row.git:{key}"),
        )
        .into_any_element()
    });
    let mut cells = vec![
        lead(key, glyph).into_any_element(),
        name_cell(key, &worktree.name, ROW_WEIGHT, marks.name.as_ref()).into_any_element(),
    ];
    cells.extend(branch);
    cells.extend(counters);
    cells
}
