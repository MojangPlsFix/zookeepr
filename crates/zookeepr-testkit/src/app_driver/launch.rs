//! The ways a test starts the app.

use std::path::Path;

use super::{AppDriver, installed_app};
use crate::Must as _;
use crate::instance::TestHome;

/// Records a `Not now` for the core of `home`, unless it has a record already (`setup.json`, PLAN §State files).
fn decline_setup(home: &TestHome) {
    let record = home.path("state/setup.json");
    if !record.exists() {
        std::fs::create_dir_all(home.path("state")).must("create the state dir");
        std::fs::write(&record, r#"{"version":1,"answer":"not_now"}"#).must("write setup.json");
    }
}

impl AppDriver {
    /// Launches the app with its main window and waits for its `ready` event.
    #[track_caller]
    pub fn launch(home: &TestHome) -> AppDriver {
        AppDriver::launch_with(home, &[])
    }

    /// [`AppDriver::launch`] with extra arguments (`&["--background"]`: the login launch, tray-only).
    #[track_caller]
    pub fn launch_with(home: &TestHome, args: &[&str]) -> AppDriver {
        AppDriver::launch_env(home, args, &[])
    }

    /// [`AppDriver::launch_with`] with variables on top of the home's environment
    /// (`FakeSessionBus::env`: the real StatusNotifierItem on that bus).
    #[track_caller]
    pub fn launch_env(home: &TestHome, args: &[&str], env: &[(String, String)]) -> AppDriver {
        AppDriver::launch_exe(home, &installed_app(home), args, env)
    }

    /// [`AppDriver::launch_env`] of the app at `exe` instead of the home's installed copy.
    #[track_caller]
    pub fn launch_exe(home: &TestHome, exe: &Path, args: &[&str], env: &[(String, String)]) -> AppDriver {
        decline_setup(home);
        AppDriver::start(home, exe, args, env)
    }

    /// [`AppDriver::launch`] for a user who was never asked `Set up your agents?`; every other launch comes after a
    /// `Not now`, so that the question covers no journey.
    #[track_caller]
    pub fn launch_unasked(home: &TestHome) -> AppDriver {
        AppDriver::start(home, &installed_app(home), &[], &[])
    }
}
