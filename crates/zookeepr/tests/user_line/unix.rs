//! The Unix shells of these tests: an instance per shell, and commands that run until they are let go.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp};

use crate::rig::*;

/// The shells to run: bash and zsh must be there, fish where it is installed.
pub fn shells() -> Vec<PathBuf> {
    ["bash", "zsh", "fish"]
        .iter()
        .filter_map(|name| {
            let path = std::env::var_os("PATH")?;
            let found = std::env::split_paths(&path)
                .map(|dir| dir.join(name))
                .find(|path| path.is_file());
            assert!(found.is_some() || *name == "fish", "{name} is required");
            found
        })
        .collect()
}

/// Every shell's startup file, with a short prompt (the project's path is long): it waits for whoever opens `~/gate`, when that pipe is there, and draws a right prompt.
/// The core's own look at the login shell passes: it may come late, and a new terminal waits for it.
/// fish's is under `config`, where its history goes too: the home's `.config` is read-only.
fn startup(inst: &Instance, config: &Path) {
    let home = inst.path("home");
    fs::create_dir_all(config.join("fish")).unwrap();
    let gate = home.join("gate").display().to_string();
    // Two lines, colour and no ASCII, as starship draws them.
    let posix = format!("[ -z \"$ZOOKEEPR_RESOLVING_ENVIRONMENT\" ] && [ -p {gate} ] && cat {gate} >/dev/null\n");
    let bash = r"PS1='\[\e[32m\]╭ proj\[\e[0m\]\n\[\e[36m\]❯\[\e[0m\] '";
    fs::write(home.join(".bashrc"), format!("{posix}{bash}\n")).unwrap();
    let zsh = r"PS1=$'%F{green}╭ proj%f\n%F{cyan}❯%f '";
    fs::write(home.join(".zshrc"), format!("{posix}{zsh}\nRPROMPT='[right]'\n")).unwrap();
    let fish = "function fish_prompt; set_color green; echo '╭ proj'; set_color cyan; echo -n '❯ '; set_color normal; end\n\
                function fish_right_prompt; echo '[right]'; end\n";
    fs::write(
        config.join("fish/config.fish"),
        format!("test -z \"$ZOOKEEPR_RESOLVING_ENVIRONMENT\"; and test -p {gate}; and cat {gate} >/dev/null\n{fish}"),
    )
    .unwrap();
}

/// A test instance and the folder outside it that goes with it.
pub struct Rig {
    // Dropped first: its core ends before the folder goes.
    inst: Instance,
    _config: Scratch,
}

impl std::ops::Deref for Rig {
    type Target = Instance;

    fn deref(&self) -> &Instance {
        &self.inst
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // What is left of it is in the way of nothing.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A core whose terminals run `shell`, on the virtual clock, with a project.
pub fn instance(shell: &Path) -> Rig {
    build(shell, Instance::builder().virtual_clock(), None)
}

/// As [`instance`], with `rc` as the shell's prompt setup.
pub fn instance_with(shell: &Path, rc: &str) -> Rig {
    build(shell, Instance::builder().virtual_clock(), Some(rc))
}

/// As [`instance_with`] on the real clock.
pub fn real_instance(shell: &Path, rc: &str) -> Rig {
    build(shell, Instance::builder(), Some(rc))
}

fn build(shell: &Path, builder: InstanceBuilder, rc: Option<&str>) -> Rig {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let config = std::env::temp_dir().join(format!("zk-user-line-{}-{n}", std::process::id()));
    let inst = builder
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .bootstrap_env("XDG_CONFIG_HOME", config.to_str().unwrap())
        .bootstrap_env("XDG_DATA_HOME", config.to_str().unwrap())
        .build();
    startup(&inst, &config);
    if let Some(rc) = rc {
        let home = inst.path("home");
        for file in [
            home.join(".bashrc"),
            home.join(".zshrc"),
            config.join("fish/config.fish"),
        ] {
            fs::write(file, format!("{rc}\n")).unwrap();
        }
    }
    inst.start_daemon_direct();
    inst.project();
    // The passwd shell is the default: each shell is named, so that each really runs.
    TestApp::connect(&inst).ok("core.settings", json!({"shell": shell}));
    Rig {
        inst,
        _config: Scratch(config),
    }
}

pub fn shell_at_prompt(shell: &Path) -> (Rig, String) {
    let inst = instance(shell);
    let t = new_terminal(&inst);
    at_prompt(&inst, &t);
    (inst, t)
}

pub fn fifo(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

/// Lets whoever reads the pipe at `path` go on: opens its write end and closes it.
pub fn release(path: &Path) {
    drop(OpenOptions::new().write(true).open(path).unwrap());
}

/// [`release`] of what a command in terminal `t` reads; fails with the screen when none comes to read it.
#[track_caller]
pub fn release_command(inst: &Instance, t: &str, path: &Path) {
    const NONBLOCK: i32 = 0o4000;
    let start = Instant::now();
    // Without blocking, a pipe opens for writing only once someone reads it.
    while OpenOptions::new()
        .write(true)
        .custom_flags(NONBLOCK)
        .open(path)
        .is_err()
    {
        assert!(
            start.elapsed() < PATIENCE,
            "the command does not run:\n{}",
            screen(inst, t)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// A command that runs until [`release`] of the returned pipe, then does `then`.
pub fn blocked(inst: &Instance, name: &str, then: &str) -> (String, PathBuf) {
    let pipe = inst.path(&format!("test/{name}.fifo"));
    fifo(&pipe);
    let block = inst.helper("zk-test-block");
    (format!("{} {}; {then}", block.display(), pipe.display()), pipe)
}
