//! The barrier after a trigger that makes the cores work on their own ([`Driver::settle_cores`]).

use std::path::PathBuf;
use std::time::Instant;

use serde_json::json;

use super::{Client, Driver, PATIENCE, POLL};

impl Driver {
    /// Waits until what the app's last trigger started in its cores has reached the app, so the frames counted next
    /// are the app's own. Gaining focus is such a trigger: each core refreshes git (stale worktrees, the selected
    /// project, git projects not listed yet) and publishes the worktrees it read, and each batch draws a frame at
    /// whatever fake time the test has reached when its bytes arrive.
    ///
    /// 1. No request of the app is pending: the cores took its `app.view`, so those refreshes are in flight.
    /// 2. Each connected core answers `worktree.list {refresh: true}` on a link of its own, once every git project
    ///    is refreshed: the refresh in flight, then one rerun, each applied and queued to the app before the answer.
    /// 3. The app reads `status` on each of its links ([`RootView::sync_links`]); the core answers it after all it
    ///    queued for that link before, so once nothing is pending again the app has read it all.
    ///
    /// [`RootView::sync_links`]: zookeepr_app::ui::root::RootView::sync_links
    pub fn settle_cores(&mut self) {
        let Some(connected) = &self.core else { return };
        let (root, core) = (connected.root.clone(), connected.core.clone());
        let start = Instant::now();
        let answered = |driver: &mut Driver, what: &str| loop {
            driver.cx.run_until_parked();
            if !driver.cx.update(|cx| root.read(cx).requests_pending()) {
                return;
            }
            assert!(start.elapsed() < PATIENCE, "{}: {what} never answered", driver.scenario);
            std::thread::sleep(POLL);
        };
        answered(self, "the app's requests (its `app.view`)");
        for launch in core.envs.iter().filter_map(|e| e.core.as_ref().map(|c| &c.launch)) {
            Client::open(launch, PathBuf::new()).call("worktree.list", json!({ "refresh": true }));
        }
        self.cx.update(|cx| root.update(cx, |root, _| root.sync_links()));
        answered(self, "the app's `status` reads");
    }
}
