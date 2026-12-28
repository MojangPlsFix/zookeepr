//! Unit tests of the harness table (AC-AGENT-20, AC-AGENT-28, AC-RESUME-02).

use super::*;

const U: &str = "550e8400-e29b-41d4-a716-446655440000";

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn new(session: Option<&'static str>, prompt: Option<&'static str>) -> Start<'static> {
    Start::New { session, prompt }
}

#[test]
fn app_to_harness_mapping() {
    let cases = [
        ("claude-code", Some(Harness::Claude)),
        ("codex", Some(Harness::Codex)),
        ("pi", Some(Harness::Pi)),
        ("omp", Some(Harness::Omp)),
        ("oh-my-pi", Some(Harness::Omp)),
        ("opencode", Some(Harness::OpenCode)),
        ("vim", None),
        ("", None),
        ("claude", None),
        ("Codex", None),
    ];
    for (app, want) in cases {
        assert_eq!(Harness::from_app(app), want, "{app:?}");
    }
}

#[test]
fn keys_name_the_programs_in_chooser_order() {
    assert_eq!(ALL.map(Harness::key), ["claude", "codex", "omp", "pi", "opencode"]);
    for h in ALL {
        assert_eq!(Harness::from_key(h.key()), Some(h));
        assert_eq!(h.program(), h.key());
    }
    assert_eq!(Harness::from_key("claude-code"), None);
}

/// The app offers and names harnesses from these: every one of the table, in chooser order.
#[test]
fn descriptors_list_every_harness_with_its_name() {
    let listed: Vec<(String, String)> = descriptors().into_iter().map(|d| (d.key, d.name)).collect();
    let names = ["Claude Code", "Codex", "omp", "Pi", "OpenCode"];
    let table: Vec<(String, String)> = ALL
        .iter()
        .zip(names)
        .map(|(h, name)| (h.key().to_owned(), name.to_owned()))
        .collect();
    assert_eq!(listed, table);
}

#[test]
fn minimum_versions_and_session_id_ownership() {
    for major in [1, 2, 3] {
        assert_eq!(Harness::Claude.min_version(major), Version(2, 1, 295));
    }
    assert_eq!(Harness::Codex.min_version(0), Version(0, 163, 0));
    assert_eq!(Harness::Omp.min_version(18), Version(18, 10, 3));
    assert_eq!(Harness::Pi.min_version(1), Version(1, 1, 0));
    // Two programs of one name, each with a first version of its own.
    let opencode = [0, 1, 2, 3].map(|major| Harness::OpenCode.min_version(major));
    assert_eq!(opencode[..2], [Version(1, 15, 0); 2]);
    assert_eq!(opencode[2..], [Version(2, 1, 0); 2]);
    assert_eq!(ALL.map(Harness::owns_session_id), [true, false, true, true, false]);
}

#[test]
fn new_session_argv_per_harness() {
    let opts = Options::default();
    let p = Some("fix it");
    assert_eq!(
        argv(Harness::Claude, new(Some(U), p), &opts),
        s(&["claude", "--session-id", U, "--", "fix it"])
    );
    assert_eq!(
        argv(Harness::Pi, new(Some(U), p), &opts),
        s(&["pi", "--session-id", U, "--", "fix it"])
    );
    assert_eq!(
        argv(Harness::Omp, new(Some(U), None), &opts),
        s(&["omp", "--session-id", U])
    );
    assert_eq!(argv(Harness::Claude, new(None, None), &opts), s(&["claude"]));
    assert_eq!(argv(Harness::Pi, new(None, p), &opts), s(&["pi", "--", "fix it"]));
    assert_eq!(
        argv(Harness::Codex, new(Some(U), p), &opts),
        s(&["codex", "--", "fix it"])
    );
    let no_daemon = Options {
        codex_no_daemon: true,
        ..Options::default()
    };
    assert_eq!(
        argv(Harness::Codex, new(None, p), &no_daemon),
        s(&["codex", "--no-daemon", "--", "fix it"])
    );
    assert_eq!(
        argv(Harness::OpenCode, new(None, p), &no_daemon),
        s(&["opencode", "--prompt=fix it"])
    );
    assert_eq!(
        argv(Harness::Claude, new(Some(U), None), &no_daemon),
        s(&["claude", "--session-id", U])
    );
}

#[test]
fn settings_and_extra_arguments() {
    let extra = s(&["--model", "opus"]);
    let opts = Options {
        codex_no_daemon: true,
        settings: Some("{}"),
        extra: &extra,
    };
    assert_eq!(
        argv(Harness::Claude, new(Some(U), Some("go")), &opts),
        s(&[
            "claude",
            "--session-id",
            U,
            "--settings",
            "{}",
            "--model",
            "opus",
            "--",
            "go"
        ])
    );
    assert_eq!(
        argv(Harness::Claude, Start::Resume(U), &opts),
        s(&["claude", "--resume", U, "--settings", "{}", "--model", "opus"])
    );
    assert_eq!(
        argv(Harness::Pi, new(Some(U), Some("go")), &opts),
        s(&["pi", "--session-id", U, "--model", "opus", "--", "go"])
    );
    assert_eq!(
        argv(Harness::Codex, Start::Resume(U), &opts),
        s(&["codex", "--no-daemon", "resume", U, "--model", "opus"])
    );
    assert_eq!(
        argv(Harness::OpenCode, new(None, Some("go")), &opts),
        s(&["opencode", "--model", "opus", "--prompt=go"])
    );
    assert_eq!(
        argv(Harness::OpenCode, Start::Resume("ses_1"), &opts),
        s(&["opencode", "--session", "ses_1", "--model", "opus"])
    );
}

#[test]
fn resume_argv_table() {
    let opts = Options::default();
    let no_daemon = Options {
        codex_no_daemon: true,
        ..Options::default()
    };
    assert_eq!(
        argv(Harness::Pi, Start::Resume(U), &opts),
        s(&["pi", "--session-id", U])
    );
    assert_eq!(
        argv(Harness::Omp, Start::Resume(U), &opts),
        s(&["omp", "--session-id", U])
    );
    assert_eq!(
        argv(Harness::Claude, Start::Resume(U), &opts),
        s(&["claude", "--resume", U])
    );
    assert_eq!(
        argv(Harness::Codex, Start::Resume(U), &opts),
        s(&["codex", "resume", U])
    );
    assert_eq!(
        argv(Harness::Codex, Start::Resume(U), &no_daemon),
        s(&["codex", "--no-daemon", "resume", U])
    );
    assert_eq!(
        argv(Harness::Codex, Start::Continue, &opts),
        s(&["codex", "resume", "--last"])
    );
    assert_eq!(
        argv(Harness::Codex, Start::Continue, &no_daemon),
        s(&["codex", "--no-daemon", "resume", "--last"])
    );
    assert_eq!(
        argv(Harness::Claude, Start::Continue, &opts),
        s(&["claude", "--continue"])
    );
    assert_eq!(argv(Harness::Pi, Start::Continue, &opts), s(&["pi", "--continue"]));
    assert_eq!(argv(Harness::Omp, Start::Continue, &opts), s(&["omp", "--continue"]));
    assert_eq!(
        argv(Harness::OpenCode, Start::Continue, &opts),
        s(&["opencode", "--continue"])
    );
}

#[test]
fn only_claude_has_subcommands_after_the_end_of_options() {
    assert!(Harness::Claude.operand_commands().contains(&"mcp"));
    for h in [Harness::Codex, Harness::Omp, Harness::Pi, Harness::OpenCode] {
        assert!(h.operand_commands().is_empty(), "{h:?}");
    }
}

#[test]
fn option_and_subcommand_like_prompts_stay_prompts() {
    let opts = Options::default();
    for prompt in ["--help", "--dangerously-skip-permissions", "resume", "-c", "--"] {
        for h in ALL {
            let argv = argv(h, new(Some(U), Some(prompt)), &opts);
            let want = match h {
                // Its operand is a folder.
                Harness::OpenCode => vec![format!("--prompt={prompt}")],
                _ => s(&["--", prompt]),
            };
            assert!(argv.ends_with(&want), "{h:?}: {argv:?}");
        }
    }
}

#[test]
fn no_permission_bypass_flags() {
    const BANNED: [&str; 5] = [
        "--dangerously-skip-permissions",
        "--dangerously-bypass-approvals-and-sandbox",
        "--yolo",
        "--full-auto",
        "--permission-mode",
    ];
    for h in ALL {
        for no_daemon in [false, true] {
            let opts = Options {
                codex_no_daemon: no_daemon,
                ..Options::default()
            };
            let starts = [
                new(Some(U), Some("fix it")),
                new(Some(U), None),
                Start::Resume(U),
                Start::Continue,
            ];
            for start in starts {
                let argv = argv(h, start, &opts);
                assert!(!argv.iter().any(|a| BANNED.contains(&a.as_str())), "{argv:?}");
            }
        }
    }
}

#[test]
fn uuid_v4_sets_version_and_variant_bits() {
    assert_eq!(uuid_v4([0; 16]), "00000000-0000-4000-8000-000000000000");
    assert_eq!(uuid_v4([0xff; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
    let bytes = [
        0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0,
    ];
    assert_eq!(uuid_v4(bytes), "12345678-9abc-4ef0-9234-56789abcdef0");
}

#[test]
fn available_lists_found_harnesses_in_chooser_order() {
    assert_eq!(available(|h| h != Harness::Codex), ["claude", "omp", "pi", "opencode"]);
    assert!(available(|_| false).is_empty());
}

fn injection<'a>(user: Option<&'a str>, project: Option<&'a str>, enabled: bool) -> Option<String> {
    crate::usage::inject::settings(&crate::usage::inject::Inputs {
        enabled,
        exe: "/z/zookeepr",
        windows: false,
        user,
        project,
        local: None,
    })
}

#[test]
fn claude_statusline_injected_when_unset() {
    let json = injection(None, None, true).unwrap();
    assert_eq!(
        json,
        r#"{"statusLine":{"type":"command","command":"/z/zookeepr usage report-claude"}}"#
    );
    let opts = Options {
        settings: Some(&json),
        ..Options::default()
    };
    assert_eq!(
        argv(Harness::Claude, new(Some(U), Some("p")), &opts),
        s(&["claude", "--session-id", U, "--settings", &json, "--", "p"])
    );
}

#[test]
fn claude_statusline_chains_user_scoped_setting() {
    let user = r#"{"statusLine":{"type":"command","command":"echo hi"}}"#;
    let json = injection(Some(user), None, true).unwrap();
    assert!(json.contains("usage report-claude --chain ZWNobyBoaQ=="), "{json}");
    assert_eq!(injection(Some(user), Some(user), true), None);
}

#[test]
fn claude_resume_argv_keeps_statusline() {
    let json = injection(None, None, true).unwrap();
    let opts = Options {
        settings: Some(&json),
        ..Options::default()
    };
    assert_eq!(
        argv(Harness::Claude, Start::Resume(U), &opts),
        s(&["claude", "--resume", U, "--settings", &json])
    );
    assert_eq!(
        argv(Harness::Claude, Start::Continue, &opts),
        s(&["claude", "--continue", "--settings", &json])
    );
    for h in [Harness::Codex, Harness::Omp, Harness::Pi, Harness::OpenCode] {
        assert!(
            !argv(h, Start::Resume(U), &opts).contains(&"--settings".to_owned()),
            "{h:?}"
        );
    }
}

#[test]
fn claude_statusline_respects_switches() {
    assert_eq!(injection(None, None, false), None);
    assert_eq!(
        argv(Harness::Claude, Start::Resume(U), &Options::default()),
        s(&["claude", "--resume", U])
    );
}

#[test]
fn claude_session_file_follows_its_project_store_name() {
    // Agent decisions 2026-12-21, retest 5: the transcript a resume of a spawned Claude Code agent needs.
    let dir = std::path::Path::new("/c");
    let file = |cwd: &str| session_file(Harness::Claude, dir, cwd, U);
    assert_eq!(
        file("/home/u/zk-wt/.tmp/w1"),
        Some(
            dir.join("projects")
                .join("-home-u-zk-wt--tmp-w1")
                .join(format!("{U}.jsonl"))
        )
    );
    assert_eq!(
        file(r"C:\Users\fabro\Desktop"),
        Some(
            dir.join("projects")
                .join("C--Users-fabro-Desktop")
                .join(format!("{U}.jsonl"))
        )
    );
    // One dash per UTF-16 unit, as Claude Code's JavaScript replaces them: `ü` is one, `🦒` two.
    assert_eq!(
        file("/a ü🦒"),
        Some(dir.join("projects").join("-a----").join(format!("{U}.jsonl")))
    );
    let at_most = format!("/{}", "a".repeat(199));
    assert!(file(&at_most).is_some());
    assert_eq!(file(&format!("{at_most}b")), None, "a shortened name is not derived");
    for other in [Harness::Codex, Harness::Omp, Harness::Pi, Harness::OpenCode] {
        assert_eq!(session_file(other, dir, "/w", U), None, "{other:?}");
    }
}

/// D38: `idle` ends a turn of a harness that never says `done`; a program the table does not know is taken by its word.
#[test]
fn a_harness_that_never_says_done_ends_its_turn_idle() {
    let says = [
        None,
        Some("vim"),
        Some("claude-code"),
        Some("oh-my-pi"),
        Some("opencode"),
    ]
    .map(reports_done);
    assert_eq!(says, [true, true, true, true, false]);
}

#[test]
fn facts_the_core_asks_instead_of_naming_a_harness() {
    // Only Claude Code writes a transcript zookeepr can miss; only Codex names its session itself.
    assert_eq!(
        ALL.map(Harness::missing_transcript_is_fresh),
        [true, false, false, false, false]
    );
    // OpenCode's session comes from its hook alone: a `codex resume` that a Codex inside it reports is not its session.
    assert_eq!(
        ALL.map(|h| captures_session(h.key())),
        [false, true, false, false, false]
    );
    assert!(!captures_session("vim"));
    assert_eq!(
        ALL.map(Harness::unrecorded),
        [
            Unrecorded::Fresh,
            Unrecorded::Latest,
            Unrecorded::Invalid,
            Unrecorded::Invalid,
            Unrecorded::Fresh
        ]
    );
    let by_path = ALL.map(|h| typed_argv(h, SessionRef::Path("/s.jsonl")).is_some());
    assert_eq!(by_path, [false, false, true, true, false]);
}

/// What each agent's composer shows at every step of the recorded cases (`user_line` plays them).
#[test]
fn a_composer_is_empty_only_without_text_of_the_users() {
    use zookeepr_testkit::composer::Recording;

    use crate::term::look::{Around, Look};
    let recordings = [
        ("claude", include_str!("../../tests/fixtures/composers/claude.json")),
        ("codex", include_str!("../../tests/fixtures/composers/codex.json")),
        ("omp", include_str!("../../tests/fixtures/composers/omp.json")),
        ("omp", include_str!("../../tests/fixtures/composers/omp_shapes.json")),
        ("pi", include_str!("../../tests/fixtures/composers/pi.json")),
        ("opencode", include_str!("../../tests/fixtures/composers/opencode.json")),
    ];
    for (key, recording) in recordings {
        let composer = Harness::from_key(key).unwrap().spec().composer.unwrap();
        let recording = Recording::parse(recording).unwrap();
        for (n, case) in recording.cases.iter().enumerate() {
            for step in 0..=case.steps.len() {
                let mut vt =
                    zookeepr_vt::Terminal::new(recording.cols, recording.rows, zookeepr_vt::Hooks::new()).unwrap();
                vt.write(&recording.paint(n, step));
                let look = composer(&Around::of(&vt).unwrap());
                let what = format!("{}, {}, step {step}: {look:?}", recording.version, case.name);
                assert_eq!(look == Look::Empty, recording.is_empty(n, step), "{what}");
                if step == case.steps.len() {
                    assert_eq!(look != Look::Empty, case.text, "{what}");
                }
            }
        }
    }
}

/// Without a mark whose colour its hints have, or without colours, nobody can say whose the text behind omp's cursor is.
#[test]
fn a_text_behind_omps_cursor_may_be_a_hint() {
    use crate::term::look::{Around, Look};
    let composer = Harness::Omp.spec().composer.unwrap();
    for (row, status, look) in [
        ("\x1b[38;5;8mnext", " \x1b[38;5;8mπ\x1b[0m · model", Look::Empty),
        ("half", " \x1b[38;5;8mπ\x1b[0m · model", Look::Text),
        ("\x1b[38;5;8mnext", " \x1b[38;5;8m⠙\x1b[0m · model", Look::Hint),
        ("next", " π · model", Look::Hint),
        ("", " model", Look::Empty),
    ] {
        let mut vt = zookeepr_vt::Terminal::new(40, 6, zookeepr_vt::Hooks::new()).unwrap();
        vt.write(format!("❯ {row}\x1b[0m\r\n{status}\x1b[1;3H").as_bytes());
        assert_eq!(composer(&Around::of(&vt).unwrap()), look, "{row:?} {status:?}");
    }
}
