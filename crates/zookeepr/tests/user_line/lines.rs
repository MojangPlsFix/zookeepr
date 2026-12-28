//! Keys that do not do to a shell's line what they usually do, and programs whose prompt nobody marked: a message waits
//! while something of the user's may be there, and goes in once the screen shows that nothing is.

use std::fs;

use zookeepr_testkit::{PATIENCE, wait_for};

use crate::rig::*;
use crate::unix::*;

/// What the user typed and saw, and whether his text was still there.
struct Case {
    name: &'static str,
    shell: &'static str,
    /// The shell's startup file.
    rc: &'static str,
    /// Keys, and what the screen shows once they were taken.
    steps: &'static [(&'static str, &'static str)],
    held: bool,
}

/// A picker as fzf draws one: below the line, until Enter picks or Ctrl+C leaves it, and the line stands again.
const PICKER: &str = r"PS1='$ '
pick() { local k; print -n '\n[picker]' >/dev/tty; read -rsk 1 k </dev/tty
  [[ $k == $'\r' ]] && LBUFFER+=picked.rs; print -n '\r\e[2K\e[A' >/dev/tty; zle reset-prompt; }
zle -N pick; bindkey '^T' pick; stty intr undef";
/// powerlevel10k draws its own prompt over the integration's.
const OWN_PROMPT: &str =
    r"own() { PS1=$'proj\n❯ '; }; first() { precmd_functions+=(own); own; }; precmd_functions+=(first)";
const MENU: &str = "PS1='$ '; autoload -Uz compinit; compinit -u -D; zstyle ':completion:*' menu select";
const PLAIN: &str = "PS1='$ '";

const CASES: &[Case] = &[
    Case {
        name: "Ctrl+U behind the cursor",
        shell: "bash",
        rc: PLAIN,
        held: true,
        steps: &[("half text", "half text"), ("\x1b[D\x1b[D\x1b[D\x1b[D\x15", "$ text")],
    },
    Case {
        name: "typed before the shell said that the command starts",
        shell: "bash",
        rc: PLAIN,
        held: true,
        steps: &[("sleep 0.3; echo on\rhalf", "$ half")],
    },
    Case {
        name: "half a line behind another one, both typed ahead",
        shell: "bash",
        rc: PLAIN,
        held: true,
        steps: &[("sleep 0.3\rsleep 0.2\rhalf", "$ half")],
    },
    Case {
        name: "the same in zsh",
        shell: "zsh",
        rc: PLAIN,
        held: true,
        steps: &[("sleep 0.3\rsleep 0.2\rhalf", "$ half")],
    },
    Case {
        name: "a picker that was left",
        shell: "zsh",
        rc: PICKER,
        held: true,
        steps: &[("half ", "$ half"), ("\x14", "[picker]"), ("\x03", "$ half")],
    },
    Case {
        name: "a picker that picked",
        shell: "zsh",
        rc: PICKER,
        held: true,
        steps: &[("\x14", "[picker]"), ("\r", "$ picked.rs")],
    },
    Case {
        name: "a picker over an empty line",
        shell: "zsh",
        rc: PICKER,
        held: false,
        steps: &[("\x14", "[picker]"), ("\x03", "$")],
    },
    Case {
        name: "Ctrl+C in a completion menu",
        shell: "zsh",
        rc: MENU,
        held: true,
        steps: &[
            ("cat zz", "$ cat zz"),
            ("\t", "$ cat zz-"),
            ("\t", "zz-two"),
            ("\t", "$ cat zz-one"),
            ("\x03", "$ cat zz-"),
        ],
    },
    Case {
        name: "text at a prompt of its own",
        shell: "zsh",
        rc: OWN_PROMPT,
        held: true,
        steps: &[("half", "❯ half"), ("\x01", "❯ half")],
    },
    Case {
        name: "a prompt of its own, emptied",
        shell: "zsh",
        rc: OWN_PROMPT,
        held: false,
        steps: &[("half", "❯ half"), ("\x15", "❯")],
    },
    Case {
        name: "text in a shell inside",
        shell: "bash",
        rc: PLAIN,
        held: true,
        steps: &[("PS1='in> ' bash --norc\r", "in>"), ("half", "in> half")],
    },
    Case {
        name: "a shell inside, emptied",
        shell: "bash",
        rc: PLAIN,
        held: false,
        steps: &[
            ("PS1='in> ' bash --norc\r", "in>"),
            ("half", "in> half"),
            ("\x15", "in>"),
        ],
    },
    Case {
        name: "another directory in a shell inside",
        shell: "bash",
        rc: PLAIN,
        held: false,
        steps: &[("PS1='\\w\\$ ' bash --norc\r", "project$"), ("cd /usr\r", "/usr$")],
    },
    Case {
        name: "the rest of a command in a shell inside",
        shell: "bash",
        rc: PLAIN,
        held: true,
        steps: &[("PS1='in$ ' bash --norc\r", "in$"), ("for i in 1\r", ">")],
    },
    Case {
        name: "a shell behind a password",
        shell: "bash",
        rc: PLAIN,
        held: false,
        steps: &[
            ("read -rsp 'Password: '; PS1='srv$ ' bash --norc\r", "Password:"),
            ("half\r", "srv$"),
        ],
    },
    Case {
        name: "a password that is not shown",
        shell: "bash",
        rc: PLAIN,
        held: true,
        steps: &[("read -rsp 'Password: '\r", "Password: "), ("half", "Password:")],
    },
    Case {
        name: "a full screen",
        shell: "bash",
        rc: PLAIN,
        held: true,
        // Split, so that the typed command does not read like the prompt it prints.
        steps: &[("printf '\\e[?1049h%s' 'tm''> '; read\r", "tm>"), ("half", "tm> half")],
    },
];

/// The prompts here with nothing behind them.
const BARE: [&str; 5] = ["$", "❯", "in>", "in$", ">"];

/// Whether `screen` shows `text`; a bare prompt has to be its last row.
fn stands(screen: &str, text: &str) -> bool {
    if BARE.contains(&text) {
        let last = screen.lines().rev().find(|row| !row.trim().is_empty());
        return last.is_some_and(|row| row.trim_end() == text);
    }
    screen.contains(text)
}

#[test]
fn a_message_waits_for_what_is_left_in_the_line() {
    for case in CASES {
        eprintln!("{}", case.name);
        let shell = shells().into_iter().find(|path| path.ends_with(case.shell)).unwrap();
        let inst = instance_with(&shell, case.rc);
        for name in ["zz-one", "zz-two"] {
            fs::write(inst.path("project").join(name), "").unwrap();
        }
        let t = new_terminal(&inst);
        let (mut app, stream) = user(&inst, &t);
        shows(&inst, &t, if case.rc == OWN_PROMPT { "❯" } else { "$" });
        for (keys, shown) in case.steps {
            app.input(stream, keys.as_bytes());
            wait_for(case.name, PATIENCE, || stands(&screen(&inst, &t), shown).then_some(()));
        }
        if case.held {
            leave_alone(&inst);
            is_held(&inst, &t);
        } else {
            let sent = goes_in(&inst, &["terminal", "send", &t, "echo 'M''SG'"]);
            assert!(sent["sent"].is_u64(), "{}: {sent}", case.name);
            shows(&inst, &t, "MSG");
        }
    }
}
