//! STUB of slice C.
use gpui::Context;

use super::RootView;
use crate::conn::Launch;

impl RootView {
    pub(super) fn connect_asking(&mut self, env: usize, launch: Launch, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let batch = s.envs[env].spec.launch.replace(launch);
        self.spawn_link(env, cx);
        if let Some(s) = self.session.as_mut() {
            s.envs[env].spec.launch = batch;
        }
    }

    pub(super) fn with_questions(
        &mut self,
        _env: usize,
        launch: Launch,
        _cancelled: impl FnOnce(&mut RootView, &mut Context<RootView>) + 'static,
        ready: impl FnOnce(&mut RootView, Launch, &mut Context<RootView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        ready(self, launch, cx);
    }

    pub(super) fn end_questions(&mut self, _env: usize, _cx: &mut Context<Self>) {}
}
