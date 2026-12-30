use super::*;
use zookeepr_proto::ids::TerminalId;

const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
const V: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

fn report(harness: &str, id: Option<&str>, path: Option<&str>, seq: u64) -> SessionReport {
    SessionReport {
        terminal: TerminalId::from_u32(1),
        harness: harness.to_owned(),
        session_id: id.map(str::to_owned),
        path: path.map(str::to_owned),
        source: Some("startup".to_owned()),
        options: None,
        seq,
    }
}

fn typed(harness: &str, id: &str, path: Option<&str>, seq: u64) -> TypedAgent {
    TypedAgent {
        options: Vec::new(),
        harness: harness.to_owned(),
        session_id: id.to_owned(),
        path: path.map(str::to_owned),
        seq,
        resumed: false,
    }
}

#[test]
fn only_another_process_starts_up_with_another_session() {
    let from = |harness: &str, id: Option<&str>, source: Option<&str>| SessionReport {
        source: source.map(str::to_owned),
        ..report(harness, id, None, 1)
    };
    let startup = Some("startup");
    assert!(nested(&from("claude", Some(V), startup), U));
    assert!(!nested(&from("claude", Some(U), startup), U), "its own start");
    assert!(!nested(&from("claude", Some(V), Some("clear")), U));
    assert!(!nested(&from("claude", Some(V), None), U));
    assert!(!nested(&from("claude", Some(V), startup), ""), "none is known");
    assert!(!nested(&from("codex", Some(V), startup), U), "it picks its ids itself");
}

#[test]
fn reports_validate_per_harness() {
    let t = "/home/u/.claude/projects/w/s.jsonl";
    assert_eq!(
        validate(&report("claude", Some(U), Some(t), 5)),
        Ok(typed("claude", U, Some(t), 5))
    );
    assert_eq!(
        validate(&report("codex", Some(U), None, 5)),
        Ok(typed("codex", U, None, 5))
    );
    // omp and Pi resume from a session file alone, or from a plain id.
    let file = "/home/u/.omp/agent/sessions/w/s.jsonl";
    assert_eq!(
        validate(&report("omp", None, Some(file), 1)),
        Ok(typed("omp", "", Some(file), 1))
    );
    assert_eq!(
        validate(&report("pi", Some("a1b2c3"), None, 1)),
        Ok(typed("pi", "a1b2c3", None, 1))
    );
    let refused = [
        (report("vim", Some(U), None, 1), Refused::UnknownHarness),
        (report("claude", Some("U"), None, 1), Refused::BadSession),
        (report("claude", Some(&U.to_uppercase()), None, 1), Refused::BadSession),
        // Claude Code and Codex resume by id only.
        (report("claude", None, Some(t), 1), Refused::BadSession),
        (report("codex", Some(""), None, 1), Refused::BadSession),
        (report("omp", None, None, 1), Refused::BadSession),
        (report("pi", Some("-rf"), None, 1), Refused::BadSession),
        (report("pi", Some("a b"), None, 1), Refused::BadSession),
        (report("pi", Some(&"a".repeat(129)), None, 1), Refused::BadSession),
        (report("omp", None, Some("relative/s.jsonl"), 1), Refused::BadPath),
        (report("omp", None, Some("/a/../etc/s.jsonl"), 1), Refused::BadPath),
        (report("omp", None, Some("/a/s\n.jsonl"), 1), Refused::BadPath),
        (
            report("claude", Some(U), Some(&format!("/{}", "a".repeat(4096))), 1),
            Refused::BadPath,
        ),
    ];
    for (report, why) in refused {
        assert_eq!(validate(&report), Err(why), "{report:?}");
    }
    assert!(validate(&report("pi", Some(&"a".repeat(128)), None, 1)).is_ok());
}

#[test]
fn windows_paths_are_absolute_too() {
    for path in [
        r"C:\Users\u\.claude\projects\s.jsonl",
        "c:/u/s.jsonl",
        r"\\srv\share\s.jsonl",
    ] {
        assert!(clean_path(path), "{path}");
    }
    for path in ["C:", "C:rel", r"C:\a\..\b", "", "1:/x"] {
        assert!(!clean_path(path), "{path}");
    }
}

#[test]
fn a_new_session_replaces_the_record_and_a_stale_one_is_refused() {
    let current = typed("claude", U, None, 10);
    // `/clear` or a fork: another session, newer.
    assert_eq!(
        accept(Some(&current), typed("claude", V, None, 11), None),
        Ok(typed("claude", V, None, 11))
    );
    assert_eq!(
        accept(Some(&current), typed("claude", V, None, 10), None),
        Err(Refused::Stale)
    );
    assert_eq!(
        accept(Some(&current), typed("claude", V, None, 9), None),
        Err(Refused::Stale)
    );
    assert_eq!(
        accept(None, typed("codex", V, None, 1), Some(Vec::new())),
        Ok(typed("codex", V, None, 1))
    );
}

#[test]
fn the_resumed_mark_survives_only_the_same_session() {
    let resumed = TypedAgent {
        resumed: true,
        ..typed("claude", U, None, 10)
    };
    let again = accept(Some(&resumed), typed("claude", U, None, 11), None).unwrap();
    assert!(again.resumed, "the resumed agent reports its own session again");
    assert!(
        !accept(Some(&resumed), typed("claude", V, None, 11), None)
            .unwrap()
            .resumed
    );
    assert!(
        !accept(Some(&resumed), typed("codex", U, None, 11), None)
            .unwrap()
            .resumed
    );
    assert!(
        !accept(Some(&resumed), typed("claude", U, Some("/t.jsonl"), 11), None)
            .unwrap()
            .resumed
    );
    assert!(!accept(None, typed("claude", U, None, 1), None).unwrap().resumed);
}

fn resume(typed: &TypedAgent) -> Option<(Harness, Vec<String>, Option<&str>)> {
    resume_argv(typed, &|_| true)
}

#[test]
fn resume_argv_comes_from_the_table() {
    let s = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let t = "/t/s.jsonl";
    assert_eq!(
        resume(&typed("claude", U, Some(t), 1)),
        Some((Harness::Claude, s(&["claude", "--resume", U]), Some(t)))
    );
    assert_eq!(
        resume(&typed("codex", U, None, 1)),
        Some((Harness::Codex, s(&["codex", "resume", U]), None))
    );
    assert_eq!(
        resume(&typed("omp", "abc", Some(t), 1)),
        Some((Harness::Omp, s(&["omp", "--resume=/t/s.jsonl"]), Some(t)))
    );
    assert_eq!(
        resume(&typed("omp", "abc", None, 1)),
        Some((Harness::Omp, s(&["omp", "--resume=abc"]), None))
    );
    assert_eq!(
        resume(&typed("pi", "", Some(t), 1)),
        Some((Harness::Pi, s(&["pi", "--session", t]), Some(t)))
    );
    // Validated again: a record edited on disk launches nothing.
    for bad in [
        typed("claude", "x", None, 1),
        typed("claude", "", Some(t), 1),
        typed("pi", "-x", None, 1),
        typed("pi", "", Some("rel"), 1),
        typed("vim", U, None, 1),
    ] {
        assert_eq!(resume(&bad), None, "{bad:?}");
    }
    // An unclean path is ignored, the id still resumes.
    assert_eq!(
        resume(&typed("claude", U, Some("rel"), 1)),
        Some((Harness::Claude, s(&["claude", "--resume", U]), None))
    );
}

#[test]
fn the_options_follow_the_table_argv_and_are_filtered_again() {
    // AC-RESUME-44
    let held = TypedAgent {
        // As a record edited on disk could hold them: only what the table lists comes back.
        options: [
            "--model",
            "opus",
            "--continue",
            "--add-dir",
            "/gone",
            "--mcp-config",
            "x",
        ]
        .map(str::to_owned)
        .to_vec(),
        ..typed("claude", U, None, 1)
    };
    let (_, argv, _) = resume_argv(&held, &|folder| folder != "/gone").unwrap();
    assert_eq!(argv, ["claude", "--resume", U, "--model", "opus"]);
}

/// The options of the reporting process replace the held ones; where it was not found, those of the same harness stay.
#[test]
fn the_options_are_those_of_the_reporting_process() {
    let with = |options: &[&str], seq| TypedAgent {
        options: options.iter().map(|word| (*word).to_owned()).collect(),
        ..typed("claude", U, None, seq)
    };
    let held = with(&["--model", "a"], 1);
    let options = |found: Option<&[&str]>, new| {
        let found = found.map(|words| words.iter().map(|word| (*word).to_owned()).collect());
        accept(Some(&held), new, found).unwrap().options
    };
    assert_eq!(options(None, typed("claude", V, None, 2)), held.options);
    // What another process told of itself is no longer all there is to know.
    let told = TypedAgent {
        options: options::told(held.options.clone()),
        ..held.clone()
    };
    let after = accept(Some(&told), typed("claude", V, None, 2), None).unwrap();
    assert_eq!(after.options, options::unknown(held.options.clone()));
    let (_, argv, _) = resume_argv(&after, &|_| true).unwrap();
    assert_eq!(
        argv,
        ["claude", "--resume", V, "--model", "a"],
        "what is known comes back"
    );
    assert_eq!(
        options(Some(&["--model", "b"]), typed("claude", V, None, 2)),
        ["--model", "b"]
    );
    assert!(
        options(Some(&[]), typed("claude", V, None, 2)).is_empty(),
        "started again without any"
    );
    let nobody_knows = options::unknown(Vec::new());
    assert_eq!(
        options(None, typed("codex", V, None, 2)),
        nobody_knows,
        "another harness has its own"
    );
    let first = accept(None, typed("claude", U, None, 1), None).unwrap();
    assert_eq!(first.options, nobody_knows, "none is not the same as not known");
    let read = accept(Some(&first), typed("claude", U, None, 2), Some(Vec::new())).unwrap();
    assert!(read.options.is_empty());
}

#[test]
fn refusals_say_why() {
    let all = [
        Refused::UnknownHarness,
        Refused::BadSession,
        Refused::BadPath,
        Refused::Stale,
    ];
    let messages: std::collections::HashSet<_> = all.iter().map(|r| r.message()).collect();
    assert_eq!(messages.len(), all.len());
    assert!(Refused::Stale.message().contains("newer"));
}
