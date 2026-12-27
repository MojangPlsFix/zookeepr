//! The user's unfinished line and `terminal wait` (AC-CLI-56, AC-CLI-57), in every shell with shell integration that
//! is installed: a wait at a shell that is still starting, a line emptied with Ctrl+W or filled by completion, a right
//! prompt, a restart of the core, and `--for` after an earlier run printed the same.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const HELD: &str = "message held for the user's line";
const WATCHING: &str = "terminal wait watching";

/// The shells to run: bash and zsh must be there, fish where it is installed.
fn shells() -> Vec<PathBuf> {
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
    let posix = format!("[ -p {gate} ] && cat {gate} >/dev/null\nPS1='$ '\n");
    fs::write(home.join(".bashrc"), &posix).unwrap();
    fs::write(home.join(".zshrc"), format!("{posix}RPROMPT='[right]'\n")).unwrap();
    fs::write(
        config.join("fish/config.fish"),
        format!("test -p {gate}; and cat {gate} >/dev/null\nfunction fish_prompt; echo '$ '; end\nfunction fish_right_prompt; echo '[right]'; end\n"),
    )
    .unwrap();
}

/// A core whose terminals run `shell`, on the virtual clock, with a project.
fn instance(shell: &Path) -> Instance {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let config = std::env::temp_dir().join(format!("zk-user-line-{}-{n}", std::process::id()));
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .bootstrap_env("XDG_CONFIG_HOME", config.to_str().unwrap())
        .bootstrap_env("XDG_DATA_HOME", config.to_str().unwrap())
        .build();
    startup(&inst, &config);
    inst.start_daemon_direct();
    inst.project();
    // The passwd shell is the default: each shell is named, so that each really runs.
    TestApp::connect(&inst).ok("core.settings", json!({"shell": shell}));
    inst
}

fn new_terminal(inst: &Instance) -> String {
    ok(inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned()
}

fn shell_at_prompt(shell: &Path) -> (Instance, String) {
    let inst = instance(shell);
    let t = new_terminal(&inst);
    at_prompt(&inst, &t);
    (inst, t)
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Whether a wait on `t` ends at once because the shell is at its prompt.
fn idle(inst: &Instance, t: &str) -> bool {
    ok(inst, &["terminal", "wait", t, "--timeout", "0"])["reason"] == "idle"
}

fn at_prompt(inst: &Instance, t: &str) {
    wait_for("the prompt", PATIENCE, || idle(inst, t).then_some(()));
}

fn screen(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "read", t])["text"].as_str().unwrap().to_owned()
}

fn shows(inst: &Instance, t: &str, text: &str) {
    wait_for(text, PATIENCE, || screen(inst, t).contains(text).then_some(()));
}

fn fifo(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
}

/// Lets whoever reads the pipe at `path` go on: opens its write end and closes it.
fn release(path: &Path) {
    drop(OpenOptions::new().write(true).open(path).unwrap());
}

/// A command that runs until [`release`] of the returned pipe, then does `then`.
fn blocked(inst: &Instance, name: &str, then: &str) -> (String, PathBuf) {
    let pipe = inst.path(&format!("test/{name}.fifo"));
    fifo(&pipe);
    let block = inst.helper("zk-test-block");
    (format!("{} {}; {then}", block.display(), pipe.display()), pipe)
}

/// The app's stream to `t`: what is typed on it is the user's.
fn user(inst: &Instance, t: &str) -> (TestApp, u32) {
    let mut app = TestApp::connect(inst);
    let stream = app.attach(t, 100, 30, true);
    app.until_painted(stream);
    (app, stream)
}

/// Runs `args` on a thread and returns once the core logged `line` once more.
fn waiting(inst: &Instance, args: &[&str], line: &str) -> thread::JoinHandle<Value> {
    let before = inst.core_log().matches(line).count();
    let cli = inst.cli().args(args.iter().copied());
    let call = thread::spawn(move || cli.run().envelope.unwrap());
    wait_for(line, PATIENCE, || {
        (inst.core_log().matches(line).count() > before).then_some(())
    });
    call
}

fn advance(inst: &Instance, ms: u64) {
    let mut conn = RawConn::connect(inst.socket()).unwrap();
    let reply = conn.call("test.clock", json!({"advance_ms": ms})).unwrap();
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
}

/// A message sent now waits for the user's line: it fails after a minute, without having gone in.
fn is_held(inst: &Instance, t: &str) {
    let call = waiting(inst, &["terminal", "send", t, "MSG"], HELD);
    let rows = ok(inst, &["terminal", "list"]);
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t).unwrap();
    assert_eq!(row["held"], json!(["a command"]), "the app names who waits: {row}");
    advance(inst, 60_000);
    let out = call.join().unwrap();
    assert_eq!(out["error"]["code"], "busy", "{out}");
    assert!(!screen(inst, t).contains("MSG"), "{}", screen(inst, t));
}

/// A command entered before the shell's first prompt has not run when that prompt is drawn, and a wait that began
/// while the shell started, with nothing entered, is over with the prompt.
#[test]
fn a_wait_at_a_starting_shell_ends_with_what_happens() {
    for shell in shells() {
        let inst = instance(&shell);
        let gate = inst.path("home/gate");
        fifo(&gate);

        let t = new_terminal(&inst);
        let call = waiting(&inst, &["terminal", "wait", &t, "--timeout", "30"], WATCHING);
        release(&gate);
        let out = call.join().unwrap();
        assert_eq!(out["result"]["reason"], "idle", "{shell:?}: {out}");

        let t = new_terminal(&inst);
        let (command, pipe) = blocked(&inst, "typed-ahead", "echo done");
        ok(&inst, &["terminal", "send", &t, &command]);
        let call = waiting(&inst, &["terminal", "wait", &t, "--timeout", "5"], WATCHING);
        release(&gate);
        wait_for("the command running", PATIENCE, || {
            let rows = ok(&inst, &["terminal", "list"]);
            let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t.as_str())?.clone();
            (row["foreground"] == "zk-test-block").then_some(())
        });
        advance(&inst, 5_000);
        let out = call.join().unwrap();
        assert_eq!(out["result"]["timed_out"], true, "{shell:?}: it has not run yet: {out}");
        let call = waiting(&inst, &["terminal", "wait", &t], WATCHING);
        release(&pipe);
        let out = call.join().unwrap();
        assert_eq!(
            (&out["result"]["reason"], &out["result"]["exit_code"]),
            (&json!("command"), &json!(0)),
            "{shell:?}: {out}"
        );
    }
}

/// `terminal wait` after a send: the command's end with its exit code.
#[test]
fn wait_for_a_shells_command() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        let command = if shell.ends_with("fish") {
            blocked(&inst, "exit", "sh -c 'exit 3'")
        } else {
            blocked(&inst, "exit", "(exit 3)")
        };
        ok(&inst, &["terminal", "send", &t, &command.0]);
        let call = waiting(&inst, &["terminal", "wait", &t], WATCHING);
        release(&command.1);
        let out = call.join().unwrap();
        assert_eq!(
            (&out["result"]["reason"], &out["result"]["exit_code"]),
            (&json!("command"), &json!(3)),
            "{shell:?}: {out}"
        );
    }
}

/// Ctrl+W leaves a count of typed keys behind, the shell's prompt (its right one too) shows that nothing is there.
#[test]
fn a_line_emptied_with_ctrl_w_holds_nothing_back() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        let (mut app, stream) = user(&inst, &t);
        app.input(stream, b"abc");
        shows(&inst, &t, "abc");
        app.input(stream, b"\x17");
        wait_for("the word gone", PATIENCE, || {
            (!screen(&inst, &t).contains("abc")).then_some(())
        });
        ok(&inst, &["terminal", "send", &t, "echo zk-$((40+2))"]);
    }
}

/// What Tab completed is in the line though nobody typed it: backspacing over the typed part does not empty it.
#[test]
fn a_completed_line_holds_a_message_back() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        fs::write(inst.path("project/zzuniquefile.txt"), "").unwrap();
        let (mut app, stream) = user(&inst, &t);
        app.input(stream, b"cat zzu");
        shows(&inst, &t, "cat zzu");
        app.input(stream, b"\t");
        shows(&inst, &t, "zzuniquefile.txt");
        for _ in 0.."cat zzu".len() {
            app.input(stream, b"\x7f");
        }
        is_held(&inst, &t);
    }
}

/// The next core takes the prompt from the screen it rebuilds, and the line the user had half typed from the last
/// one: a message is not glued to it.
#[test]
fn a_restart_keeps_the_prompt_and_the_half_typed_line() {
    for shell in shells() {
        let (inst, idle_one) = shell_at_prompt(&shell);
        let typed = new_terminal(&inst);
        at_prompt(&inst, &typed);
        let (mut app, stream) = user(&inst, &typed);
        app.input(stream, b"echo half");
        shows(&inst, &typed, "echo half");
        drop(app);
        ok(&inst, &["core", "restart"]);

        assert!(idle(&inst, &idle_one), "{shell:?}: an idle tab answers at once");
        is_held(&inst, &typed);
    }
}

/// The same command entered twice: the second wait is for its own output, not the first one's still on screen.
#[test]
fn wait_for_a_text_looks_below_the_line_that_was_just_entered() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        let pipe = inst.path("test/again.fifo");
        fifo(&pipe);
        let block = inst.helper("zk-test-block");
        // The text waited for is not in the command itself.
        let command = format!("{} {}; printf 'FIN%s\\n' 2", block.display(), pipe.display());
        ok(&inst, &["terminal", "send", &t, &command]);
        release(&pipe);
        ok(&inst, &["terminal", "wait", &t, "--for", "FIN2"]);
        at_prompt(&inst, &t);

        ok(&inst, &["terminal", "send", &t, &command]);
        shows(&inst, &t, "' 2");
        let call = waiting(
            &inst,
            &["terminal", "wait", &t, "--for", "FIN2", "--timeout", "5"],
            WATCHING,
        );
        advance(&inst, 5_000);
        let out = call.join().unwrap();
        assert_eq!(
            out["result"]["timed_out"], true,
            "{shell:?}: the first run's output is from before: {out}"
        );
        release(&pipe);
    }
}
