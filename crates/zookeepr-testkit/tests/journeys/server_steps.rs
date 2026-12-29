//! What journeys with a server over SSH share: the testkit's `sshd` as the server and the real core there.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake::FakeHarness;
use zookeepr_testkit::{Instance, Journey, Must as _, Sshd, bin_dir};

use crate::env_steps::{live_shell, select_env};
use crate::git_steps::until;
use crate::mouse_steps::{dialog, press};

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

/// An instance whose `config.toml` has the server.
pub fn with_server(j: &mut Journey) -> Instance {
    let inst = j.instance(|b| b);
    let config = inst.path("config/config.toml");
    std::fs::create_dir_all(config.parent().must("its folder")).must("create the folder of config.toml");
    std::fs::write(&config, "[servers.box]\ndestination = \"box\"\nname = \"Build box\"\n").must("write config.toml");
    inst
}

/// The state of environment `env` on the rail.
pub fn rail(state: &Value, env: &str) -> Option<String> {
    let buttons = state["rail"].as_array()?;
    let button = buttons.iter().find(|b| b["id"] == env)?;
    button["state"].as_str().map(str::to_lowercase)
}

/// Shows the server once it is connected.
#[track_caller]
pub fn on_server(app: &mut AppDriver) {
    until(app, "the server on the rail", |state| rail(state, SERVER).map(|_| ()));
    select_env(app, SERVER);
    // The first time the user says that zookeepr may be put there.
    let asks = until(app, "the server connected, or not set up", |state| {
        let asks = banner(state).as_deref() == Some("server_not_set_up");
        (asks || rail(state, SERVER)? == "connected").then_some(asks)
    });
    if asks {
        app.action("server.connect");
        dialog(app, "Set up zookeepr on Build box?");
        press(app, "action");
    }
    back(app);
}

/// Waits until the shown server is connected and nothing hangs over its terminal.
#[track_caller]
pub fn back(app: &mut AppDriver) {
    until(app, "the server connected", |state| {
        (rail(state, SERVER)? == "connected" && state["phase"] == "connected" && banner(state).is_none()).then_some(())
    });
}

pub fn banner(state: &Value) -> Option<String> {
    let key = state["banners"].as_array()?.first()?;
    key.as_str().map(str::to_owned)
}

/// Waits for the server's banner `key`.
#[track_caller]
pub fn told(app: &mut AppDriver, key: &str) {
    until(app, key, |state| (banner(state)? == key).then_some(()));
}

/// The project `~/work` of the server, and a shell in it.
pub fn work(app: &mut AppDriver) -> String {
    app.click_shown("panel.tree.add_project");
    app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
    app.type_text("~/work");
    app.keys("enter");
    app.wait(json!({"path": "$.projects", "len": 1}));
    app.ensure_project();
    live_shell(app)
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
