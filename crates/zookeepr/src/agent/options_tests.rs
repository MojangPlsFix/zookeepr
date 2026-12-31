use super::*;
use crate::agent::launch::unix_wrap;

fn s(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The folders there are.
fn folders(value: &str) -> bool {
    matches!(value, "/a" | "../b" | "/c")
}

fn kept(harness: Harness, args: &[&str]) -> Vec<String> {
    keep(harness, &s(args), &folders)
}

#[test]
fn a_claude_comes_back_with_its_options_and_without_prompt_session_or_secrets() {
    // AC-RESUME-44
    let typed = [
        "--continue",
        "--model",
        "opus",
        "--effort=high",
        "--permission-mode",
        "plan",
        "--add-dir",
        "/a",
        "../b",
        "/gone",
        "--resume",
        "0150dfa9-cfda-469c-aca4-03b1d25b2a8f",
        "-p",
        "--frobnicate",
        "x",
        "--mcp-config",
        "servers.json",
        "--dangerously-skip-permissions",
        "fix the bug",
    ];
    assert_eq!(
        kept(Harness::Claude, &typed),
        s(&[
            "--model",
            "opus",
            "--effort=high",
            "--permission-mode",
            "plan",
            "--add-dir",
            "/a",
            "../b",
            "--dangerously-skip-permissions",
        ])
    );
}

/// The value of an option that is left out is not read as an option of its own, and nothing behind `--` is one.
#[test]
fn a_left_out_value_never_turns_into_an_option() {
    for typed in [
        &["--append-system-prompt", "--dangerously-skip-permissions"][..],
        &["--system-prompt", "--permission-mode=bypassPermissions"],
        &["--", "--dangerously-skip-permissions"],
    ] {
        assert!(kept(Harness::Claude, typed).is_empty(), "{typed:?}");
    }
    // An option without its value takes the next option for none.
    assert_eq!(
        kept(Harness::Claude, &["--model", "--restricted"]),
        s(&["--restricted"])
    );
}

#[test]
fn a_secret_never_comes_back() {
    for secret in [
        "sk-ant-api03-AbCdEf",
        "sk_live_123",
        "ghp_16C7e42F292c6912E7710c838347Ae178B4a",
        "github_pat_11ABC",
        "xoxb-1-2-3",
        "AKIAIOSFODNN7EXAMPLE",
        "AIzaSyA-something",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
        "provider/sk-123456",
        "https://user:pw@host/model",
        "api_key=abc",
        "a1b2c3d4e5f6a7b8c9d0e1f2",
    ] {
        let typed = ["--model", secret, &format!("--model={secret}")];
        assert!(kept(Harness::Claude, &typed).is_empty(), "{secret}");
    }
    // Model names are long and full of digits, and are none.
    for model in [
        "claude-sonnet-4-5-20250929",
        "us.anthropic.claude-sonnet-4-5-20250929-v1:0",
        "openai/gpt-6.1-codex-max:high",
        "arn:aws:bedrock:us-east-1:123456789012:inference-profile/eu.anthropic.claude-opus-4",
        "opus[1m]",
        "risk-free",
        "claude-opus-4-5@20251101",
        "hf://org/model",
    ] {
        assert_eq!(
            kept(Harness::Claude, &["--model", model]),
            s(&["--model", model]),
            "{model}"
        );
    }
}

/// A value nobody would type is a prompt or worse: neither a line break nor a text reaches the command line again.
#[test]
fn a_value_that_is_no_name_never_comes_back() {
    let long = "m".repeat(MAX_VALUE + 1);
    for model in ["opus\nrm", "opus\x1b[2J", &long] {
        assert!(kept(Harness::Claude, &["--model", model]).is_empty(), "{model:?}");
    }
    let long = "h".repeat(MAX_WORD + 1);
    for effort in ["high;x", "high low", "", &long, "sk-123"] {
        assert!(kept(Harness::Claude, &["--effort", effort]).is_empty(), "{effort:?}");
    }
}

#[test]
fn the_command_line_of_a_harness_is_its_program_or_its_script() {
    let of = |harness, line: &[&str]| arguments(harness, &s(line)).map(<[String]>::to_vec);
    assert_eq!(
        of(Harness::Claude, &["/home/u/.local/bin/claude", "--model", "opus"]),
        Some(s(&["--model", "opus"]))
    );
    assert_eq!(of(Harness::Claude, &["C:\\x\\Claude.exe"]), Some(Vec::new()));
    assert_eq!(
        of(Harness::Claude, &["node", "/usr/local/bin/claude", "-r"]),
        Some(s(&["-r"]))
    );
    assert_eq!(
        of(
            Harness::Claude,
            &[
                "C:\\node\\node.exe",
                "--no-warnings",
                "C:\\npm\\node_modules\\@anthropic-ai\\claude-code\\cli.js",
                "--model",
                "x"
            ]
        ),
        Some(s(&["--model", "x"]))
    );
    assert_eq!(
        of(
            Harness::Claude,
            &["/b/bun", "/g/node_modules/@anthropic-ai/claude-code/cli.js", "-c"]
        ),
        Some(s(&["-c"]))
    );
    for other in [
        &["vim", "claude"][..],
        &["node", "server.js", "claude"],
        &["bash", "-c", "claude"],
        &[],
    ] {
        assert_eq!(of(Harness::Claude, other), None, "{other:?}");
    }
}

#[test]
fn only_so_many_arguments_come_back() {
    let typed: Vec<String> = (0..40).flat_map(|_| s(&["--model", "m"])).collect();
    assert_eq!(keep(Harness::Claude, &typed, &folders).len(), MAX_ARGS);
}

/// A restriction that cannot be repeated whole leaves no resume at all, and says so again when filtered again.
#[test]
fn a_restriction_that_would_shrink_ends_the_resume() {
    let lost = s(&[RESTRICTION_LOST]);
    let key_like = "WebFetch(domain:abcdefghij0123456789xyz.example)";
    for typed in [
        &["--disallowedTools", "Bash(rm:*)", key_like][..],
        &["--model", "opus", "--tools", key_like],
    ] {
        assert_eq!(kept(Harness::Claude, typed), lost, "{typed:?}");
    }
    assert_eq!(keep(Harness::Claude, &lost, &folders), lost);
    // As many tools as fit with their option, and one more.
    let mut tools = vec!["--disallowedTools"];
    tools.resize(MAX_ARGS, "Bash");
    assert_eq!(kept(Harness::Claude, &tools), s(&tools));
    tools.push("Edit");
    assert_eq!(kept(Harness::Claude, &tools), lost);
    let whole = ["--disallowedTools", "Bash(rm:*)", "--model", "opus"];
    assert_eq!(kept(Harness::Claude, &whole), s(&whole));
    // A switch takes no value: who gave it one meant to restrict something, or did not.
    assert_eq!(kept(Harness::Claude, &["--restricted=true"]), lost);
    assert!(kept(Harness::Claude, &["--dangerously-skip-permissions=1"]).is_empty());
    for switch in ["--restricted", "--strict-mcp-config"] {
        let mut many = ["--effort", "high"].repeat(16);
        many.push(switch);
        assert_eq!(kept(Harness::Claude, &many), lost, "{switch}");
    }
}

/// AC-RESUME-47: of the recorded launch of an agent tab the user's own options are repeated, not the shell around it, the
/// statusline zookeepr added, the session or the prompt.
#[test]
fn a_tabs_launch_is_repeated_with_its_own_options_alone() {
    let ours = r#"{"statusLine":{"type":"command","command":"/z/zookeepr usage report-claude"}}"#;
    let own = ["--model", "opus", "--add-dir", "../b"];
    let claude = ["/u/.local/bin/claude", "--session-id", "u", "--settings", ours];
    let in_shell = |shell: Option<&str>, tail: &str, words: &[&str]| {
        launched(Harness::Claude, &unix_wrap(shell, tail, s(words)), &folders)
    };
    for shell in [None, Some("/bin/bash"), Some("/usr/bin/fish")] {
        for tail in ["", "/u/.local/bin:/u/.bun/bin"] {
            let found = in_shell(shell, tail, &[&claude[..], &own].concat());
            assert_eq!(found, Some(s(&own)), "{shell:?} {tail}");
        }
    }
    let launch = |own: &[&str]| in_shell(Some("/bin/bash"), "", &[&claude[..], own].concat()).expect("it is read");
    assert_eq!(launch(&[&own[..], &["--", "--model of a prompt"]].concat()), s(&own));
    assert!(launch(&["--", "fix it"]).is_empty());
    let node = [
        "C:\\n\\node.exe",
        "C:\\n\\node_modules\\@openai\\codex\\bin\\codex.js",
        "resume",
        "u",
        "--model",
        "m",
    ];
    assert_eq!(
        launched(Harness::Codex, &s(&node), &folders),
        Some(s(&["--model", "m"]))
    );
    assert!(restriction_lost(&launch(&["--settings", "sk-ant-api03-AbCdEf"])));
}

/// AC-RESUME-47: a program that writes its name over its command line, as Node's `process.title` does (Pi until 1.6.1 at
/// least), says nothing of its options; what it told itself stays known, also when that was none.
#[test]
fn an_overwritten_command_line_is_no_command_without_options() {
    for harness in crate::agent::harness::supported() {
        let program = harness.program();
        assert_eq!(arguments(harness, &s(&[program])), Some(&[][..]), "{program}");
        let installed = format!("/usr/local/bin/{program}");
        for line in [&[program, "", "", ""][..], &[&installed, ""]] {
            assert!(overwritten(harness, &s(line)), "{line:?}");
            assert_eq!(arguments(harness, &s(line)), None, "{line:?}");
        }
        for line in [&[program][..], &[program, "", "-x"], &["vim", "", ""], &[]] {
            assert!(!overwritten(harness, &s(line)), "{line:?}");
        }
        // Its own word is no option: neither repeated nor in the way of a lost restriction.
        for options in [&[][..], &[RESTRICTION_LOST]] {
            let word = told(s(options));
            assert!(are_told(&word) && !are_told(&s(options)));
            let some = unknown(word.clone());
            assert!(are_unknown(&some) && !are_told(&some));
            assert!(!are_unknown(&word) && !are_unknown(&s(options)));
            assert_eq!(keep(harness, &word, &folders), s(options));
            assert_eq!(unrepeatable(Some(&word)).is_some(), !options.is_empty());
        }
    }
}

/// AC-RESUME-47: npm's shim on Windows is the harness; a command that cannot be read restricts nobody knows what, and an
/// argument of it named like the harness does not make it readable.
#[test]
fn a_command_that_cannot_be_read_is_not_taken_for_one_without_options() {
    let read = |argv: &[&str]| launched(Harness::Codex, &s(argv), &folders);
    let own = ["--sandbox", "read-only"];
    for shim in [r"C:\npm\codex.CMD", r"C:\npm\codex.cmd", r"C:\npm\Codex.bat"] {
        assert_eq!(read(&[shim, own[0], own[1]]), Some(s(&own)), "{shim}");
    }
    for unread in [
        &[r"C:\x\codex.vbs", "--sandbox", "read-only"][..],
        &[r"C:\x\wrapper.exe", "--sandbox", "read-only", "codex"],
        &["/bin/bash", "-lic", "my-codex --sandbox read-only", "codex"],
        &[],
    ] {
        assert_eq!(read(unread), None, "{unread:?}");
        assert!(
            unrepeatable(read(unread).as_deref())
                .unwrap()
                .contains("cannot be read")
        );
        let again = repeated(Harness::Codex, &s(unread), &folders);
        // A tab opened again has no command when there was nothing to repeat.
        assert_eq!(again.is_ok(), unread.is_empty(), "{unread:?}");
    }
    let lost = read(&["codex", "--sandbox", "sk-1", "--model", "m"]);
    assert_eq!(unrepeatable(lost.as_deref()), Some(LOST));
    assert_eq!(unrepeatable(read(&["codex", "--model", "m"]).as_deref()), None);
}

/// AC-RESUME-47: what a program says of its own resume gets the options it leaves out, each once (Codex refuses one that is
/// given twice), and before a prompt.
#[test]
fn a_reported_command_gets_the_options_it_does_not_name() {
    for (harness, reported, kept, want) in [
        (
            Harness::Codex,
            &["/x/codex", "resume", "u"][..],
            &["--sandbox", "read-only", "-m", "m"][..],
            Some(&["/x/codex", "resume", "u", "--sandbox", "read-only", "-m", "m"][..]),
        ),
        // Its own word counts, however it is spelled, unless it allows more than the agent was started with.
        (
            Harness::Codex,
            &["codex", "resume", "u", "-sread-only", "--model=n"],
            &["--sandbox", "workspace-write", "-m", "m", "-a", "never"],
            Some(&["codex", "resume", "u", "-sread-only", "--model=n", "-a", "never"]),
        ),
        (
            Harness::Codex,
            &["codex", "resume", "u", "-sworkspace-write", "-a", "never"],
            &["--sandbox", "read-only"],
            Some(&["codex", "resume", "u", "--sandbox", "read-only"]),
        ),
        (
            Harness::Codex,
            &["codex", "resume", "u", "-sworkspace-write", "x"],
            &["--sandbox", "workspace-write"],
            Some(&["codex", "resume", "u", "-sworkspace-write", "x"]),
        ),
        // Settings and what adds up are told apart by what they say.
        (
            Harness::Codex,
            &["codex", "-c", "tools.x=1", "--disable", "a"],
            &[
                "-c",
                "sandbox_mode=read-only",
                "-ctools.x=2",
                "--disable=a",
                "--disable",
                "b",
            ],
            Some(&[
                "codex",
                "-c",
                "tools.x=1",
                "--disable",
                "a",
                "-c",
                "sandbox_mode=read-only",
                "--disable",
                "b",
            ]),
        ),
        // The value of another option is none, nor is what stands behind `--`.
        (
            Harness::Pi,
            &[
                "pi",
                "--session",
                "f",
                "--system-prompt",
                "--no-tools",
                "--",
                "--no-tools",
            ],
            &["-nt"],
            Some(&[
                "pi",
                "--session",
                "f",
                "--system-prompt",
                "--no-tools",
                "-nt",
                "--",
                "--no-tools",
            ]),
        ),
        (
            Harness::Pi,
            &[
                "node",
                "/g/node_modules/@mariozechner/pi-coding-agent/dist/cli.js",
                "--session=f",
            ],
            &["--tools", "read"],
            Some(&[
                "node",
                "/g/node_modules/@mariozechner/pi-coding-agent/dist/cli.js",
                "--session=f",
                "--tools",
                "read",
            ]),
        ),
        (Harness::Pi, &["nvim", "--tools"], &["--tools", "read"], None),
    ] {
        assert_eq!(added(harness, &s(reported), &s(kept)), want.map(s), "{reported:?}");
    }
}

#[test]
fn a_restriction_is_lost_when_the_command_does_not_name_it() {
    let loses = |had: &[&str], args: &[&str]| loses_restriction(Harness::Codex, &s(had), &s(args));
    assert!(loses(&["--sandbox", "read-only"], &["resume", "u"]));
    assert!(loses(&["-c", "sandbox_mode=read-only"], &["-c", "tools.x=1"]));
    assert!(!loses(&["--sandbox", "read-only"], &["resume", "u", "-s", "read-only"]));
    assert!(
        loses(&["--sandbox", "read-only"], &["resume", "u", "--image"]),
        "without its value"
    );
    assert!(!loses(
        &["--model", "m", "-c", "model_reasoning_effort=high"],
        &["resume", "u"]
    ));
}

/// AC-RESUME-49: Copilot reports each value of an option by itself; the tab asks for no value twice, so its command does not
/// grow with each comeback, and a value that is missing is added alone.
#[test]
fn a_value_that_the_command_names_is_not_added_again() {
    let had = [
        "--deny-tool",
        "shell(git push)",
        "write(.env)",
        "--deny-url=a.b",
        "--deny-tool=write(.env)",
    ];
    let named = [
        "--resume=u",
        "--deny-url=a.b",
        "--deny-tool=write(.env)",
        "--deny-tool=shell(git push)",
    ];
    let own = |args: &[&str]| s(&[&["copilot"], args].concat());
    assert_eq!(added(Harness::Copilot, &own(&named), &s(&had)), Some(own(&named)));
    assert!(!loses_restriction(Harness::Copilot, &s(&had), &s(&named)));
    let fewer = &named[..3];
    assert!(loses_restriction(Harness::Copilot, &s(&had), &s(fewer)));
    let want = [fewer, &["--deny-tool", "shell(git push)"]].concat();
    assert_eq!(added(Harness::Copilot, &own(fewer), &s(&had)), Some(own(&want)));
    let bare = ["--resume=u"];
    let want = [
        &bare[..],
        &["--deny-tool", "shell(git push)", "write(.env)", "--deny-url=a.b"],
    ]
    .concat();
    assert_eq!(added(Harness::Copilot, &own(&bare), &s(&had)), Some(own(&want)));
    assert!(loses_restriction(Harness::Copilot, &s(&[RESTRICTION_LOST]), &s(&named)));
}

/// AC-RESUME-49: what a program allows beyond what it was started with was for one session, in whichever spelling.
#[test]
fn what_a_reported_command_allows_more_does_not_come_back() {
    for (harness, reported, kept, want) in [
        (
            Harness::Copilot,
            &[
                "--resume=u",
                "--allow-all-tools",
                "--allow-all-paths",
                "--allow-all-urls",
                "--allow-tool=shell(git:*)",
                "--allow-url",
                "a.b",
                "c.d",
                "--no-sandbox",
                "--enable-mcp-server",
                "x",
                "--deny-tool=write",
                "--add-dir=/a",
            ][..],
            &[][..],
            &["--resume=u", "--deny-tool=write"][..],
        ),
        (
            Harness::Copilot,
            &["--resume=u", "--add-dir=/a"],
            &["--add-dir", "/a"],
            &["--resume=u", "--add-dir", "/a"],
        ),
        // What its user started it with is his own.
        (
            Harness::Codex,
            &["resume", "u", "--yolo"],
            &["--yolo"],
            &["resume", "u", "--yolo"],
        ),
        (Harness::Codex, &["resume", "u", "--yolo"], &[], &["resume", "u"]),
        (
            Harness::Codex,
            &["resume", "u", "-sdanger-full-access", "-a", "on-request"],
            &[],
            &["resume", "u", "-a", "on-request"],
        ),
        (
            Harness::Claude,
            &["--resume", "u", "--permission-mode", "bypassPermissions"],
            &["--permission-mode", "plan"],
            &["--resume", "u", "--permission-mode", "plan"],
        ),
        (
            Harness::Omp,
            &["--resume=u", "--auto-approve", "--approval-mode=yolo"],
            &[],
            &["--resume=u"],
        ),
        (Harness::Pi, &["--session", "f", "-a"], &[], &["--session", "f"]),
        (
            Harness::OpenCode,
            &["--session", "u", "--auto"],
            &[],
            &["--session", "u"],
        ),
        // The value of another option is no option, nor is what stands behind `--`.
        (
            Harness::Pi,
            &["--name", "--approve", "--", "--approve"],
            &[],
            &["--name", "--approve", "--", "--approve"],
        ),
        // A switch that allows nothing stays, and so does an option whose value is not there.
        (
            Harness::Pi,
            &["--session", "f", "-a", "--no-tools", "--name"],
            &[],
            &["--session", "f", "--no-tools", "--name"],
        ),
    ] {
        let own = |args: &[&str]| s(&[&[harness.key()], args].concat());
        assert_eq!(
            added(harness, &own(reported), &s(kept)),
            Some(own(want)),
            "{reported:?}"
        );
    }
}

/// AC-RESUME-49: options that keep something out and that the tables did not have (omp 19.9.0, OpenCode 1.19.6, Copilot
/// 1.0.129).
#[test]
fn a_project_not_trusted_no_plugins_and_no_sync_come_back() {
    for (harness, args) in [
        (Harness::Omp, &["--untrusted-project", "--model", "opus"][..]),
        (Harness::OpenCode, &["--pure", "--model", "a/b"]),
        (Harness::Copilot, &["--sync-session=off", "--deny-tool", "shell"]),
    ] {
        assert_eq!(kept(harness, args), s(args));
        assert!(loses_restriction(harness, &s(&args[..1]), &s(&args[1..])), "{args:?}");
    }
}
