//! Chrome icons (D28 as amended 2026-12-17): [`crate::icons`] assets served as GPUI's asset source and painted
//! with `svg()`, which rasterizes them at the window's device scale (anti-aliased at 125 % and 150 %, unlike icon
//! font glyphs through the text rasterizer) and tints them with a colour token.

use std::borrow::Cow;

use gpui::{
    AssetSource, InteractiveElement as _, IntoElement, SharedString, Styled as _, Svg, TimedTransformation, px, svg,
};

use crate::{
    icons::{self, Icon},
    ui::{test_ids::ui_icon, theme::Color},
};

/// The app's asset source: the chrome icons and the user glyphs exported from the embedded font.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icons::load(path))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|p| p.starts_with(path))
            .map(SharedString::new_static)
            .collect())
    }
}

/// The platform application with [`Assets`] as its asset source.
pub fn application() -> gpui::Application {
    gpui_platform::application().with_assets(Assets)
}

/// `icon` in a `size` px square, tinted `color`.
pub fn icon(icon: Icon, size: f32, color: Color) -> impl IntoElement {
    ui_icon(square(icon.path(), size, color), icon.path())
}

/// [`icon`] that turns `hover` while the pointer is over its enclosing `group` (an icon button's own hover state).
pub fn icon_hovered(icon: Icon, size: f32, color: Color, group: &'static str, hover: Color) -> impl IntoElement {
    ui_icon(
        square(icon.path(), size, color).group_hover(group, move |s| s.text_color(hover)),
        icon.path(),
    )
}

/// [`icon`] turned about its centre by `turn`: a fixed pose, or one the window moves before each present without a
/// redraw (the working spinner).
pub fn turned(icon: Icon, size: f32, color: Color, turn: impl Into<TimedTransformation>) -> impl IntoElement {
    ui_icon(
        square(icon.path(), size, color).with_timed_transformation(turn.into()),
        icon.path(),
    )
}

/// The Symbols Nerd Font glyph `c` a user picked (D31) in a `size` px square, tinted `color`.
pub fn glyph(c: char, size: f32, color: Color) -> impl IntoElement {
    let path = SharedString::from(icons::glyph_path(c));
    ui_icon(square(path.clone(), size, color), path)
}

fn square(path: impl Into<SharedString>, size: f32, color: Color) -> Svg {
    svg().path(path).flex_none().size(px(size)).text_color(color)
}
