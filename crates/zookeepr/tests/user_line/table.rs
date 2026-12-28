//! Messages and waits back to back in every shell and prompt setup, with long lines and resizes between.

use std::path::Path;
use std::process::Command;

use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

use crate::rig::*;
use crate::unix::*;

/// One test per shell and prompt setup, that is what stands in the shell's startup file: a setup that hangs or fails is
/// named by its test. The integration's own startup is first.
macro_rules! setups {
    ($($test:ident: $shell:literal, $rc:expr;)*) => {
        $(#[test]
        fn $test() {
            table_of($shell, stringify!($test), $rc);
        })*
    };
}

setups! {
    bash_plain: "bash", "PS1='$ '";
    bash_with_two_lines: "bash", r"PS1='\[\e[32m\]╭ proj\[\e[0m\]\n❯ '";
    bash_with_a_clock_on_the_right: "bash", "PS1='$ '; PROMPT_COMMAND='printf \"%*s\\r\" \"$COLUMNS\" \"[r]\"'";
    bash_slow: "bash", "PS1='$ '; PROMPT_COMMAND='sleep 0.09'";
    // A wrapped line is drawn anew on Enter; `PS0` runs before the integration's `C`.
    bash_that_starts_late: "bash", "PS1='$ '; PS0='$(sleep 0.8)'";
    zsh_plain: "zsh", "PS1='$ '";
    zsh_with_two_lines: "zsh", r"PS1=$'%F{green}╭ proj%f\n❯ '";
    zsh_with_a_right_prompt: "zsh", "PS1='$ '; RPROMPT='[r]'";
    zsh_with_a_transient_prompt: "zsh",
        "PS1=$'proj\\n❯ '\nzle-line-finish() { PS1='> '; zle reset-prompt; }\nzle -N zle-line-finish\nprecmd() { PS1=$'proj\\n❯ '; }";
    zsh_slow: "zsh", "PS1='$ '; precmd() { sleep 0.09; }";
    zsh_that_starts_late: "zsh",
        "PS1='$ '\nzle-line-finish() { zle reset-prompt; sleep 0.8; }\nzle -N zle-line-finish";
    fish_plain: "fish", "function fish_prompt; echo -n '$ '; end";
    fish_with_two_lines: "fish", "function fish_prompt; echo '╭ proj'; echo -n '❯ '; end";
    fish_with_a_right_prompt: "fish",
        "function fish_prompt; echo -n '$ '; end\nfunction fish_right_prompt; echo '[r]'; end";
    fish_with_a_transient_prompt: "fish",
        "function fish_prompt; echo '╭ proj'; echo -n '❯ '; end\nfunction __t; commandline -f repaint; commandline -f execute; end\nbind \\r __t";
    fish_slow: "fish", "function fish_prompt; sleep 0.09; echo -n '$ '; end";
    // Drawn anew well before the command starts, as on a loaded machine; before 3.4 a binding cannot hold both.
    fish_that_starts_late: "fish",
        "function fish_prompt; echo -n '$ '; end\nstring match -qr '^3\\.[0-3]\\.' $version; or bind \\r repaint \"sleep 0.8\" execute";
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
fn table_of(name: &str, setup: &str, rc: &str) {
    let Some(shell) = shells().into_iter().find(|path| path.ends_with(name)) else {
        return zookeepr_testkit::skip_without("fish", "only it may be missing");
    };
    let seed = zookeepr_testkit::seed(&format!("user_line {setup}"));
    let mut random = Random(seed.max(1));
    let what = format!("{setup}, ZOOKEEPR_TEST_SEED={seed}");
    let late = setup.ends_with("_late");
    let inst = real_instance(&shell, rc);
    let t = new_terminal(&inst);
    let (mut app, stream) = user(&inst, &t);
    at_prompt(&inst, &t);
    let mut seq = 0;
    // Below 3.4 a new size in the middle of a paste makes fish type the paste's marks as text.
    let resizes = !(name == "fish" && old_fish(&shell));
    let mut resize = |app: &mut TestApp, random: &mut Random| {
        if !resizes {
            return;
        }
        seq += 1;
        let cols = 40 + u16::try_from(random.below(90)).unwrap();
        app.resize(stream, seq, cols, 30);
    };
    // Each of these rounds costs the sleep.
    let rounds = if late { 3 } else { 10 };
    for round in 0..rounds {
        eprintln!("{what}: round {round}");
        if random.below(3) == 0 {
            resize(&mut app, &mut random);
        }
        // Long enough to wrap, for the shell that draws its prompt anew only then.
        let longer = if late { 90 } else { 0 };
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
        release_command(&inst, &t, &pipe);
        let out = call.join().unwrap()["result"].clone();
        let shown = screen(&inst, &t).replace('\n', "");
        assert!(
            out["reason"] == "command" && out["exit_code"] == 0 && shown.contains(&format!("r{round}{round}x")),
            "{what}, round {round}: {out}\n{shown}"
        );
    }

    // Continued over several lines: it is his until he throws it away. Not where each Enter sleeps: a Ctrl+C then
    // ends the sleep and leaves the line.
    if !late {
        // A Ctrl+C while the shell still draws its prompt ends that, not the line.
        at_prompt(&inst, &t);
        app.input(stream, b"echo \"abc\r");
        press(&mut app, stream, b"def\r");
        held_until_thrown_away(&inst, &t, &mut app, stream, "continued", &what);
    }

    // Typed ahead while a command runs: still in the line at the next prompt.
    let (command, pipe) = blocked(&inst, "ahead", "true");
    ok(&inst, &["terminal", "send", &t, &command]);
    wait_for("the command running", PATIENCE, || {
        (foreground(&inst, &t) == "zk-test-block").then_some(())
    });
    press(&mut app, stream, b"echo half");
    release(&pipe);
    at_prompt(&inst, &t);
    held_until_thrown_away(&inst, &t, &mut app, stream, "ahead", &what);

    // Looked around and completion on an empty line: nothing is there, and a message goes in by itself.
    app.input(stream, b"\x1b[C\x05\x1b[B\t\x7f");
    ok(&inst, &["terminal", "send", &t, "printf 'end%s\\n' 7"]);
    shows(&inst, &t, "end7");
}

/// Whether `shell` is a fish before 3.4, as Ubuntu 22.04 has it.
fn old_fish(shell: &Path) -> bool {
    let version = Command::new(shell).arg("--version").output().unwrap().stdout;
    let version = String::from_utf8(version).unwrap();
    let number = version.trim().rsplit(' ').next().unwrap();
    ["3.0", "3.1", "3.2", "3.3"].iter().any(|old| number.starts_with(old))
}

/// A message does not go in while the line stands, and does once Ctrl+C threw it away.
fn held_until_thrown_away(inst: &Instance, t: &str, app: &mut TestApp, stream: u32, tag: &str, what: &str) {
    eprintln!("{what}: {tag}");
    let message = format!("printf 'MSG%s\\n' {tag}");
    let call = waiting(inst, &["terminal", "send", t, &message], HELD);
    assert!(
        !screen(inst, t).contains(&message),
        "{what}, {tag}: {}",
        screen(inst, t)
    );
    app.input(stream, b"\x03");
    let out = call.join();
    let out = out.unwrap_or_else(|_| panic!("{what}, {tag}: not in after Ctrl+C:\n{}", screen(inst, t)));
    assert_eq!(out["ok"], true, "{what}, {tag}: {out}");
    ok(inst, &["terminal", "wait", t, "--timeout", "10"]);
    shows(inst, t, &format!("MSG{tag}"));
}
