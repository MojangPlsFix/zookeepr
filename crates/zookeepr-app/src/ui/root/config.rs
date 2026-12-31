//! The banner about problems in `config.toml` (AC-CONFIG-01), in the dress of the connection banners (AC-STATE-20).

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Window};

use super::bar::{bar, bar_action, bar_text, sign};
use super::{CONFIG_OPEN, RootView};
use crate::ui::actions;
use crate::ui::test_ids::ui_id;
use crate::ui::window::AppConfig;
use crate::vm::config::Problem;
use crate::vm::remove::DISMISS;
use crate::vm::sign::Sign;

/// The problems in the file as the window last took them in, and whether it cannot be read at all: the banner goes by these, as
/// it moves everything below it and must not do so at any drawing.
pub(super) type Told = (Vec<Problem>, bool);

pub(super) fn told(cx: &gpui::App) -> Told {
    let config = cx.try_global::<AppConfig>();
    config.map_or_else(Told::default, |config| {
        (config.problems().to_vec(), config.loader().broken().is_some())
    })
}

impl RootView {
    /// The banner's text while `config.toml` has a problem the user did not dismiss.
    pub fn config_problem(&self) -> Option<String> {
        self.config_notice.text(&self.config_told.0)
    }

    fn dismiss_config_problem(&mut self, cx: &mut Context<Self>) {
        self.config_notice.dismiss(&self.config_told.0);
        cx.notify();
    }

    /// `term.banner:config`: the first problem with its line, what applies instead, `Open config` and `Dismiss`.
    pub(super) fn config_banner(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The open settings page says itself why a broken file leaves nothing to change.
        if self.settings.is_some() && self.config_told.1 {
            return None;
        }
        let text = self.config_problem()?;
        let open = actions::find(CONFIG_OPEN).map_or(CONFIG_OPEN, |a| a.title);
        let row = bar(window)
            .child(sign(Sign::Failed, "term.config.sign", cx))
            .child(bar_text(text, self.panes.sides.hold))
            .child(bar_action(
                format!("term.banner.action:{open}"),
                open.to_owned(),
                window,
                cx.listener(|this, _, window, cx| {
                    this.run_action(CONFIG_OPEN, window, cx);
                }),
            ))
            .child(bar_action(
                format!("term.banner.action:{DISMISS}"),
                DISMISS.to_owned(),
                window,
                cx.listener(|this, _, _, cx| this.dismiss_config_problem(cx)),
            ));
        Some(ui_id(row, "term.banner:config").into_any_element())
    }
}
