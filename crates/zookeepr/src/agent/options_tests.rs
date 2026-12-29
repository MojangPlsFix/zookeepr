use super::*;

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
    let shell = [
        "/bin/bash",
        "-lic",
        "exec \"$@\"",
        "zookeepr",
        "/u/.local/bin:/u/.bun/bin",
    ];
    let launch = |own: &[&str]| {
        let argv = [
            &shell[..],
            &["/u/.local/bin/claude", "--session-id", "u", "--settings", ours],
            own,
        ];
        launched(Harness::Claude, &s(&argv.concat()), &folders)
    };
    let own = ["--model", "opus", "--add-dir", "../b"];
    assert_eq!(launch(&[&own[..], &["--", "--model of a prompt"]].concat()), s(&own));
    assert!(launch(&["--", "fix it"]).is_empty());
    // Between his own, and where a prompt only looks like it.
    let between = ["claude", "--model", "opus", "--settings", ours, "--add-dir", "../b"];
    assert_eq!(launched(Harness::Claude, &s(&between), &folders), s(&own));
    assert!(launched(Harness::Claude, &s(&["claude", ours]), &folders).is_empty());
    let node = [
        "C:\\n\\node.exe",
        "C:\\n\\node_modules\\@openai\\codex\\bin\\codex.js",
        "resume",
        "u",
        "--model",
        "m",
    ];
    assert_eq!(launched(Harness::Codex, &s(&node), &folders), s(&["--model", "m"]));
    assert!(restriction_lost(&launch(&["--settings", "sk-ant-api03-AbCdEf"])));
    assert!(launched(Harness::Claude, &s(&shell), &folders).is_empty());
}
