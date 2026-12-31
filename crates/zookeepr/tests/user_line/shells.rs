//! A wait at a shell that is still starting, a line emptied with Ctrl+W or filled by completion, a right prompt, a
//! restart of the core, and `--for` after an earlier run printed the same.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_testkit::{PATIENCE, wait_for};

use crate::rig::*;
use crate::unix::*;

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
        goes_in(&inst, &["terminal", "send", &t, "printf 'zk-%s\\n' 42"]);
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
        goes_in(&inst, &["terminal", "send", &t, "printf 'one-%s\\n' 2"]);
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
        goes_in(&inst, &["terminal", "send", &t, "printf 'two-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // Right, End, Ctrl+E, Ctrl+F and Down add nothing to an empty line.
        press(&mut app, stream, b"\x1b[C\x1b[F\x05\x06\x1b[B");
        goes_in(&inst, &["terminal", "send", &t, "printf 'three-%s\\n' 2"]);
        at_prompt(&inst, &t);
        // And a line with his text holds, resized or not.
        app.input(stream, b"half");
        shows(&inst, &t, "half");
        app.resize(stream, 4, 100, 30);
        is_held(&inst, &t);
    }
}

/// Whether the program of [`blocked`] runs in terminal `t`.
fn runs(inst: &Rig, t: &str) -> bool {
    let rows = ok(inst, &["terminal", "list"]);
    let mut rows = rows.as_array().unwrap().iter();
    rows.any(|row| row["id"] == t && row["foreground"] == "zk-test-block")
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
            let start = Instant::now();
            while !runs(&inst, &t) {
                assert!(
                    start.elapsed() < PATIENCE,
                    "{shell:?} {seq} runs nothing: {}",
                    screen(&inst, &t)
                );
                thread::sleep(Duration::from_millis(10));
            }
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

/// The same command entered twice: the second wait is for its own output, not the first one's still on screen, whatever
/// the prompt shows at the right of what was typed.
#[test]
fn wait_for_a_text_looks_below_the_line_that_was_just_entered() {
    for (name, rc) in [
        ("bash", "PS1='$ '"),
        ("zsh", "PS1='$ '"),
        ("zsh", "PS1='$ '; RPROMPT='%*'"),
        ("zsh", r"PS1=$'%~\n$ '; RPROMPT='on main'; preexec() { sleep 0.1; }"),
        (
            "fish",
            "function fish_prompt; echo -n '$ '; end; function fish_right_prompt; date +%T; end",
        ),
    ] {
        let Some(shell) = shells().into_iter().find(|path| path.ends_with(name)) else {
            continue;
        };
        let inst = instance_with(&shell, rc);
        let t = new_terminal(&inst);
        at_prompt(&inst, &t);
        // Wide enough for the command and what stands at the right.
        let (mut app, stream) = user(&inst, &t);
        app.resize(stream, 1, 250, 30);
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
        let call = waiting(
            &inst,
            &["terminal", "wait", &t, "--for", "FIN2", "--timeout", "5"],
            WATCHING,
        );
        wait_for("the second one running", PATIENCE, || {
            (foreground(&inst, &t) == "zk-test-block").then_some(())
        });
        advance(&inst, 5_000);
        let out = call.join().unwrap();
        assert_eq!(
            out["result"]["timed_out"], true,
            "{shell:?}, {rc}: the first run's output is from before: {out}"
        );
        release(&pipe);
        ok(&inst, &["terminal", "wait", &t, "--for", "FIN2"]);
    }
}

/// The last key was a bare Esc, for which a shell takes the start of the message too. He says that his line is empty: the
/// message goes in whole, in the shells' vi modes too, where Esc leaves the insert mode.
#[test]
fn a_message_let_in_behind_a_bare_esc_goes_in_whole() {
    for shell in shells() {
        let vi = match shell.file_name().and_then(|name| name.to_str()) {
            Some("bash") => "set -o vi",
            Some("zsh") => "bindkey -v",
            _ => "fish_vi_key_bindings",
        };
        for rc in ["", vi] {
            let inst = instance_with(&shell, rc);
            let t = new_terminal(&inst);
            at_prompt(&inst, &t);
            let (mut app, stream) = user(&inst, &t);
            press(&mut app, stream, b"\x1b");
            leave_alone(&inst);
            let message = "printf 'one-%s\\n' 1\nprintf 'two-%s\\n' 2";
            let call = waiting(&inst, &["terminal", "send", &t, message], HELD);
            let before = screen(&inst, &t);
            app.ok("terminal.line_empty", json!({"id": t}));
            // The key comes after half a second of real time, which the test's clock does not know. Fish shows nothing of it.
            if !shell.ends_with("fish") {
                wait_for("the end of the key", PATIENCE, || {
                    (screen(&inst, &t) != before).then_some(())
                });
            }
            // The shell's answer to the key takes real time, and the message waits for a minute of the test's clock. On a
            // slow machine bash's vi mode may still wait for the rest of the Esc and swallow what ends it: he clicks again.
            for round in 0..25 {
                if call.is_finished() {
                    break;
                }
                leave_alone(&inst);
                std::thread::sleep(std::time::Duration::from_millis(100));
                if round % 5 == 4 {
                    app.ok("terminal.line_empty", json!({"id": t}));
                }
            }
            let out = call.join().unwrap();
            assert_eq!(out["ok"], true, "{shell:?} {rc}: {out}");
            wait_for("both lines", PATIENCE, || {
                let screen = screen(&inst, &t);
                (screen.contains("one-1") && screen.contains("two-2")).then_some(())
            });
            let screen = screen(&inst, &t);
            let refused = ["not found", "bad pattern", "(arg:"]
                .iter()
                .any(|of| screen.contains(of));
            assert!(!refused, "{shell:?} {rc}: {screen}");
        }
    }
}

/// Where no mark says that a shell is at an empty input nobody knows what would end the Esc: the message stays, and he is
/// told what to do.
#[test]
fn a_message_behind_an_esc_in_another_program_is_not_let_in() {
    let (inst, t) = shell_at_prompt(&shells()[0]);
    let (command, _pipe) = blocked(&inst, "quiet", "true");
    ok(&inst, &["terminal", "send", &t, &command]);
    wait_for("the command running", PATIENCE, || {
        (foreground(&inst, &t) == "zk-test-block").then_some(())
    });
    let (mut app, stream) = user(&inst, &t);
    press(&mut app, stream, b"\x1b");
    let refused = format!("{:?}", app.call("terminal.line_empty", json!({"id": t})));
    assert!(refused.contains("press Ctrl+C there first"), "{refused}");
    is_held(&inst, &t);
}
