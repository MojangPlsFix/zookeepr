//! What these tests share: an instance per shell, the user at the app's stream, waits that are under way.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp, wait_for};

pub const HELD: &str = "message held for the user's line";
pub const WATCHING: &str = "terminal wait watching";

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
/// fish's is under `config`, where its history goes too: the home's `.config` is read-only.
fn startup(inst: &Instance, config: &Path) {
    let home = inst.path("home");
    fs::create_dir_all(config.join("fish")).unwrap();
    let gate = home.join("gate").display().to_string();
    // Two lines, colour and no ASCII, as starship draws them.
    let posix = format!("[ -p {gate} ] && cat {gate} >/dev/null\n");
    let bash = r"PS1='\[\e[32m\]╭ proj\[\e[0m\]\n\[\e[36m\]❯\[\e[0m\] '";
    fs::write(home.join(".bashrc"), format!("{posix}{bash}\n")).unwrap();
    let zsh = r"PS1=$'%F{green}╭ proj%f\n%F{cyan}❯%f '";
    fs::write(home.join(".zshrc"), format!("{posix}{zsh}\nRPROMPT='[right]'\n")).unwrap();
    let fish = "function fish_prompt; set_color green; echo '╭ proj'; set_color cyan; echo -n '❯ '; set_color normal; end\n\
                function fish_right_prompt; echo '[right]'; end\n";
    fs::write(
        config.join("fish/config.fish"),
        format!("test -p {gate}; and cat {gate} >/dev/null\n{fish}"),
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

pub fn new_terminal(inst: &Instance) -> String {
    ok(inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned()
}

pub fn shell_at_prompt(shell: &Path) -> (Rig, String) {
    let inst = instance(shell);
    let t = new_terminal(&inst);
    at_prompt(&inst, &t);
    (inst, t)
}

#[track_caller]
pub fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Whether a wait on `t` ends at once because the shell is at its prompt.
pub fn idle(inst: &Instance, t: &str) -> bool {
    ok(inst, &["terminal", "wait", t, "--timeout", "0"])["reason"] == "idle"
}

pub fn at_prompt(inst: &Instance, t: &str) {
    wait_for("the prompt", PATIENCE, || idle(inst, t).then_some(()));
}

pub fn screen(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "read", t])["text"].as_str().unwrap().to_owned()
}

pub fn shows(inst: &Instance, t: &str, text: &str) {
    wait_for(text, PATIENCE, || screen(inst, t).contains(text).then_some(()));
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

/// The app's stream to `t`: what is typed on it is the user's.
pub fn user(inst: &Instance, t: &str) -> (TestApp, u32) {
    let mut app = TestApp::connect(inst);
    let stream = app.attach(t, 100, 30, true);
    app.until_painted(stream);
    (app, stream)
}

/// Runs `args` on a thread and returns once the core logged `line` once more.
pub fn waiting(inst: &Instance, args: &[&str], line: &str) -> thread::JoinHandle<Value> {
    let before = inst.core_log().matches(line).count();
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run().envelope.unwrap());
    wait_for(line, PATIENCE, || {
        (inst.core_log().matches(line).count() > before).then_some(())
    });
    call
}

pub fn advance(inst: &Instance, ms: u64) {
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let reply = conn.call("test.clock", json!({"advance_ms": ms})).unwrap();
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
}

/// Lets the terminal be left alone long enough for an empty input on its screen to be believed.
pub fn leave_alone(inst: &Instance) {
    advance(inst, 2_000);
}

/// What `args` answers while the seconds pass.
pub fn answer(inst: &Instance, args: &[&str]) -> Value {
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run().envelope.unwrap());
    // Well under the minute after which it is given up.
    for _ in 0..20 {
        if call.is_finished() {
            break;
        }
        advance(inst, 1_000);
        thread::sleep(Duration::from_millis(50));
    }
    call.join().unwrap()
}

/// A message sent now goes in once the terminal was left alone: a shell may still draw when the first seconds pass.
#[track_caller]
pub fn goes_in(inst: &Instance, args: &[&str]) -> Value {
    let out = answer(inst, args);
    assert_eq!(out["ok"], true, "{out}: {}", screen(inst, args[2]));
    out["result"].clone()
}

/// A message sent now waits for the user's line: it fails after a minute, without having gone in.
pub fn is_held(inst: &Instance, t: &str) {
    let call = waiting(inst, &["terminal", "send", t, "MSG"], HELD);
    let rows = ok(inst, &["terminal", "list"]);
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t).unwrap();
    assert_eq!(row["held"], json!(["a command"]), "the app names who waits: {row}");
    advance(inst, 60_000);
    let out = call.join().unwrap();
    assert_eq!(out["error"]["code"], "busy", "{out}");
    assert!(!screen(inst, t).contains("MSG"), "{}", screen(inst, t));
}

/// The user's key, taken by the core when this returns: a command on another connection comes after it.
pub fn press(app: &mut TestApp, stream: u32, bytes: &[u8]) {
    app.input(stream, bytes);
    app.ok("usage.show", json!({}));
}

pub fn foreground(inst: &Instance, t: &str) -> String {
    let rows = ok(inst, &["terminal", "list"]);
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t);
    row.and_then(|r| r["foreground"].as_str())
        .unwrap_or_default()
        .to_owned()
}
