//! An app that starts another in its place on its own control channel and quits: the app's own update (E2E-35).

use std::time::Instant;

use super::AppDriver;
use crate::{Must as _, PATIENCE, POLL, eventually, procs};

impl AppDriver {
    /// Waits until the app has quit and the one it started in its place is ready on the same control channel; its pid.
    /// The caller ends it (tray Quit, [`AppDriver::wait_replacement_exit`]) before the driver goes.
    #[track_caller]
    pub fn wait_replaced(&mut self) -> u32 {
        let deadline = Instant::now() + PATIENCE;
        while self.ready_pid.is_none() {
            assert!(Instant::now() < deadline, "no app took this one's place");
            let _ = self.next_line(POLL);
        }
        let status = self.wait_exit(PATIENCE).must("the replaced app ends");
        assert!(status.success(), "the replaced app: {status}");
        self.exit_event = None;
        let pid = self.ready_pid.take().must("a pid");
        procs::own(pid);
        self.replacement = Some((pid, procs::start_time(pid).must("the new app runs")));
        pid
    }

    /// Waits until the app that took this one's place ([`AppDriver::wait_replaced`]) has ended.
    #[track_caller]
    pub fn wait_replacement_exit(&mut self) {
        let (pid, started) = self.replacement.take().must("an app took this one's place");
        eventually("the new app ends", PATIENCE, || !procs::alive(pid, started));
        procs::disown(pid);
    }
}
