//! `core.restart`: the guarded one a core of another build gets first, the one the user confirms on the update banner,
//! and what a core that refuses either leaves (D11; the decisions are `vm/upgrade.rs`).

use serde_json::json;
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::mgmt::CORE_RESTART;

use super::refusal::refused;
use super::{EnvConn, Pending, Update};
use crate::vm::upgrade::Upgrade;

impl EnvConn {
    /// `core.restart {if_idle:false}`, the update banner's action: to a core that refused the handshake, or, once
    /// the user confirms, to a core of another build that refused the silent restart (sent once). False (nothing
    /// sent) otherwise.
    pub fn restart_core(&mut self) -> bool {
        if self.upgrade != Upgrade::Mismatch && !self.upgrade.confirm() {
            return false;
        }
        // The bar stays until the link ends: a terminal that grew into its place would send the draining core a
        // resize, which alpha 6's core passes on after it has handed the screen over.
        self.state.restarting();
        self.request(CORE_RESTART, json!({ "if_idle": false }), Pending::Fire(CORE_RESTART))
    }

    /// The answer to the guarded restart: the core drains (its end reconnects), or the update banner shows and
    /// the app connects as usual.
    pub(super) fn guarded_answer(&mut self, reply: Result<(), &ErrorBody>) -> Vec<Update> {
        let live = self.welcome.as_ref().map_or(0, |w| w.live_terminals);
        let (upgrade, connect) = Upgrade::guarded(reply, live);
        self.set_upgrade(upgrade);
        if connect {
            self.connect_sequence();
        }
        vec![Update::Phase]
    }

    /// The core refused the restart the user confirmed: the banner offers it again, and the core takes requests as
    /// before, first what it did not get meanwhile. One that is stopping already ends its link.
    pub(super) fn restart_refused(&mut self, err: &ErrorBody) -> Vec<Update> {
        if self.upgrade == Upgrade::Restarting {
            let live = self.terminals.iter().filter(|t| t.running).count();
            let (upgrade, stays) = Upgrade::guarded(Err(err), u32::try_from(live).unwrap_or(u32::MAX));
            self.set_upgrade(upgrade);
            if stays {
                self.send_preferences();
                if let Some(view) = self.held_view.take() {
                    self.push_view(view);
                }
            }
        }
        self.state.restart_refused();
        let mut updates = vec![Update::Phase];
        updates.extend(refused(CORE_RESTART, err));
        updates
    }

    fn set_upgrade(&mut self, upgrade: Upgrade) {
        self.upgrade = upgrade;
        self.state.set_update(upgrade.banner().map(|busy| busy.live_terminals));
    }
}
