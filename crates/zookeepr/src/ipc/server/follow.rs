//! What follows a change of the app's view, its connection or its settings.

use std::sync::Arc;

use super::Shared;
use crate::core::settings::Push;
use crate::ipc::hub::ClientId;

impl Shared {
    /// The attached app's `app.view` changed, or a connection left (its end clears its view).
    pub(crate) fn view_changed(self: &Arc<Self>) {
        self.git.view_changed(self);
        self.usage_view_changed();
        self.agents_viewed();
        self.resumer.follow(self);
    }

    /// Client `id` answers again after it was silent, which hid what it shows: that is looked at from now on.
    pub(crate) fn looks_again(self: &Arc<Self>, id: ClientId) {
        if let Some(view) = self.hub.view_of(id) {
            self.terminals.viewed(&view);
            self.view_changed();
        }
    }

    /// [`Shared::apply_prefs`], and what waits for the app or its settings follows: every app pushes them when it
    /// connects.
    pub(crate) fn take_prefs(self: &Arc<Self>, push: Push) -> Result<(), String> {
        let applied = self.apply_prefs(push);
        self.resumer.follow(self);
        applied
    }
}
