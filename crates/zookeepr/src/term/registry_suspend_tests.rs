//! What an update may end ([`Terminals::suspend`]): decided on the terminal's own facts at the moment of its end, so an
//! agent whose shell could not start it again, or whose session changed since it was looked at, is left running.

#[cfg(target_os = "linux")]
use zookeepr_proto::agent::SessionReport;
#[cfg(target_os = "linux")]
use zookeepr_proto::model::Word;

use super::*;
#[cfg(unix)]
use crate::term::control::Ends;

const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";

/// The hook of the agent typed into `id` names its session.
#[cfg(target_os = "linux")]
fn reported(f: &Fixture, id: &TerminalId, session: &str, seq: u64) {
    let report = serde_json::from_value::<SessionReport>(serde_json::json!({
        "terminal": id, "harness": "codex", "session_id": session, "seq": seq
    }));
    f.terms.typed_report(&report.expect("a report")).expect("taken");
}

#[cfg(target_os = "linux")]
#[test]
fn only_an_agent_that_returns_and_has_rested_is_ended() {
    let f = fixture(Vec::new(), None);
    let settings = Settings {
        shell: "/bin/sh".to_owned(),
        ..Settings::default()
    };
    let new = f.terms.create(TerminalNew::default(), Creator::App, &settings, None);
    let id = new.expect("spawned").id;
    let sessions = || {
        let bodies = lock(&f.events.bodies);
        let told = bodies.iter().filter_map(|body| match body {
            EventBody::Upsert { value, .. } => value["sessions"].as_u64(),
            _ => None,
        });
        told.collect::<Vec<_>>()
    };
    assert!(sessions().is_empty());
    reported(&f, &id, "0150dfa9-cfda-469c-aca4-03b1d25b2a8f", 1);
    reported(&f, &id, "0150dfa9-cfda-469c-aca4-03b1d25b2a8f", 2);
    assert_eq!(sessions(), [1], "told once");
    reported(&f, &id, U, 3);
    assert_eq!(sessions(), [1, 2], "another session");
    let tell = |word| {
        let entry = f.terms.find(&id).expect("there");
        lock(&entry.info).status = AgentStatus {
            word: Some(word),
            app: Some("codex".to_owned()),
            seq: 1,
            since_ms: 1_000,
            ..AgentStatus::default()
        };
    };
    let wall = |ms| f.events.wall.store(ms, Ordering::Release);
    let refused = |rested: bool, returns: bool| {
        let queued = std::cell::Cell::new(false);
        let result = f
            .terms
            .suspend(&id, Ends::Rested(5_000), || returns, || queued.set(true));
        assert_eq!((queued.get(), f.recs()[0].state.clone()), (false, TermState::Running));
        assert!(f.terms.is_live(&id), "rested {rested}, returns {returns}");
        result.expect_err("refused").code
    };
    tell(Word::Working);
    wall(100_000);
    assert_eq!(refused(true, true), ErrorCode::Busy);
    tell(Word::Idle);
    wall(5_999);
    assert_eq!(refused(false, true), ErrorCode::Busy);
    wall(6_000);
    assert_eq!(refused(true, false), ErrorCode::Conflict);
    // It goes on as before: what it reports is taken.
    reported(&f, &id, U, 4);

    // Its session is asked about as it is when it ends: nothing it reports can come in between.
    let seen = std::cell::RefCell::new(None);
    let returns = || {
        *seen.borrow_mut() = f.recs()[0].typed_agent.clone();
        true
    };
    f.terms
        .suspend(&id, Ends::Rested(5_000), returns, || {})
        .expect("ended");
    let rec = f.recs().remove(0);
    assert_eq!((rec.state, rec.typed_agent), (TermState::Pending, seen.into_inner()));
}

/// AC-RESUME-40: the record of an agent tab holds the session it shows once it has left its own, from its own agent alone.
#[cfg(target_os = "linux")]
#[test]
fn an_agent_tab_notes_another_session_than_its_own() {
    const V: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";
    let f = fixture(Vec::new(), None);
    let spawn = |harness: &str| {
        let params = TerminalNew {
            argv: ["sleep", "1000"].map(str::to_owned).to_vec(),
            ..TerminalNew::default()
        };
        let kind = TermKind::Agent {
            harness: harness.to_owned(),
            session_id: U.to_owned(),
        };
        let new = f
            .terms
            .create_agent(params, kind, false, Creator::App, &Settings::default(), None);
        new.expect("spawned").id
    };
    let says = |id: &TerminalId, harness: &str, session: &str, seq: u64, source: &str| {
        let report = serde_json::json!({
            "terminal": id, "harness": harness, "session_id": session, "seq": seq, "source": source,
        });
        f.terms.typed_report(&serde_json::from_value(report).expect("a report"))
    };
    let report = |id: &TerminalId, harness: &str, session: &str, seq: u64| says(id, harness, session, seq, "resume");
    let shows = |id: &TerminalId| {
        let rec = f.recs().into_iter().find(|rec| rec.id == *id).expect("there");
        let sessions = f.terms.current(id).expect("there").sessions;
        (rec.typed_agent.map(|typed| typed.session_id), sessions)
    };
    let id = spawn("claude");
    let session = |id: &str| Some(id.to_owned());
    for (named, seq, want) in [(U, 1, (None, 1)), (V, 2, (session(V), 2)), (U, 4, (session(U), 3))] {
        report(&id, "claude", named, seq).expect("taken");
        assert_eq!(shows(&id), want);
    }
    let refused = |done: Result<(), ErrorBody>| done.expect_err("refused").code;
    assert_eq!(
        refused(report(&id, "codex", V, 5)),
        ErrorCode::NotRunning,
        "another program's"
    );
    assert_eq!(
        refused(report(&id, "claude", V, 3)),
        ErrorCode::BadRequest,
        "a late one"
    );
    assert_eq!(
        refused(says(&id, "claude", V, 5, "startup")),
        ErrorCode::BadRequest,
        "of a `claude -p` it runs"
    );
    assert_eq!(shows(&id), (session(U), 3));
    let pi = spawn("pi");
    report(&pi, "pi", "a1", 1).expect("taken");
    // Codex names its sessions itself, the first one too.
    let codex = spawn("codex");
    says(&codex, "codex", V, 1, "startup").expect("taken");
    assert_eq!((shows(&pi), shows(&codex)), ((session("a1"), 2), (session(V), 2)));
}

/// A typed agent comes back only through a shell that can run the resume helper.
#[test]
fn a_shell_that_cannot_start_an_agent_runs_none() {
    let mut f = fixture(Vec::new(), None);
    let settings = |shell: &str| Settings {
        shell: shell.to_owned(),
        ..Settings::default()
    };
    let argv = ["codex".to_owned(), "resume".to_owned(), U.to_owned()];
    let known = if cfg!(windows) {
        r"C:\Windows\System32\cmd.exe"
    } else {
        "/bin/sh"
    };
    assert!(
        !f.terms.runs_inside(&argv, "/w", &settings(known)),
        "a server that resumes none"
    );
    let helper = |helper: &str| {
        Some(crate::term::Relaunch {
            dir: std::env::temp_dir(),
            helper: PathBuf::from(helper),
        })
    };
    f.terms.facts.resume = helper(if cfg!(windows) {
        r"C:\z\zookeepr.exe"
    } else {
        "/z/zookeepr"
    });
    assert!(f.terms.runs_inside(&argv, "/w", &settings(known)));
    let long = vec!["codex".to_owned(); 65];
    for bad in [&["codex\u{7}".to_owned()][..], &[], &long] {
        assert!(
            !f.terms.runs_inside(bad, "/w", &settings(known)),
            "the helper refuses {} words",
            bad.len()
        );
    }
    assert!(!f.terms.runs_inside(&argv, "/w", &settings("/nonexistent/shell")));
    if cfg!(windows) {
        // A shell zookeepr does not know, and a helper cmd cannot name.
        assert!(
            !f.terms
                .runs_inside(&argv, "/w", &settings(r"C:\Windows\System32\where.exe"))
        );
        f.terms.facts.resume = helper(r"C:\a&b\zookeepr.exe");
        assert!(!f.terms.runs_inside(&argv, "/w", &settings(known)));
    }
}
