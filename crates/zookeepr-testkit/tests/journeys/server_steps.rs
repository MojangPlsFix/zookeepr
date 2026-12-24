//! What journeys with a server over SSH share: the testkit's `sshd` as the server and the real core there.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake::FakeHarness;
use zookeepr_testkit::{Instance, Must as _, Sshd, bin_dir};

/// The environment of [`zookeepr_testkit::sshd::HOST`].
pub const SERVER: &str = "ssh:box";

/// A repository `work` with one commit in the server's home, and a `claude` there that is idle until it is told.
pub fn furnish(sshd: &Sshd) -> (PathBuf, FakeHarness) {
    let home = sshd.home();
    let repo = home.join("work");
    std::fs::create_dir_all(&repo).must("create the repository");
    let identity = ["-c", "user.name=zk", "-c", "user.email=zk@example.invalid"];
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "work"]].concat(),
    ] {
        let status = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .must("run git");
        assert!(status.success(), "git {args:?}: {status}");
    }
    // Beside the home, as an isolated core runs nothing out of the user's.
    let tools = home.with_file_name("tools");
    let fake = FakeHarness::install_at(&tools, &bin_dir().join("zk-fake-harness"), &["claude"]);
    fake.plan("[default]\nscript = \"wait.zkfake\"\n");
    fake.script("wait.zkfake", "emit 7501 state=idle app=claude-code\nwait ctl\n");
    // Bash's and zsh's: the core runs the login shell of whoever runs the test.
    for profile in [".bash_profile", ".zprofile"] {
        std::fs::write(home.join(profile), format!("PATH={}/fakebin:$PATH\n", tools.display()))
            .must("write the login's PATH");
    }
    (home, fake)
}

/// The app of `inst`, whose `ssh` knows the server and whose bundle holds the core under test.
pub fn launch(inst: &Instance, sshd: &Sshd) -> AppDriver {
    let bundle = inst.path("install/linux");
    if !bundle.exists() {
        std::fs::create_dir_all(&bundle).must("create the bundle's folder");
        std::fs::copy(bin_dir().join("zookeepr"), bundle.join("zookeepr")).must("bundle the core");
    }
    let path = format!("{}:/usr/bin:/bin", sshd.client_dir().display());
    AppDriver::launch_env(inst, &[], &[("PATH".to_owned(), path)])
}

pub fn tabs(state: &Value) -> Vec<String> {
    let strip = state["facts"]["strip"].as_array().must("the strip").iter();
    strip.filter_map(|id| id.as_str().map(str::to_owned)).collect()
}
