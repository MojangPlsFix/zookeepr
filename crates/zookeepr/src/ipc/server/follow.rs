//! What follows a change of the app's view, its connection or its settings.

use std::sync::Arc;

use super::Shared;
use crate::core::settings::Push;

impl Shared {
    /// The attached app's `app.view` changed, or a connection left (its end clears its view).
    pub(crate) fn view_changed(self: &Arc<Self>) {
        self.git.view_changed(self);
        self.usage_view_changed();
        self.agents_viewed();
        self.resumer.follow(self);
    }

    /// [`Shared::apply_prefs`], and what waits for the app or its settings follows: every app pushes them when it
    /// connects.
    pub(crate) fn take_prefs(self: &Arc<Self>, push: Push) -> Result<(), String> {
        let applied = self.apply_prefs(push);
        self.resumer.follow(self);
        applied
    }
}
