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
struct Rig {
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
fn instance(shell: &Path) -> Rig {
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
    Rig {
        inst,
        _config: Scratch(config),
    }
}

fn new_terminal(inst: &Instance) -> String {
    ok(inst, &["terminal", "new"])["id"].as_str().unwrap().to_owned()
}

fn shell_at_prompt(shell: &Path) -> (Rig, String) {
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

/// Lets the terminal be left alone long enough for an empty input on its screen to be believed.
fn leave_alone(inst: &Instance) {
    advance(inst, 2_000);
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
        leave_alone(&inst);
        ok(&inst, &["terminal", "send", &t, "printf 'zk-%s\\n' 42"]);
    }
}

/// A two-line prompt is drawn again when the terminal's size changes, bash's without its marks: what is then on the
/// screen is no line of the user's. Looking around in an empty line types nothing.
#[test]
fn an_empty_line_holds_nothing_after_a_resize() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        let (mut app, stream) = user(&inst, &t);
        app.resize(stream, 1, 90, 25);
        app.input(stream, b"abc");
        shows(&inst, &t, "abc");
        // Typed and erased.
        app.input(stream, b"\x7f\x7f\x7f");
        app.resize(stream, 2, 110, 30);
        ok(&inst, &["terminal", "send", &t, "printf 'one-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // Thrown away.
        app.input(stream, b"xyz");
        shows(&inst, &t, "xyz");
        app.input(stream, b"\x03");
        app.resize(stream, 3, 80, 25);
        ok(&inst, &["terminal", "send", &t, "printf 'two-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // Right, End, Ctrl+E, Ctrl+F and Down add nothing to an empty line.
        app.input(stream, b"\x1b[C\x1b[F\x05\x06\x1b[B");
        ok(&inst, &["terminal", "send", &t, "printf 'three-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // And a line with his text holds, resized or not.
        app.input(stream, b"half");
        shows(&inst, &t, "half");
        app.resize(stream, 4, 100, 30);
        is_held(&inst, &t);
    }
}

/// A shell that draws its prompt anew between the Enter and the command's start: the command has not ended.
#[test]
fn a_resize_right_after_enter_ends_no_wait() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        let (mut app, stream) = user(&inst, &t);
        for (seq, cols) in (1..).zip([90, 120, 70, 100]) {
            let (command, pipe) = blocked(&inst, &format!("resized-{seq}"), "echo done");
            ok(&inst, &["terminal", "send", &t, &command]);
            app.resize(stream, seq, cols, 30);
            let call = waiting(&inst, &["terminal", "wait", &t, "--timeout", "5"], WATCHING);
            wait_for("the command running", PATIENCE, || {
                let rows = ok(&inst, &["terminal", "list"]);
                let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t.as_str())?.clone();
                (row["foreground"] == "zk-test-block").then_some(())
            });
            advance(&inst, 5_000);
            let out = call.join().unwrap();
            assert_eq!(out["result"]["timed_out"], true, "{shell:?} {seq}: it runs: {out}");
            release(&pipe);
            at_prompt(&inst, &t);
        }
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

/// Keys in an agent's composer: what only looks around leaves an empty one empty, so a message goes in; what can put
/// text there, and any text of his, holds it back.
#[test]
fn keys_in_an_agents_empty_composer_hold_a_message_only_where_they_put_text_there() {
    // Ctrl+O, Right, Alt+P, Page Up, Tab; whether each leaves the composer empty.
    let keys: [&[u8]; 5] = [b"\x0f", b"\x1b[C", b"\x1bp", b"\x1b[5~", b"\t"];
    let agents = [
        ("claude", [true, false, true, true, false]),
        ("codex", [true; 5]),
        ("omp", [true, true, true, true, false]),
    ];
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
        .fake_harnesses(&["claude", "codex", "omp"])
        .build();
    // The agent stays whatever is typed to it.
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "print up\nwait ctl\n");
    inst.start_daemon_direct();
    let cwd = inst.project().display().to_string();
    for (agent, empty) in agents {
        let t = ok(&inst, &["agent", "spawn", agent, "--cwd", &cwd])["terminal"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (mut app, stream) = user(&inst, &t);
        for (key, empty) in keys.into_iter().zip(empty) {
            app.input(stream, key);
            if empty {
                ok(&inst, &["terminal", "send", &t, "go"]);
            } else {
                is_held(&inst, &t);
            }
            // With his text in it, it holds whatever he pressed; Ctrl+U empties it for the next key.
            app.input(stream, b"\x15");
            app.input(stream, b"hi");
            app.input(stream, key);
            is_held(&inst, &t);
            app.input(stream, b"\x15");
        }
    }
}
