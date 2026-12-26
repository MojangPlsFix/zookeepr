//! `core.settings` on its way to the core, and what a changed preference makes void in the app.

use serde_json::Value;
use zookeepr_proto::msg::{CORE_SETTINGS, DISPLAY_SET, Settings};

use super::{EnvConn, Pending};

impl EnvConn {
    /// `core.settings` with `settings` after a config reload; a core that is not connected gets them when it is.
    ///
    /// What the core told under another `harness_hooks` (its agents' setup) or `[agents] check_updates` (what is
    /// published for them) is void at once, and so is an answer still on its way. The setup is read again here, the
    /// versions by whoever shows them ([`EnvConn::versions_outdated`]). True when the setup became void.
    pub fn push_settings(&mut self, settings: Settings) -> bool {
        let differs = |of: fn(&Settings) -> bool| self.settings.as_ref().is_none_or(|old| of(old) != of(&settings));
        // The skill, all that an older core sets up, does not depend on it.
        let hooks = self.sets_up() && differs(|s| s.resume.harness_hooks);
        let check = differs(|s| s.agents.check_updates);
        self.settings = Some(settings);
        if check {
            self.versions.unpublish();
        }
        if self.state.accepts_input() {
            self.send_settings();
        }
        if hooks {
            self.setup = None;
            self.setup_from = self.next_id;
            self.read_setup();
        }
        hooks
    }

    /// `core.settings` and `display.set`, as they are now.
    pub(super) fn send_preferences(&mut self) {
        self.send_settings();
        let display = serde_json::to_value(&self.display).unwrap_or(Value::Null);
        self.request(DISPLAY_SET, display, Pending::Fire(DISPLAY_SET));
    }

    /// A terminal cell is `cell` device pixels now, which programs size their pictures by, and a terminal has `grid` cells.
    pub fn set_cell(&mut self, cell: [u16; 2], grid: [u16; 2]) {
        if std::mem::replace(&mut self.display.cell, cell) != cell {
            self.display.grid = grid;
            let display = serde_json::to_value(&self.display).unwrap_or(Value::Null);
            self.live_request(DISPLAY_SET, display, Pending::Fire(DISPLAY_SET));
        }
    }

    fn send_settings(&mut self) {
        if let Some(settings) = &self.settings {
            let params = serde_json::to_value(settings).unwrap_or(Value::Null);
            self.request(CORE_SETTINGS, params, Pending::Fire(CORE_SETTINGS));
        }
    }
}
