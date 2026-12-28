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
use zookeepr_testkit::{Instance, InstanceBuilder, PATIENCE, TestApp, wait_for};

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
    build(shell, Instance::builder().virtual_clock(), None)
}

/// As [`instance`] on the real clock, with `rc` as the shell's prompt setup.
fn real_instance(shell: &Path, rc: &str) -> Rig {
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
        press(&mut app, stream, b"\x7f\x7f\x7f");
        app.resize(stream, 2, 110, 30);
        ok(&inst, &["terminal", "send", &t, "printf 'one-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // Thrown away.
        app.input(stream, b"xyz");
        shows(&inst, &t, "xyz");
        app.input(stream, b"\x03");
        // The shell has taken it: what is sent before that, its tty may throw away with the line.
        wait_for("the line thrown away", PATIENCE, || {
            (!screen(&inst, &t).lines().last()?.contains("xyz")).then_some(())
        });
        app.resize(stream, 3, 80, 25);
        ok(&inst, &["terminal", "send", &t, "printf 'two-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // Right, End, Ctrl+E, Ctrl+F and Down add nothing to an empty line.
        press(&mut app, stream, b"\x1b[C\x1b[F\x05\x06\x1b[B");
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

/// The user's key, taken by the core when this returns: a command on another connection comes after it.
fn press(app: &mut TestApp, stream: u32, bytes: &[u8]) {
    app.input(stream, bytes);
    app.ok("usage.show", json!({}));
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
            press(&mut app, stream, key);
            if empty {
                ok(&inst, &["terminal", "send", &t, "go"]);
            } else {
                is_held(&inst, &t);
            }
            // With his text in it, it holds whatever he pressed; Ctrl+U empties it for the next key.
            press(&mut app, stream, b"\x15");
            press(&mut app, stream, b"hi");
            press(&mut app, stream, key);
            is_held(&inst, &t);
            press(&mut app, stream, b"\x15");
        }
    }
}

/// How a shell's prompt is set up, per shell: `name` to its startup file. The integration's own startup is first.
fn setups(shell: &str) -> Vec<(&'static str, &'static str)> {
    match shell {
        "bash" => vec![
            ("plain", "PS1='$ '"),
            ("two lines", r"PS1='\[\e[32m\]╭ proj\[\e[0m\]\n❯ '"),
            (
                "clock on the right",
                "PS1='$ '; PROMPT_COMMAND='printf \"%*s\\r\" \"$COLUMNS\" \"[r]\"'",
            ),
            ("slow", "PS1='$ '; PROMPT_COMMAND='sleep 0.09'"),
            // A wrapped line is drawn anew on Enter; `PS0` runs before the integration's `C`.
            ("late start", "PS1='$ '; PS0='$(sleep 0.8)'"),
        ],
        "zsh" => vec![
            ("plain", "PS1='$ '"),
            ("two lines", r"PS1=$'%F{green}╭ proj%f\n❯ '"),
            ("right prompt", "PS1='$ '; RPROMPT='[r]'"),
            (
                "transient",
                "PS1=$'proj\\n❯ '\nzle-line-finish() { PS1='> '; zle reset-prompt; }\nzle -N zle-line-finish\nprecmd() { PS1=$'proj\\n❯ '; }",
            ),
            ("slow", "PS1='$ '; precmd() { sleep 0.09; }"),
            (
                "late start",
                "PS1='$ '\nzle-line-finish() { zle reset-prompt; sleep 0.8; }\nzle -N zle-line-finish",
            ),
        ],
        _ => vec![
            ("plain", "function fish_prompt; echo -n '$ '; end"),
            ("two lines", "function fish_prompt; echo '╭ proj'; echo -n '❯ '; end"),
            (
                "right prompt",
                "function fish_prompt; echo -n '$ '; end\nfunction fish_right_prompt; echo '[r]'; end",
            ),
            (
                "transient",
                "function fish_prompt; echo '╭ proj'; echo -n '❯ '; end\nfunction __t; commandline -f repaint; commandline -f execute; end\nbind \\r __t",
            ),
            // Drawn anew well before the command starts, as on a loaded machine.
            (
                "late start",
                "function fish_prompt; echo -n '$ '; end\nbind \\r repaint \"sleep 0.8\" execute",
            ),
            ("slow", "function fish_prompt; sleep 0.09; echo -n '$ '; end"),
        ],
    }
}

/// Random numbers that a failing run's message can repeat (`ZOOKEEPR_TEST_SEED`).
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// One shell and setup: messages and waits back to back, with long lines and resizes between; a line typed ahead and
/// one continued over several lines hold a message until thrown away.
fn table_of(shell: &Path, rounds: u64) {
    let name = shell.file_name().unwrap().to_str().unwrap();
    let seed = zookeepr_testkit::seed(&format!("user_line table {name}"));
    let mut random = Random(seed.max(1));
    for (setup, rc) in setups(name) {
        let what = format!("{name}, {setup}, ZOOKEEPR_TEST_SEED={seed}");
        let inst = real_instance(shell, rc);
        let t = new_terminal(&inst);
        let (mut app, stream) = user(&inst, &t);
        let mut seq = 0;
        let mut resize = |app: &mut TestApp, random: &mut Random| {
            seq += 1;
            let cols = 40 + u16::try_from(random.below(90)).unwrap();
            app.resize(stream, seq, cols, 30);
        };
        // Each of these rounds costs the sleep.
        let rounds = if setup == "late start" { 4 } else { rounds };
        for round in 0..rounds {
            if random.below(3) == 0 {
                resize(&mut app, &mut random);
            }
            // Long enough to wrap, for the shell that draws its prompt anew only then.
            let longer = if setup == "late start" { 90 } else { 0 };
            let pad = "a".repeat(longer + usize::try_from(random.below(130)).unwrap());
            let sleep = if random.below(2) == 0 { "sleep 0.05; " } else { "" };
            // Held until the wait watches: it begins before the command ends, however fast or loaded the machine is.
            let (held, pipe) = blocked(
                &inst,
                &format!("round-{round}"),
                &format!("printf 'r%s\\n' {round}{round}x"),
            );
            let command = format!("true {pad}; {sleep}{held}");
            ok(&inst, &["terminal", "send", &t, &command]);
            if random.below(3) == 0 {
                resize(&mut app, &mut random);
            }
            let call = waiting(&inst, &["terminal", "wait", &t, "--timeout", "10"], WATCHING);
            release(&pipe);
            let out = call.join().unwrap()["result"].clone();
            let shown = screen(&inst, &t).replace('\n', "");
            assert!(
                out["reason"] == "command" && out["exit_code"] == 0 && shown.contains(&format!("r{round}{round}x")),
                "{what}, round {round}: {out}\n{shown}"
            );
        }

        // Continued over several lines: it is his until he throws it away. Not where each Enter sleeps: a Ctrl+C then
        // ends the sleep and leaves the line.
        if setup != "late start" {
            app.input(stream, b"echo \"abc\r");
            app.input(stream, b"def\r");
            held_until_thrown_away(&inst, &t, &mut app, stream, "continued", &what);
        }

        // Typed ahead while a command runs: still in the line at the next prompt.
        let (command, pipe) = blocked(&inst, "ahead", "true");
        ok(&inst, &["terminal", "send", &t, &command]);
        wait_for("the command running", PATIENCE, || {
            (foreground(&inst, &t) == "zk-test-block").then_some(())
        });
        app.input(stream, b"echo half");
        release(&pipe);
        held_until_thrown_away(&inst, &t, &mut app, stream, "ahead", &what);

        // Looked around and completion on an empty line: nothing is there, and a message goes in by itself.
        app.input(stream, b"\x1b[C\x05\x1b[B\t\x7f");
        ok(&inst, &["terminal", "send", &t, "printf 'end%s\\n' 7"]);
        shows(&inst, &t, "end7");
    }
}

/// A message does not go in while the line stands, and does once Ctrl+C threw it away.
fn held_until_thrown_away(inst: &Instance, t: &str, app: &mut TestApp, stream: u32, tag: &str, what: &str) {
    let message = format!("printf 'MSG%s\\n' {tag}");
    let call = waiting(inst, &["terminal", "send", t, &message], HELD);
    assert!(
        !screen(inst, t).contains(&message),
        "{what}, {tag}: {}",
        screen(inst, t)
    );
    app.input(stream, b"\x03");
    let out = call.join().unwrap();
    assert_eq!(out["ok"], true, "{what}, {tag}: {out}");
    ok(inst, &["terminal", "wait", t, "--timeout", "10"]);
    shows(inst, t, &format!("MSG{tag}"));
}

fn foreground(inst: &Instance, t: &str) -> String {
    let rows = ok(inst, &["terminal", "list"]);
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == t);
    row.and_then(|r| r["foreground"].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn bash_messages_and_waits_hold_in_every_setup() {
    for shell in shells().iter().filter(|shell| shell.ends_with("bash")) {
        table_of(shell, 25);
    }
}

#[test]
fn zsh_messages_and_waits_hold_in_every_setup() {
    for shell in shells().iter().filter(|shell| shell.ends_with("zsh")) {
        table_of(shell, 25);
    }
}

#[test]
fn fish_messages_and_waits_hold_in_every_setup() {
    for shell in shells().iter().filter(|shell| shell.ends_with("fish")) {
        table_of(shell, 25);
    }
}
