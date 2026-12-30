//! Real-PTY tests of the shell integration scripts (M1.T12; AC-SHELL-01 … 14, 16): each shell that is installed
//! runs interactively on a PTY with the integration the spawn plan builds, and the raw output is checked for
//! OSC 7 and OSC 133 and for the user's own hooks. A shell that is not installed is a capability skip
//! (`zsh`, `fish`, `pwsh`; testing/E2E.md §2.7); the Windows-only rows (cmd, Windows PowerShell, pwsh UTF-8 console)
//! need the ConPTY runner.
//!
//! Every test runs on a temp `HOME`; the scripts go to a temp core dir. A step ends when the next prompt is on
//! screen (the next `133;B`), so nothing waits on the clock.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use zookeepr::env::shell_integration;
use zookeepr::term::spawn::{self, Os, Program, ShellFacts};
use zookeepr_vt::{Hooks, SemanticPrompt, Terminal};

#[path = "shell_integration/rig.rs"]
mod rig;
use rig::*;

/// The marks of one shell through the whole cycle (AC-SHELL-01 … 04).
fn osc7_133(shell: Shell) {
    let Some((mut rig, _)) = start(shell, |_| {}) else {
        return shell.missing();
    };
    let first = marks(&rig.first_prompt());
    assert_in_order(&first, &["A", "B"]);
    assert_eq!(
        first.iter().rev().find(|t| t.starts_with("cwd:")),
        Some(&format!("cwd:{}", rig.temp.home().display()))
    );

    let tokens = marks(&rig.run(&shell.cd(Path::new("/tmp"))));
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);
    assert_eq!(
        tokens.iter().rev().find(|t| t.starts_with("cwd:")).map(String::as_str),
        Some("cwd:/tmp"),
        "{tokens:?}"
    );

    let tokens = marks(&rig.run(shell.ok()));
    assert_eq!(
        tokens.iter().filter(|t| t.starts_with('D')).collect::<Vec<_>>(),
        ["D0"],
        "{tokens:?}"
    );
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);

    let tokens = marks(&rig.run(shell.fail()));
    assert_in_order(&tokens, &["C", shell.fail_code(), "A", "B"]);
    assert_eq!(rig.exit().code, Some(0));
}

/// AC-SHELL-01.
#[test]
fn bash_osc7_133() {
    let temp_for_argv = Temp::new();
    let path = Shell::Bash.path().expect("bash is required");
    let mut env = Vec::new();
    let argv = spawn::launch_integrated(
        Program::Shell,
        &ShellFacts {
            os: Os::Unix,
            configured: Some(&path),
            passwd_shell: None,
        },
        &RealFs,
        Some(&temp_for_argv.shell_dir()),
        &mut env,
    )
    .unwrap()
    .argv;
    let rcfile = temp_for_argv.shell_dir().join("zookeepr.bash");
    assert!(
        argv.windows(2)
            .any(|pair| pair[0] == "--rcfile" && pair[1] == rcfile.as_os_str()),
        "{argv:?}"
    );
    osc7_133(Shell::Bash);
}

/// AC-SHELL-02.
#[test]
fn zsh_osc7_133() {
    let Some((rig, _)) = start(Shell::Zsh, |temp| temp.write_home("zdot/.zshrc", "")) else {
        return Shell::Zsh.missing();
    };
    let shell_dir = rig.temp.shell_dir();
    assert_eq!(rig.env_var("ZDOTDIR").as_deref(), shell_dir.join("zsh").to_str());
    assert_eq!(
        rig.env_var("ZOOKEEPR_USER_ZDOTDIR").as_deref(),
        Some(""),
        "no user ZDOTDIR"
    );
    drop(rig);
    osc7_133(Shell::Zsh);
}

/// AC-SHELL-03 (when fish is installed).
#[test]
fn fish_osc7_133() {
    osc7_133(Shell::Fish);
}

/// AC-SHELL-04, pwsh on Linux (when installed).
#[test]
fn pwsh_osc7_133() {
    osc7_133(Shell::Pwsh);
}

/// AC-SHELL-06: a cwd with non-ASCII characters and spaces arrives exactly.
#[test]
fn non_ascii_cwd_all_shells() {
    for shell in installed() {
        let (mut rig, _) = start(shell, |_| {}).unwrap();
        let dir = rig.temp.0.join("zk-ü 空 白");
        fs::create_dir_all(&dir).unwrap();
        rig.first_prompt();
        let tokens = marks(&rig.run(&shell.cd(&dir)));
        assert_eq!(
            tokens.iter().rev().find(|t| t.starts_with("cwd:")),
            Some(&format!("cwd:{}", dir.display())),
            "{shell:?}: {tokens:?}"
        );
    }
}

fn bash_has_array_prompt_command() -> bool {
    let out = std::process::Command::new(Shell::Bash.path().unwrap())
        .args(["-c", "echo ${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let mut parts = text.split_whitespace().map(|n| n.parse::<u32>().unwrap());
    (parts.next().unwrap(), parts.next().unwrap()) >= (5, 1)
}

/// AC-SHELL-07: the user's `PROMPT_COMMAND` (string or array) and `PS1` survive.
#[test]
fn bash_user_prompt_command_preserved() {
    let mut forms = vec!["PROMPT_COMMAND='echo USERHOOK'"];
    if bash_has_array_prompt_command() {
        forms.push("PROMPT_COMMAND=('echo USERHOOK')");
    }
    for form in forms {
        let (mut rig, _) = start(Shell::Bash, |temp| {
            temp.write_home(".bashrc", &format!("{form}\nPS1='USERPS1$ '\n"));
            temp.write_home(".bash_profile", "[ -f ~/.bashrc ] && . ~/.bashrc\n");
        })
        .unwrap();
        let first = rig.first_prompt();
        assert_eq!(count(&first, "USERHOOK"), 1, "{form}: {first:?}");
        for line in ["true", "false"] {
            let out = rig.run(line);
            assert_eq!(count(&out, "USERHOOK"), 1, "{form}: {out:?}");
            assert_eq!(count(&out, "USERPS1$ "), 1, "{form}: {out:?}");
            let tokens = marks(&out);
            assert_in_order(
                &tokens,
                &["C", "D0", "A", "B"].map(|t| if line == "false" && t == "D0" { "D1" } else { t }),
            );
            assert!(
                position(&out, "USERHOOK") < position(&out, "\x1b]133;A"),
                "{form}: the user's hook runs before the prompt"
            );
            assert!(position(&out, "\x1b]133;A") < position(&out, "USERPS1$ "), "{form}");
            assert!(position(&out, "USERPS1$ ") < position(&out, "\x1b]133;B"), "{form}");
        }
        // The user's hook still sees the exit status of the command before it.
        assert_eq!(rig.exit().code, Some(0));
    }
}

/// AC-SHELL-08: the user's `ZDOTDIR` and hooks.
#[test]
fn zsh_user_zdotdir_and_hooks_preserved() {
    let Some(zsh) = Shell::Zsh.path() else {
        return Shell::Zsh.missing();
    };
    let temp = Temp::new();
    let zdot = temp.home().join("zdot");
    temp.write_home("zdot/.zshenv", "echo MARK_ZSHENV\n");
    temp.write_home("zdot/.zprofile", "echo MARK_ZPROFILE\n");
    temp.write_home(
        "zdot/.zshrc",
        "echo MARK_ZSHRC\nprecmd() { print USERHOOK }\nautoload -Uz add-zsh-hook\nmy_chpwd() { print CHPWD_HOOK }\nadd-zsh-hook chpwd my_chpwd\n",
    );
    let mut options = Options::new(zsh.clone());
    let zdot_str = zdot.to_str().unwrap().to_owned();
    options.daemon_env = vec![("ZDOTDIR", zdot_str.clone())];
    let mut rig = Rig::start(temp, &options);
    assert_eq!(rig.env_var("ZOOKEEPR_USER_ZDOTDIR").as_deref(), Some(zdot_str.as_str()));
    let first = rig.first_prompt();
    for marker in ["MARK_ZSHENV", "MARK_ZPROFILE", "MARK_ZSHRC"] {
        assert_eq!(
            count(&first, marker),
            1,
            "{marker}: {:?}",
            String::from_utf8_lossy(&first)
        );
    }
    assert_eq!(count(&first, "USERHOOK"), 1);
    let out = rig.run("cd /tmp");
    assert_eq!(count(&out, "CHPWD_HOOK"), 1, "{:?}", String::from_utf8_lossy(&out));
    assert_eq!(count(&out, "USERHOOK"), 1);
    let out = rig.run_until("echo ZD=$ZDOTDIR", &format!("ZD={zdot_str}"));
    assert_eq!(count(&out, &format!("ZD={zdot_str}")), 1);
    rig.exit();

    // Without a user ZDOTDIR the variable is gone again and $HOME/.zshrc runs once.
    let temp = Temp::new();
    temp.write_home(".zshrc", "echo MARK_HOME_ZSHRC\n");
    let mut rig = Rig::start(temp, &Options::new(zsh));
    let first = rig.first_prompt();
    assert_eq!(count(&first, "MARK_HOME_ZSHRC"), 1);
    let out = rig.run_until("echo Z=${+ZDOTDIR}", "Z=0");
    assert_eq!(count(&out, "Z=0"), 1);
    rig.exit();
}

/// AC-SHELL-26: a theme's `precmd` hook that runs after ours in the first round replaces the marked PS1; the first
/// prompt still starts with A, so a resumed agent that ends before it sees its prompt return.
#[test]
fn zsh_first_prompt_marked_under_a_theme() {
    let Some((mut rig, _)) = start(Shell::Zsh, |temp| {
        temp.write_home(
            ".zshrc",
            "autoload -Uz add-zsh-hook\n__theme() { PS1='THEME> ' }\nadd-zsh-hook precmd __theme\n",
        );
    }) else {
        return Shell::Zsh.missing();
    };
    // Up to the prompt's text: an A here comes before it.
    let first = rig.step_from(0, "the themed first prompt", |bytes| {
        visible(bytes).ends_with("THEME> ")
    });
    let tokens = marks(&first);
    assert!(
        tokens.iter().any(|t| t == "A"),
        "no prompt start before the first prompt: {tokens:?}"
    );
    let tokens = marks(&rig.run("true"));
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);
    assert_eq!(rig.exit().code, Some(0));
}

/// AC-SHELL-09 (when fish is installed).
#[test]
fn fish_user_prompt_preserved() {
    let Some(fish) = Shell::Fish.path() else {
        return Shell::Fish.missing();
    };
    let temp = Temp::new();
    temp.write_home(
        ".config/fish/config.fish",
        "function fish_prompt; echo -n 'USERPROMPT> '; end\n",
    );
    let mut options = Options::new(fish);
    options.daemon_env = vec![("XDG_DATA_DIRS", "/zk-a:/zk-b".to_owned())];
    let mut rig = Rig::start(temp, &options);
    let first = rig.first_prompt();
    assert!(position(&first, "\x1b]133;A") < position(&first, "USERPROMPT> "));
    assert!(position(&first, "USERPROMPT> ") < position(&first, "\x1b]133;B"));
    let out = rig.run("cd /tmp");
    assert_eq!(
        marks(&out)
            .iter()
            .rev()
            .find(|t| t.starts_with("cwd:"))
            .map(String::as_str),
        Some("cwd:/tmp")
    );
    let dirs = format!("{}:/zk-a:/zk-b", rig.temp.shell_dir().display());
    let out = rig.run_until("echo DIRS=$XDG_DATA_DIRS", &format!("DIRS={dirs}"));
    assert!(count(&out, &format!("DIRS={dirs}")) >= 1);
}

/// AC-VT-35: a right prompt stands in the last row of the prompt and begins none, whether the prompt has one row or two: what is
/// kept of a cleared terminal is all of it.
#[test]
fn a_right_prompt_begins_no_prompt() {
    for (shell, file, configs) in [
        (
            Shell::Zsh,
            ".zshrc",
            &[
                "PROMPT='TOP> '\nRPROMPT=RIGHT\n",
                "PROMPT=$'TOP%1(j.jobs.)\\n> '\nRPROMPT=RIGHT\n",
                // As starship and oh-my-zsh themes: a command prints both.
                "setopt promptsubst\nPROMPT='$(printf \"\\nTOP\\n> \")'\nRPROMPT='$(echo RIGHT)'\n",
            ][..],
        ),
        (
            Shell::Fish,
            ".config/fish/config.fish",
            &[
                "function fish_prompt; echo -n 'TOP> '; end\nfunction fish_right_prompt; echo -n RIGHT; end\n",
                "function fish_prompt; echo TOP; echo -n '> '; end\nfunction fish_right_prompt; echo -n RIGHT; end\n",
            ][..],
        ),
    ] {
        let Some(path) = shell.path() else {
            shell.missing();
            continue;
        };
        for config in configs {
            let temp = Temp::new();
            temp.write_home(file, config);
            let mut rig = Rig::start(temp, &Options::new(path.clone()));
            rig.first_prompt();
            rig.run("true");
            let screen = |bytes: &[u8]| {
                let mut vt = Terminal::new(SIZE.cols, SIZE.rows, Hooks::new()).unwrap();
                vt.write(bytes);
                vt
            };
            rig.input.send(b"echo typed".to_vec()).unwrap();
            let bytes = rig.step_from(0, "the text at the prompt", |bytes| {
                let text = screen(bytes).read_text(1).unwrap();
                text.contains("echo typed") && text.ends_with("RIGHT")
            });
            let vt = screen(&bytes);
            let top = vt.prompt_top().unwrap().expect("the cursor stands in the prompt");
            let prompt = vt.text_from(top as usize).unwrap();
            assert!(
                prompt.trim_start().starts_with("TOP") && prompt.contains("RIGHT"),
                "{shell:?}:\n{prompt}"
            );
            assert_eq!(prompt.matches("TOP").count(), 1, "{shell:?}:\n{prompt}");
        }
    }
}

/// AC-SHELL-10: a prompt of fish sees how each part of the last pipe ended, with a right prompt too, which sees it as well; and
/// it is asked once for each time it is drawn.
#[test]
fn fish_prompts_see_the_whole_pipe() {
    let Some(path) = Shell::Fish.path() else {
        return Shell::Fish.missing();
    };
    let temp = Temp::new();
    temp.write_home(
        ".config/fish/config.fish",
        "function fish_prompt; echo -n \"L$pipestatus,$status \"; end\nfunction fish_right_prompt; echo -n \"R$pipestatus,$status\"; end\n",
    );
    let mut rig = Rig::start(temp, &Options::new(path));
    rig.first_prompt();
    let out = rig.run_until("false | true | false", "R1 0 1,1");
    assert_eq!(count(&out, "L1 0 1,1"), 1, "{:?}", String::from_utf8_lossy(&out));
}

/// The prompt of zsh runs as often as without zookeepr: it may ask git about a large repository.
#[test]
fn zsh_runs_the_users_prompt_once() {
    let Some(path) = Shell::Zsh.path() else {
        return Shell::Zsh.missing();
    };
    let temp = Temp::new();
    temp.write_home(
        ".zshrc",
        "setopt promptsubst\nPROMPT='$(echo ran >> ~/ran; echo TOP; echo \"> \")'\nRPROMPT='$(echo RIGHT)'\n",
    );
    let ran = temp.home().join("ran");
    let mut rig = Rig::start(temp, &Options::new(path));
    rig.first_prompt();
    rig.run("true");
    let times = || fs::read_to_string(&ran).unwrap().lines().count();
    assert_eq!(times(), 2);
}

/// AC-NOTIF-23: zsh says what was typed, as it was, whatever the prompt around it is.
#[test]
fn zsh_says_the_command_it_runs() {
    let Some(path) = Shell::Zsh.path() else {
        return Shell::Zsh.missing();
    };
    let temp = Temp::new();
    // Before 5.3 its `printf` has no `-v`, and prints that.
    let old = "printf() { if [[ $1 == -v ]]; then print -rn -- -v; else builtin printf \"$@\"; fi }\n";
    temp.write_home(".zshrc", old);
    let mut rig = Rig::start(temp, &Options::new(path));
    rig.first_prompt();
    for typed in ["KEY='a b' true; true %41", "true käse 日本"] {
        let out = String::from_utf8_lossy(&rig.run(typed)).into_owned();
        let (_, said) = out.split_once("\x1b]133;C;cmdline_url=").expect("the command");
        assert_eq!(percent_decode(said.split_once('\x07').unwrap().0), typed);
    }
}

/// AC-NOTIF-23: a mark with a very long command does not come in at all (libghostty takes 2048 bytes), whatever the letters
/// take in it: the terminal hears that one began, and how.
#[test]
fn a_long_command_is_heard_to_begin() {
    for shell in [Shell::Zsh, Shell::Fish] {
        let Some(path) = shell.path() else {
            shell.missing();
            continue;
        };
        let mut rig = Rig::start(Temp::new(), &Options::new(path));
        rig.first_prompt();
        for typed in [
            format!("true {}", "\u{1d11e}".repeat(600)),
            format!("true {}", "日".repeat(230)),
        ] {
            let heard = Arc::new(Mutex::new(Vec::new()));
            let hears = Arc::clone(&heard);
            let hooks = Hooks::new().on_semantic_prompt(move |mark| {
                if let SemanticPrompt::OutputStart { command } = mark {
                    hears.lock().unwrap().push(command.into_owned());
                }
            });
            Terminal::new(80, 24, hooks).unwrap().write(&rig.run(&typed));
            let heard = heard.lock().unwrap();
            assert!(!heard.is_empty(), "{shell:?}");
            for said in heard.iter() {
                assert!(
                    said.chars().count() > 80 && typed.starts_with(said),
                    "{shell:?}: {said}"
                );
            }
        }
    }
}

/// AC-SHELL-10, pwsh on Linux (when installed).
#[test]
fn pwsh_user_prompt_preserved() {
    let Some(pwsh) = Shell::Pwsh.path() else {
        return Shell::Pwsh.missing();
    };
    let temp = Temp::new();
    temp.write_home(
        ".config/powershell/Microsoft.PowerShell_profile.ps1",
        "function prompt { 'USERPROMPT> ' }\n",
    );
    let mut rig = Rig::start(temp, &Options::new(pwsh));
    let first = rig.first_prompt();
    assert!(position(&first, "\x1b]133;A") < position(&first, "USERPROMPT> "));
    assert!(position(&first, "USERPROMPT> ") < position(&first, "\x1b]133;B"));
    let out = rig.run("Set-Location /tmp");
    assert_eq!(
        marks(&out)
            .iter()
            .rev()
            .find(|t| t.starts_with("cwd:"))
            .map(String::as_str),
        Some("cwd:/tmp")
    );
}

/// The files a first interactive start of `shell` leaves under a temp `HOME` that has `existing`, relative to it.
/// Shells write some on their own (history, completion caches and dumps, fish's `config.fish` and
/// `fish_variables`); which ones depends on the version, so the plain run is the baseline.
fn files_after_start(shell: Shell, integrated: bool) -> (Rig, std::collections::BTreeSet<PathBuf>) {
    let temp = Temp::new();
    temp.write_home("existing.txt", "keep me\n");
    if shell == Shell::Zsh {
        temp.write_home(".zshenv", "# existing\n");
        temp.write_home(".zshrc", "# existing\n");
    }
    let mut options = Options::new(shell.path().unwrap());
    options.integrated = integrated;
    let mut rig = Rig::start(temp, &options);
    if integrated {
        rig.first_prompt();
    } else {
        rig.plain_prompt();
        rig.run_until(shell.probe(), "READY_42");
    }
    assert_eq!(rig.exit().code, Some(0));
    let home = rig.temp.home();
    let files = rig
        .temp
        .home_files()
        .into_keys()
        .map(|path| path.strip_prefix(&home).unwrap().to_owned())
        .collect();
    (rig, files)
}

/// AC-SHELL-11: scripts in the versioned dir, user files untouched.
#[test]
fn scripts_in_versioned_dir_rc_untouched() {
    for shell in installed() {
        let (_plain, baseline) = files_after_start(shell, false);
        let (rig, after) = files_after_start(shell, true);
        let shell_dir = rig.temp.shell_dir();
        for script in shell_integration::SCRIPTS {
            assert_eq!(
                fs::read_to_string(shell_dir.join(script.path)).unwrap(),
                script.content,
                "{shell:?}: {}",
                script.path
            );
        }
        assert!(shell_dir.starts_with(rig.temp.core()));
        // The pre-existing files are byte-identical.
        let home = rig.temp.home();
        assert_eq!(fs::read_to_string(home.join("existing.txt")).unwrap(), "keep me\n");
        if shell == Shell::Zsh {
            assert_eq!(fs::read_to_string(home.join(".zshenv")).unwrap(), "# existing\n");
            assert_eq!(fs::read_to_string(home.join(".zshrc")).unwrap(), "# existing\n");
        }
        // Nothing appears that the same shell does not write by itself: no rc file, no cache entry of ours. (fish's own
        // background job generates completions: how far each of the two starts got is chance.)
        let extra: Vec<&PathBuf> = after
            .difference(&baseline)
            .filter(|path| !path.starts_with(".cache/fish/generated_completions"))
            .collect();
        assert_eq!(
            extra,
            Vec::<&PathBuf>::new(),
            "{shell:?}: files created because of the integration"
        );
        let ours: Vec<&PathBuf> = after
            .iter()
            .filter(|path| path.to_string_lossy().contains("zookeepr"))
            .collect();
        assert_eq!(
            ours,
            Vec::<&PathBuf>::new(),
            "{shell:?}: nothing of ours under HOME (cache dirs included)"
        );
    }
}

/// AC-SHELL-12: bash sources the login files, or `.bashrc`, once.
#[test]
fn bash_login_and_nonlogin_sourcing() {
    let bash = Shell::Bash.path().expect("bash is required");
    let setup = |files: &[&str]| {
        let temp = Temp::new();
        for file in files {
            temp.write_home(
                file,
                &format!("echo MARK_{}\n", file.trim_start_matches('.').to_uppercase()),
            );
        }
        temp
    };
    let login = |files: &[&str], login: bool| {
        let temp = setup(files);
        let mut options = Options::new(bash.clone());
        options.login = login;
        let mut rig = Rig::start(temp, &options);
        let first = rig.first_prompt();
        String::from_utf8_lossy(&first).into_owned()
    };
    let out = login(&[".bash_profile", ".bash_login", ".profile", ".bashrc"], true);
    assert_eq!(out.matches("MARK_BASH_PROFILE").count(), 1, "{out:?}");
    for other in ["MARK_BASH_LOGIN", "MARK_PROFILE", "MARK_BASHRC"] {
        assert_eq!(out.matches(other).count(), 0, "{other}: {out:?}");
    }
    let out = login(&[".bash_login", ".profile"], true);
    assert_eq!(out.matches("MARK_BASH_LOGIN").count(), 1, "{out:?}");
    assert_eq!(out.matches("MARK_PROFILE").count(), 0);
    let out = login(&[".profile"], true);
    assert_eq!(out.matches("MARK_PROFILE").count(), 1, "{out:?}");
    let out = login(&[".bash_profile", ".bash_login", ".profile", ".bashrc"], false);
    assert_eq!(out.matches("MARK_BASHRC").count(), 1, "{out:?}");
    for other in ["MARK_BASH_PROFILE", "MARK_BASH_LOGIN", "MARK_PROFILE"] {
        assert_eq!(out.matches(other).count(), 0, "{other}: {out:?}");
    }
}

/// AC-SHELL-13: a profile that resets `PATH` does not demote `ZOOKEEPR_BIN_DIR`.
#[test]
fn bin_dir_reprepended_after_rc() {
    for shell in installed() {
        let (mut rig, _) = start(shell, |temp| match shell {
            Shell::Bash => temp.write_home(".bash_profile", "export PATH=/usr/bin:/bin\n"),
            Shell::Zsh => temp.write_home(".zprofile", "export PATH=/usr/bin:/bin\n"),
            Shell::Fish => temp.write_home(".config/fish/config.fish", "set -gx PATH /usr/bin /bin\n"),
            Shell::Pwsh => temp.write_home(
                ".config/powershell/Microsoft.PowerShell_profile.ps1",
                "$env:PATH = '/usr/bin:/bin'\n",
            ),
        })
        .unwrap();
        rig.first_prompt();
        let bin = rig.temp.bin_dir();
        let expected = format!("FIRST={} CMD={}/zookeepr", bin.display(), bin.display());
        let out = rig.run_until(shell.path_probe(), &expected);
        assert_eq!(
            count(&out, &expected),
            1,
            "{shell:?}: {:?}",
            String::from_utf8_lossy(&out)
        );
    }
}

/// AC-SHELL-14 (terminal half): with the switch off nothing is injected and no OSC 7 or 133 appears.
#[test]
fn global_opt_out_no_injection() {
    for shell in installed() {
        let path = shell.path().unwrap();
        let temp = Temp::new();
        if shell == Shell::Zsh {
            temp.write_home(".zshrc", "# zsh rc\n");
        }
        let mut options = Options::new(path);
        options.integrated = false;
        let mut rig = Rig::start(temp, &options);
        let argv: Vec<String> = rig.argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(
            argv.iter().all(|a| a != "--rcfile" && a != "-EncodedCommand"),
            "{argv:?}"
        );
        assert_eq!(rig.env_var("ZDOTDIR"), None);
        assert_eq!(rig.env_var("ZOOKEEPR_USER_ZDOTDIR"), None);
        assert_eq!(rig.env_var("XDG_DATA_DIRS"), None);
        assert_eq!(rig.env_var("ZOOKEEPR_SHELL_LOGIN"), None);
        // Everything the shell printed up to here: its own prompts, the echo and the `cd`.
        rig.plain_prompt();
        rig.run_until(
            &format!("{}; {}", shell.cd(Path::new("/tmp")), shell.probe()),
            "READY_42",
        );
        let all = rig.output.wait(0, "output", |_| true);
        // fish 4 marks prompts and reports its cwd on its own, whatever we do.
        if !fish_marks_itself(shell) {
            assert_eq!(count(&all, "\x1b]7;"), 0, "{shell:?}");
            assert_eq!(count(&all, "\x1b]133;"), 0, "{shell:?}");
        }
    }
}

/// AC-SHELL-16: a shell without an integration starts as a plain login shell.
#[test]
fn unsupported_shell_plain_login() {
    let temp = Temp::new();
    let sh = PathBuf::from("/bin/sh");
    let mut rig = Rig::start(temp, &Options::new(sh.clone()));
    assert_eq!(rig.argv, [OsString::from(&sh), OsString::from("-l")]);
    for name in [
        "ZDOTDIR",
        "ZOOKEEPR_USER_ZDOTDIR",
        "XDG_DATA_DIRS",
        "ZOOKEEPR_SHELL_LOGIN",
        "PROMPT",
    ] {
        assert_eq!(rig.env_var(name), None, "{name}");
    }
    rig.plain_prompt();
    let out = rig.run_until("echo ok_$((40+2))", "ok_42");
    assert_eq!(count(&out, "\x1b]133;"), 0);
    rig.exit();
}

/// AC-SHELL-27: `Tab` behind `zookeepr` completes its commands, and a file where a path of the user's is wanted; what the user
/// has set for it himself stays.
fn completes(shell: Shell, rc: &[(&str, &str)]) {
    let set_up = |temp: &Temp| {
        let cli = temp.bin_dir().join("zookeepr");
        fs::write(
            cli,
            format!("#!/bin/sh\nexec '{}' \"$@\"\n", env!("CARGO_BIN_EXE_zookeepr")),
        )
        .unwrap();
        temp.write_home("folder-of-mine/x", "");
        for (name, text) in rc {
            temp.write_home(name, text);
        }
    };
    let Some((mut rig, _)) = start(shell, set_up) else {
        return shell.missing();
    };
    rig.first_prompt();
    let mut tab = |typed: &str, want: &str| {
        let from = rig.cursor;
        rig.input.send(format!("{typed}\t").into_bytes()).unwrap();
        rig.step_from(from, want, |bytes| visible(bytes).contains(want));
        // Ctrl+U: away with the line.
        rig.input.send(vec![0x15]).unwrap();
    };
    tab("zookeepr worktr", "worktree");
    tab("zookeepr terminal ren", "rename");
    tab("zookeepr terminal move x --workt", "--worktree");
    tab("zookeepr project add fold", "folder-of-mine");
}

#[test]
fn bash_completes_the_command_line() {
    completes(Shell::Bash, &[]);
}

#[test]
fn zsh_completes_the_command_line() {
    completes(Shell::Zsh, &[(".zshrc", "autoload -Uz compinit; compinit -u\n")]);
}

#[test]
fn zsh_completes_without_its_completion_system() {
    completes(Shell::Zsh, &[(".zshrc", "\n")]);
}

#[test]
fn fish_completes_the_command_line() {
    completes(Shell::Fish, &[]);
}

#[test]
fn pwsh_completes_the_command_line() {
    completes(Shell::Pwsh, &[]);
}
