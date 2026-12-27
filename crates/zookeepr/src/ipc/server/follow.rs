//! What follows a change of the app's view, its connection or its settings.

use std::sync::Arc;

use super::Shared;
use crate::core::settings::{self, Prefs, Push};
use crate::ipc::hub::ClientId;

impl Shared {
    /// An app's `app.view` changed, or a connection left (its end clears its view).
    pub(crate) fn view_changed(self: &Arc<Self>) {
        if let Err(err) = self.follow_app(None) {
            tracing::warn!(%err, "cannot keep the settings of the app the user went to");
        }
        self.git.view_changed(self);
        self.usage_view_changed();
        self.agents_viewed();
        self.resumer.follow(self);
    }

    /// Client `id` answers again after it was silent, which hid what it shows: that is looked at from now on.
    pub(crate) fn looks_again(self: &Arc<Self>, id: ClientId) {
        if let Some(view) = self.hub.view_of(id) {
            self.terminals.viewed(Some(&view), &view);
            self.view_changed();
        }
    }

    /// Client `id` pushed `push`; what waits for the app or its settings follows: every app pushes them when it connects.
    /// This computer's app always sets. Another computer's that only connects changes nothing: its values wait until the user
    /// is there.
    pub(crate) fn take_prefs(self: &Arc<Self>, id: ClientId, push: Push) -> Result<(), String> {
        let applied = self.follow_app(Some((id, push)));
        self.resumer.follow(self);
        applied
    }

    /// Puts what the leading app pushed in force ([`crate::ipc::hub::Hub::leading_prefs`]), after `push` of a client; a change
    /// is committed to `core.json` before this returns. Without one what is in force stays, but for a push that
    /// [`Prefs::revise`]s it.
    fn follow_app(&self, push: Option<(ClientId, Push)>) -> Result<(), String> {
        // Before the hub is read, so of two threads the later one also has the newer answer. Lock order: prefs → registry.
        let mut prefs = self.lock_prefs();
        let kept = push.map(|(id, push)| (self.hub.keep_prefs(id, push.clone()), push));
        let changed = match (self.hub.leading_prefs(), kept) {
            (Some(app), _) => prefs.adopt(app),
            (None, Some((before, push))) => prefs.revise(&before, push),
            (None, None) => false,
        };
        if changed { self.apply(&prefs) } else { Ok(()) }
    }

    fn apply(&self, prefs: &Prefs) -> Result<(), String> {
        let settings = prefs.effective_settings();
        self.usage.switches(settings.usage);
        self.projects.keep_closed(settings.closed);
        self.setup.sync(settings.resume.harness_hooks);
        match &self.core_file {
            Some(file) => file.update(|record| prefs.store(&mut record.rest)),
            None => Ok(()),
        }
    }

    /// The cell size in px for the size reports of a terminal that client `id` shows: its own, else that in force.
    /// Client `id` told its display: programs in the terminals whose size it owns hear how large a cell is.
    pub(crate) fn recell(&self, id: ClientId) {
        if let Some(display) = self.hub.display_of(id) {
            let [cols, rows] = display.grid;
            self.terminals
                .recell(id, settings::cell_px(Some(&display)), (cols, rows));
        }
    }

    pub(crate) fn cell(&self, id: ClientId) -> (u32, u32) {
        let own = self.hub.display_of(id);
        settings::cell_px(own.as_ref().or(self.lock_prefs().display.as_ref()))
    }
}
