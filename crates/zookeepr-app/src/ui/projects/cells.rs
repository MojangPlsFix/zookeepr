//! The tree row cells (M2.U1, M3.U3): the lead slot, names with their filter match, folder and worktree cells and a
//! collapsed project's blocked count. Split from `projects.rs` (file size).

use super::*;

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

/// One Symbols Nerd Font glyph at `size` px in `color`.
pub(super) fn glyph(c: char, size: f32, color: Color) -> impl IntoElement {
    div()
        .font(ui_font(400))
        .text_size(px(size))
        .line_height(px(size))
        .text_color(color)
        .child(c.to_string())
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
        theme::CHEVRON_DOWN
    } else {
        theme::CHEVRON_RIGHT
    };
    let ink = tint(folder.color.as_deref(), &theme::SWATCHES).map_or(theme::MUTED, Color::hex);
    let icon = match icon_draw(folder.icon.as_ref(), &theme::CURATED_ICONS) {
        Some(IconDraw::Glyph(c)) => glyph(c, ICON_BOX, ink).into_any_element(),
        Some(IconDraw::Image(path)) => img(std::path::PathBuf::from(path))
            .w(px(CUSTOM_ICON))
            .h(px(CUSTOM_ICON))
            .flex_none()
            .into_any_element(),
        None => glyph(theme::DEFAULT_PROJECT_ICON, ICON_BOX, theme::MUTED).into_any_element(),
    };
    let weight = if marks.ancestor {
        ANCESTOR_WEIGHT
    } else if matches!(row.key, RowKey::Project(_)) {
        PROJECT_WEIGHT
    } else {
        ROW_WEIGHT
    };
    let chevron = ui_id(
        glyph(chevron, ICON_SMALL, theme::MUTED),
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

/// A collapsed project's blocked agents (AC-TREE-21): right-aligned, `type.roles.section_count` metrics in
/// `status.blocked.color`, no plate.
pub(super) fn project_count(key: &str, count: String, zoom: ZoomStep) -> AnyElement {
    ui_id(
        div()
            .ml_auto()
            .pl(px(COUNTERS_PADDING))
            .flex_none()
            .font(ui_font(COUNT_WEIGHT))
            .text_size(px(zoom.scaled(HEADER_SIZE)))
            .text_color(theme::BLOCKED.color)
            .child(count),
        format!("panel.tree.row.count:{key}"),
    )
    .into_any_element()
}

/// glyph slot · name · branch · counters (AC-TREE-04, AC-TREE-05): a worktree without an agent leaves its slot
/// empty (D27); the branch shows only for an aliased worktree; the counters only when non-zero, right-aligned.
pub(super) fn worktree_cells(
    key: &str,
    worktree: &WorktreeRow,
    glyph: Option<AnyElement>,
    marks: &Marks,
    zoom: ZoomStep,
) -> Vec<AnyElement> {
    let mono = |d: gpui::Div| {
        d.font(mono_font(false))
            .text_size(px(zoom.scaled(MONO_SIZE)))
            .text_color(theme::MUTED)
    };
    let branch = worktree.branch.as_ref().map(|branch| {
        ui_id(
            mono(div())
                .ml(px(BRANCH_MARGIN))
                .flex_shrink(BRANCH_SHRINK)
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(matched(branch, marks.branch.as_ref())),
            format!("panel.tree.row.branch:{key}"),
        )
        .into_any_element()
    });
    let counters = (!worktree.counters.is_empty()).then(|| {
        ui_id(
            mono(div())
                .ml_auto()
                .pl(px(COUNTERS_PADDING))
                .flex_none()
                .child(worktree.counters.clone()),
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
