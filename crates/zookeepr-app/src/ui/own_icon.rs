//! The icons the user chose for a project, group, worktree or tab (D31), wherever they stand.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, StyledImage as _, div, px};
use zookeepr_proto::model::{Icon as Chosen, Style};

use crate::icons::Icon;
use crate::ui::picture::picture;
use crate::ui::{
    icons,
    theme::{self, Color},
};
use crate::vm::tree::{IconDraw, icon_draw, tint};

/// `metrics.icon_box`, `limits.custom_icon_px`.
const ICON_BOX: f32 = 14.0;
const CUSTOM_ICON: f32 = 16.0;

/// The icon `icon` in `color`, in `ink` without one; a picture keeps its colours, and one that cannot be drawn leaves the place
/// to `own`. `None` where nothing is chosen.
pub fn chosen_icon(icon: Option<&Chosen>, color: Option<&str>, ink: Color, own: Option<Icon>) -> Option<AnyElement> {
    Some(match icon_draw(icon, &theme::CURATED_ICONS)? {
        IconDraw::Glyph(c) => icons::glyph(c, ICON_BOX, colored(color, ink)).into_any_element(),
        IconDraw::Image(path) => {
            let ink = colored(color, ink);
            picture(&path, CUSTOM_ICON)
                .when_some(own, |img, own| {
                    img.with_fallback(move || {
                        let middle = div().size_full().flex().items_center().justify_center();
                        middle.child(icons::icon(own, ICON_BOX, ink)).into_any_element()
                    })
                })
                .into_any_element()
        }
    })
}

fn colored(color: Option<&str>, ink: Color) -> Color {
    tint(color, &theme::SWATCHES).map_or(ink, Color::hex)
}

/// The icon in its box: the user's, else `own`, that of the thing itself; in the user's colour, else in `ink`.
pub fn icon_box(own: Icon, icon: Option<&Chosen>, color: Option<&str>, ink: Color) -> gpui::Div {
    let icon = chosen_icon(icon, color, ink, Some(own))
        .unwrap_or_else(|| icons::icon(own, ICON_BOX, colored(color, ink)).into_any_element());
    boxed(icon)
}

/// `icon` in the middle of its box, which a picture stands over the edge of.
pub fn boxed(icon: AnyElement) -> gpui::Div {
    div()
        .flex_none()
        .size(px(ICON_BOX))
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
}

/// [`icon_box`] of a tab, whose own icon is its program's.
pub fn tab_icon(own: Icon, style: &Style, ink: Color) -> gpui::Div {
    icon_box(own, style.icon.as_ref(), style.color.as_deref(), ink)
}
