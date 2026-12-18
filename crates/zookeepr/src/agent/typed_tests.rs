use super::*;

const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";

fn file(pid: u32, session: &str, start: Option<&str>) -> String {
    let mut doc = serde_json::json!({"pid": pid, "sessionId": session, "cwd": "/w", "kind": "interactive"});
    if let Some(start) = start {
        doc["procStart"] = start.into();
    }
    doc.to_string()
}

#[test]
fn pid_file_gives_the_session_of_that_process_only() {
    assert_eq!(
        pid_file_session(&file(42, U, Some("958962")), 42, Some(958_962)).as_deref(),
        Some(U)
    );
    // The daemon cannot tell the start (Windows), or Claude did not record it: the pid decides.
    assert_eq!(
        pid_file_session(&file(42, U, Some("958962")), 42, None).as_deref(),
        Some(U)
    );
    assert_eq!(pid_file_session(&file(42, U, None), 42, Some(1)).as_deref(), Some(U));
    assert_eq!(
        pid_file_session(&file(42, U, Some("later")), 42, Some(1)).as_deref(),
        Some(U)
    );
    // A file left by an earlier process whose pid was reused, or another process's file.
    assert_eq!(pid_file_session(&file(42, U, Some("958962")), 42, Some(958_963)), None);
    assert_eq!(pid_file_session(&file(43, U, None), 42, None), None);
}

#[test]
fn pid_file_without_a_canonical_session_is_ignored() {
    for bad in ["x; touch pwned", "../x", &U.to_uppercase(), &U[1..]] {
        assert_eq!(pid_file_session(&file(42, bad, None), 42, None), None, "{bad}");
    }
    for text in [
        "",
        "{",
        "[]",
        r#"{"pid":42}"#,
        &format!(r#"{{"pid":"42","sessionId":"{U}"}}"#),
    ] {
        assert_eq!(pid_file_session(text, 42, None), None, "{text}");
    }
}

fn typed(harness: &str, session: &str) -> TypedAgent {
    TypedAgent {
        harness: harness.to_owned(),
        session_id: session.to_owned(),
    }
}

#[test]
fn record_keeps_the_running_agents_session() {
    const V: &str = "11111111-2222-4333-8444-555555555555";
    let claude = typed("claude", U);
    assert_eq!(
        after(None, Some(Harness::Claude), Some(U.to_owned())),
        Some(claude.clone())
    );
    // A newer session (after `/clear`) replaces the old one.
    assert_eq!(
        after(Some(&claude), Some(Harness::Claude), Some(V.to_owned())),
        Some(typed("claude", V))
    );
    // A failed read keeps what the same harness reported.
    assert_eq!(after(Some(&claude), Some(Harness::Claude), None), Some(claude.clone()));
    assert_eq!(after(None, Some(Harness::Claude), None), None);
    // Another harness in front, or the agent ended: nothing.
    assert_eq!(after(Some(&claude), Some(Harness::Codex), None), None);
    assert_eq!(after(Some(&claude), None, Some(V.to_owned())), None);
}

#[test]
fn syntax_follows_the_shell() {
    assert_eq!(Syntax::of(Some(Kind::Bash), Os::Unix), Syntax::Posix);
    assert_eq!(Syntax::of(Some(Kind::Zsh), Os::Unix), Syntax::Posix);
    assert_eq!(Syntax::of(None, Os::Unix), Syntax::Posix);
    assert_eq!(Syntax::of(Some(Kind::Fish), Os::Unix), Syntax::Fish);
    assert_eq!(Syntax::of(Some(Kind::Pwsh), Os::Unix), Syntax::Pwsh);
    assert_eq!(Syntax::of(Some(Kind::Pwsh), Os::Windows), Syntax::Pwsh);
    assert_eq!(Syntax::of(None, Os::Windows), Syntax::Pwsh);
    assert_eq!(Syntax::of(Some(Kind::Cmd), Os::Windows), Syntax::Cmd);
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn resume_line_quotes_for_each_shell() {
    let simple = argv(&["/home/u/.local/bin/claude", "--resume", U]);
    assert_eq!(
        line(Syntax::Posix, &simple),
        format!("/home/u/.local/bin/claude --resume {U}")
    );
    assert_eq!(
        line(Syntax::Fish, &simple),
        format!("/home/u/.local/bin/claude --resume {U}")
    );
    let odd = argv(&["/h/it's a $dir/claude", "a\\b", ""]);
    assert_eq!(line(Syntax::Posix, &odd), r"'/h/it'\''s a $dir/claude' 'a\b' ''");
    assert_eq!(line(Syntax::Fish, &odd), r"'/h/it\'s a $dir/claude' 'a\\b' ''");
    let win = argv(&[r"C:\Users\o'neil\bin\claude.exe", "--resume", U]);
    assert_eq!(
        line(Syntax::Pwsh, &win),
        format!(r"& 'C:\Users\o''neil\bin\claude.exe' '--resume' '{U}'")
    );
    assert_eq!(line(Syntax::Pwsh, &argv(&["a\u{2019}b"])), "& 'a\u{2019}\u{2019}b'");
    assert_eq!(
        line(Syntax::Cmd, &argv(&[r"C:\Program Files\claude.exe", "--resume", U])),
        format!(r#""C:\Program Files\claude.exe" "--resume" "{U}""#)
    );
}
