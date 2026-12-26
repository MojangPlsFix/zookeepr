//! The barrier after a trigger that makes the cores work on their own ([`Driver::settle_cores`]).

use std::time::{Duration, Instant};

use zookeepr_app::vm::status_pace::WINDOW_MS;

use super::super::report::untimed;
use super::{Driver, PATIENCE, POLL};

impl Driver {
    /// Waits until what the app's last trigger started in its cores has reached the app, so the frames counted next
    /// are the app's own. Gaining focus is such a trigger: the core of the environment shown refreshes git (stale
    /// worktrees, the selected project, git projects not listed yet) and publishes the worktrees it read, and each
    /// batch draws a frame at whatever fake time the test has reached when its bytes arrive.
    ///
    /// 1. No request of the app is pending: the cores took its `app.view`, so those refreshes are in flight.
    /// 2. The app sends `worktree.list {refresh: true}` on that core's link ([`RootView::sync_shown_link`]); the
    ///    core answers it once every git project is refreshed (the refresh in flight, then one rerun, each applied)
    ///    and after all it queued for that link before, so once nothing is pending again the app has read it all.
    ///
    /// The case waits here for the cores' `git` processes, which is no work of its own ([`untimed`]).
    ///
    /// [`RootView::sync_shown_link`]: zookeepr_app::ui::root::RootView::sync_shown_link
    pub fn settle_cores(&mut self) {
        let Some(connected) = &self.core else { return };
        let root = connected.root.clone();
        let start = Instant::now();
        let answered = |driver: &mut Driver, what: &str| loop {
            driver.cx.run_until_parked();
            if !driver.cx.update(|cx| root.read(cx).requests_pending()) {
                return;
            }
            assert!(start.elapsed() < PATIENCE, "{}: {what} never answered", driver.scenario);
            std::thread::sleep(POLL);
        };
        untimed(|| {
            answered(self, "the app's requests (its `app.view`)");
            self.cx.update(|cx| root.update(cx, |root, _| root.sync_shown_link()));
            answered(self, "the app's `worktree.list {refresh: true}` reads");
        });
        // Two statuses of one terminal read here came at one moment of the test's clock: the second is shown later.
        self.advance(Duration::from_millis(WINDOW_MS));
    }
}
