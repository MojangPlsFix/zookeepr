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
fn each_harness_keeps_its_own_names() {
    assert_eq!(
        kept(
            Harness::Codex,
            &[
                "resume",
                "0150dfa9-cfda-469c-aca4-03b1d25b2a8f",
                "-m",
                "gpt-6",
                "-p",
                "work",
                "-c",
                "model_reasoning_effort=\"high\"",
                "-c",
                "model_providers.x.api_key=abc",
                "--config=model_reasoning_effort=low",
                "-a",
                "never",
                "-s",
                "read-only",
                "--add-dir",
                "/c",
                "--add-dir",
                "/gone",
                "--remote",
                "ws://h",
                "--search",
            ]
        ),
        s(&[
            "-m",
            "gpt-6",
            "-p",
            "work",
            "-c",
            "model_reasoning_effort=\"high\"",
            "--config=model_reasoning_effort=low",
            "-a",
            "never",
            "-s",
            "read-only",
            "--add-dir",
            "/c",
        ])
    );
    assert_eq!(
        kept(
            Harness::Omp,
            &[
                "--profile=work",
                "--thinking",
                "max",
                "--api-key",
                "k",
                "--resume=abc",
                "--approval-mode=write",
                "@notes.md",
            ]
        ),
        s(&["--profile=work", "--thinking", "max", "--approval-mode=write"])
    );
    assert_eq!(
        kept(
            Harness::Pi,
            &["--model", "sonnet:high", "--no-tools", "--api-key=x", "-c"]
        ),
        s(&["--model", "sonnet:high", "--no-tools"])
    );
    assert_eq!(
        kept(
            Harness::OpenCode,
            &[
                "/c",
                "--prompt",
                "--auto",
                "--session",
                "s1",
                "-m",
                "anthropic/claude",
                "--continue"
            ]
        ),
        s(&["-m", "anthropic/claude"])
    );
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
            Harness::Omp,
            &["/b/bun", "/g/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js", "-c"]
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
    assert_eq!(kept(Harness::Pi, &["-xt", key_like]), lost);
    // As many tools as fit with their option, and one more.
    let mut tools = vec!["--disallowedTools"];
    tools.resize(MAX_ARGS, "Bash");
    assert_eq!(kept(Harness::Claude, &tools), s(&tools));
    tools.push("Edit");
    assert_eq!(kept(Harness::Claude, &tools), lost);
    let whole = ["--disallowedTools", "Bash(rm:*)", "--model", "opus"];
    assert_eq!(kept(Harness::Claude, &whole), s(&whole));
}

/// Every form a harness takes a restriction in comes back, or ends the resume.
#[test]
fn a_restriction_in_any_form_is_repeated_or_ends_the_resume() {
    for (harness, typed) in [
        (Harness::Codex, &["-c", "sandbox_mode=read-only"][..]),
        (Harness::Codex, &["--config=approval_policy=\"on-request\""]),
        (Harness::Codex, &["-csandbox_workspace_write.network_access=false"]),
        (Harness::Codex, &["-sread-only", "-anever"]),
        (Harness::Codex, &["--disable", "shell_tool"]),
        (Harness::Claude, &["--settings", "locked.json", "--strict-mcp-config"]),
        (
            Harness::Claude,
            &["--setting-sources", "project", "--permission-mode", "plan"],
        ),
        (Harness::Pi, &["-ne", "--no-mcp", "-e", "gate.ts"]),
        (
            Harness::Omp,
            &["--config", "careful.yml", "--only-mcp", "docs", "--no-extensions"],
        ),
    ] {
        assert_eq!(kept(harness, typed), s(typed), "{typed:?}");
    }
    let key_like = "abcdefghij0123456789xyz";
    let secret = format!("mcp_servers.x.env.TOKEN={key_like}");
    assert_eq!(kept(Harness::Codex, &["-c", &secret]), s(&[RESTRICTION_LOST]));
    assert_eq!(kept(Harness::Codex, &["-c", "model_provider=x"]), s(&[]));
    for switch in ["--restricted", "--strict-mcp-config"] {
        let mut many = vec!["--verbose"; 0];
        many.extend(["--effort", "high"].repeat(16));
        many.push(switch);
        assert_eq!(kept(Harness::Claude, &many), s(&[RESTRICTION_LOST]), "{switch}");
    }
}

#[test]
fn what_takes_services_or_spending_away_comes_back() {
    let typed = [
        "--offline",
        "--no-judge",
        "--no-spotlight",
        "--no-pty",
        "--no-lsp",
        "--no-skills",
        "--no-rules",
        "--no-context-files",
        "--max-cost=2.50",
        "--warn-cost",
        "1",
    ];
    assert_eq!(kept(Harness::Omp, &typed), s(&typed));
    let typed = ["--disable-slash-commands", "--no-chrome"];
    assert_eq!(kept(Harness::Claude, &typed), s(&typed));
}
