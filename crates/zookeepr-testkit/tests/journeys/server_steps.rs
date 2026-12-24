//! What journeys with a server over SSH share: the testkit's `sshd` as the server and the real core there.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake::FakeHarness;
use zookeepr_testkit::{Instance, Must as _, Sshd, bin_dir};

use crate::git_steps::until;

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

/// The client's `ssh` knows the server by another name too: an address of its own for the same login.
pub fn also_called(sshd: &Sshd, name: &str) {
    let file = sshd.client_dir().join("config");
    let config = std::fs::read_to_string(&file).must("the client's config");
    let (first, rest) = config.split_once("Host *").must("the server's block");
    let again = first.replacen("Host box\n", &format!("Host {name}\n"), 1);
    std::fs::write(&file, format!("{first}{again}Host *{rest}")).must("write the client's config");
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

/// A `claude` beside the tab `shell`, which was the only one; returns its tab.
#[track_caller]
pub fn agent_tab(app: &mut AppDriver, shell: &str) -> String {
    app.action("tab.new_claude");
    // The welcome of a core that just started may not name the programs yet: then the chooser asks which one.
    let chooses = until(app, "the server's claude", |state| {
        let programs = state["palette"]["results"].as_array();
        let chooses = programs.is_some_and(|rows| rows.contains(&json!("harness:claude")));
        (chooses || tabs(state).len() == 2).then_some(chooses)
    });
    if chooses {
        app.type_text("claude");
        app.keys("enter");
    }
    until(app, "the agent's tab", |state| {
        let active = state["active_tab"].as_str()?;
        (tabs(state).len() == 2 && active != shell && !active.starts_with("pending:")).then(|| active.to_owned())
    })
}

/// The programs that run from below `dir`.
pub fn running_from(dir: &Path) -> Vec<PathBuf> {
    let processes = std::fs::read_dir("/proc").must("the processes").flatten();
    let programs = processes.filter_map(|p| std::fs::read_link(p.path().join("exe")).ok());
    programs.filter(|program| program.starts_with(dir)).collect()
}
