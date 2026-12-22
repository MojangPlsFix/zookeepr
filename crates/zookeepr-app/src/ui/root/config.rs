//! The banner about problems in `config.toml` (AC-CONFIG-01), in the dress of the connection banners (AC-STATE-20).

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div};

use super::{CONFIG_OPEN, ICON_BOX, RootView, bar, bar_action};
use crate::icons::Icon;
use crate::ui::actions;
use crate::ui::icons::icon;
use crate::ui::test_ids::ui_id;
use crate::ui::theme;
use crate::ui::window::AppConfig;
use crate::vm::remove::DISMISS;

impl RootView {
    /// The banner's text while `config.toml` has a problem the user did not dismiss.
    pub fn config_problem(&self, cx: &gpui::App) -> Option<String> {
        self.config_notice.text(cx.try_global::<AppConfig>()?.problems())
    }

    fn dismiss_config_problem(&mut self, cx: &mut Context<Self>) {
        self.config_notice.dismiss(AppConfig::get(cx).problems());
        cx.notify();
    }

    /// `term.banner:config`: the first problem with its line, what applies instead, `Open config` and `Dismiss`. The
    /// text wraps instead of being cut: its end says what applies.
    pub(super) fn config_banner(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The open settings page says itself why a broken file leaves nothing to change.
        if self.settings.is_some() && AppConfig::get(cx).loader().broken().is_some() {
            return None;
        }
        let text = self.config_problem(cx)?;
        let open = actions::find(CONFIG_OPEN).map_or(CONFIG_OPEN, |a| a.title);
        let row = bar(window)
            .h_auto()
            .min_h(gpui::px(super::BANNER_HEIGHT))
            .py(gpui::px(5.0))
            .child(icon(Icon::Error, ICON_BOX, theme::ERROR.color))
            .child(div().flex_1().min_w_0().text_color(theme::FG).child(text))
            .child(bar_action(
                format!("term.banner.action:{open}"),
                open.to_owned(),
                cx.listener(|this, _, window, cx| {
                    this.run_action(CONFIG_OPEN, window, cx);
                }),
            ))
            .child(bar_action(
                format!("term.banner.action:{DISMISS}"),
                DISMISS.to_owned(),
                cx.listener(|this, _, _, cx| this.dismiss_config_problem(cx)),
            ));
        Some(ui_id(row, "term.banner:config").into_any_element())
    }
}
