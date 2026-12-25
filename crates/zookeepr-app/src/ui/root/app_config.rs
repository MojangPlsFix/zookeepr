//! `zookeepr config …`: an agent reads the settings, and changes those that are its to change
//! (`vm/settings/agent.rs`) as the settings page does.

use std::cell::RefCell;

use gpui::Context;
use zookeepr_proto::app_ask::ConfigRow;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::RootView;
use super::app_asks::refused;
use crate::ui::window::AppConfig;
use crate::vm::settings::agent::{self, Settings};

impl RootView {
    /// `ask` over the settings in force.
    pub(super) fn settings_for_agent<R>(
        &self,
        cx: &gpui::App,
        ask: impl FnOnce(&Settings<'_>) -> Result<R, ErrorBody>,
    ) -> Result<R, ErrorBody> {
        let config = cx.try_global::<AppConfig>();
        let config = config.ok_or_else(|| ErrorBody::new(ErrorCode::Internal, "there are no settings"))?;
        self.shortcuts(config.config(), |shortcuts| {
            ask(&Settings {
                config: config.config(),
                is_set: &|path| config.loader().is_set(path),
                problems: config.problems(),
                shortcuts,
            })
        })
    }

    /// Sets the key at `path` to what `text` means, or resets it, for `who`; the user reads what it was.
    pub(super) fn change_for_agent(
        &mut self,
        path: &str,
        text: Option<&str>,
        who: &str,
        cx: &mut Context<Self>,
    ) -> Result<ConfigRow, ErrorBody> {
        self.settings_for_agent(cx, |settings| agent::may_change(path, settings.shortcuts))?;
        let old = RefCell::default();
        let (applied, result) = AppConfig::change(cx, path, |now| {
            let value = self.shortcuts(now, |shortcuts| {
                old.replace(agent::words(path, now, shortcuts));
                text.map(|text| agent::value(path, text, shortcuts)).transpose()
            })?;
            self.set_key(path, value.as_ref(), now)
        });
        if applied {
            self.push_settings(cx);
        }
        result.map_err(refused)?;
        let old = old.into_inner();
        let (row, told) = self.settings_for_agent(cx, |settings| {
            let new = agent::words(path, settings.config, settings.shortcuts);
            let told = (new != old).then(|| agent::changed(who, path, (&old, &new), settings.shortcuts));
            Ok((settings.get(path)?, told))
        })?;
        if let Some(told) = told {
            self.tell_change(told);
        }
        Ok(row)
    }
}
