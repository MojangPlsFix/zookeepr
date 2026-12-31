//! A resume's start that does not spawn its program, local or held: the record is again what it was, but for what
//! a stop or a close that landed meanwhile wrote.

use std::os::unix::fs::PermissionsExt;

use zookeepr_proto::layout::{Env, Inputs, Platform, resolve};
use zookeepr_proto::model::{Retry, TypedAgent, Word};

use super::*;

/// An executable whose interpreter is missing: it resolves, then its spawn fails.
struct Broken(PathBuf);

impl Broken {
    fn new(name: &str) -> Broken {
        let path = std::env::temp_dir().join(format!("zk-broken-{}-{name}", std::process::id()));
        std::fs::write(&path, "#!/nonexistent/interpreter\n").expect("written");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
        Broken(path)
    }
}

impl Drop for Broken {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A lost shell with every field a start overwrites set to something a start would not write.
fn lost_shell() -> TerminalRec {
    let mut rec = earlier(1, TermKind::Shell, &["/bin/old", "-l"], TermState::Pending);
    rec.size = (101, 33);
    rec.pid_start = Some((u32::MAX, 7));
    rec.retry = Some(Retry {
        failures: 2,
        next_at_ms: 5,
        eligible: true,
    });
    rec.status = AgentStatus {
        word: Some(Word::Done),
        app: Some("codex".to_owned()),
        completion_gen: 1,
        seq: 3,
        ..AgentStatus::default()
    };
    rec.typed_agent = Some(TypedAgent {
        options: Vec::new(),
        harness: "codex".to_owned(),
        session_id: "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c".to_owned(),
        path: None,
        seq: 1,
        resumed: false,
    });
    rec
}

/// Resumes `stored` as the resume engine does (its hand-typed agent marked as just relaunched), running `program`.
fn fail_to_resume(f: &Fixture, stored: &TerminalRec, program: &Path) -> ErrorBody {
    let mut decided = stored.clone();
    decided.retry = None;
    decided.session_ambiguous = true;
    if let Some(typed) = &mut decided.typed_agent {
        typed.resumed = true;
    }
    let params = TerminalNew {
        cwd: Some(std::env::temp_dir().to_string_lossy().into_owned()),
        argv: vec![program.to_string_lossy().into_owned()],
        cols: Some(80),
        rows: Some(24),
        ..TerminalNew::default()
    };
    f.terms
        .respawn(
            decided,
            params,
            None,
            super::Resumed::default(),
            &Settings::default(),
            None,
        )
        .expect_err("the program cannot start")
}

/// Holders whose run directory is missing: no holder starts, so a held spawn fails.
fn no_holder() -> Arc<Holders> {
    let mut env = Env::new();
    env.insert("ZOOKEEPR_HOME", "/nonexistent/zk-resume-tests");
    let layout = resolve(&Inputs {
        platform: Platform::Linux,
        env: &env,
        cwd: "/",
        facts: &crate::layout::RealFacts::new(),
    })
    .expect("layout");
    Holders::new(layout, "test".to_owned())
}

#[test]
fn a_failed_resume_leaves_the_record_as_it_was() {
    let broken = Broken::new("as-it-was");
    for held in [false, true] {
        let before = lost_shell();
        let f = fixture(vec![before.clone()], None);
        if held {
            f.terms.set_holders(no_holder());
        }
        assert_eq!(fail_to_resume(&f, &before, &broken.0).code, ErrorCode::SpawnFailed);
        assert_eq!(f.recs(), [before], "held: {held}");
        assert!(!f.terms.is_live(&TerminalId::from_u32(1)));
        assert_eq!(f.terms.running.load(Ordering::Acquire), 0);
    }
}

/// Runs `change` on the records after the resume's write and before its undo.
fn meanwhile(f: &Fixture, change: fn(&mut Vec<TerminalRec>)) {
    let book = Arc::clone(&f.book);
    *lock(&f.book.before_update) = Some(Box::new(move || {
        let later = Arc::clone(&book);
        *lock(&book.before_update) = Some(Box::new(move || change(&mut lock(&later.recs))));
    }));
}

#[test]
fn a_stop_or_close_during_a_failing_resume_wins() {
    let broken = Broken::new("stop-or-close");
    let before = lost_shell();
    let f = fixture(vec![before.clone()], None);
    meanwhile(&f, |recs| {
        recs[0].state = TermState::Exited { code: None };
        recs[0].retry = None;
    });
    fail_to_resume(&f, &before, &broken.0);
    let stopped = TerminalRec {
        state: TermState::Exited { code: None },
        retry: None,
        ..before.clone()
    };
    assert_eq!(f.recs(), [stopped], "the stop stays; the rest is restored");

    let f = fixture(vec![before.clone()], None);
    meanwhile(&f, Vec::clear);
    fail_to_resume(&f, &before, &broken.0);
    assert!(f.recs().is_empty(), "the close stays");
}

/// AC-TABS-23, AC-CLI-65, AC-CLI-67, AC-CLI-68: what the user says of a tab while its program starts again
/// (`Restart agent`, a resume) is what the list and the apps have afterwards, not only the record.
#[test]
fn what_is_said_of_a_tab_while_it_starts_stays() {
    use zookeepr_proto::terminal::TerminalUpdate;
    let f = fixture(Vec::new(), None);
    let first = create(&f, &["sh", "-c", "exit 3"]).expect("created");
    wait_until("the exit", || !f.terms.is_live(&first.id));
    let rec = f.recs()[0].clone();
    let elsewhere = EnvPath("/elsewhere".to_owned());
    let (begin, begun) = std::sync::mpsc::channel();
    // The second write comes after the start took the record and before its tab is listed.
    let book = Arc::clone(&f.book);
    *lock(&f.book.before_update) = Some(Box::new(move || {
        let named = Arc::clone(&book);
        *lock(&book.before_update) = Some(Box::new(move || {
            begin.send(()).expect("somebody waits");
            wait_until("the pin on the record", || lock(&named.recs)[0].pinned);
            // Time to show it, for one that does not wait for the start.
            std::thread::sleep(Duration::from_millis(100));
        }));
    }));
    std::thread::scope(|scope| {
        let (f, first, elsewhere) = (&f, &first, &elsewhere);
        let said = scope.spawn(move || {
            begun.recv().expect("the start");
            let update = TerminalUpdate {
                id: first.id.clone(),
                title: Some("Mine".to_owned()),
                pinned: Some(true),
                ..serde_json::from_value(serde_json::json!({"id": first.id})).expect("params")
            };
            f.terms.update(&update, None).expect("updated");
            f.terms.move_to_worktree(&first.id, elsewhere).expect("moved");
        });
        f.terms
            .respawn(
                rec,
                TerminalNew {
                    argv: vec!["sleep".to_owned(), "30".to_owned()],
                    ..TerminalNew::default()
                },
                None,
                super::Resumed::default(),
                &Settings::default(),
                None,
            )
            .expect("started");
        said.join().expect("said");
    });
    let shown = |tab: &serde_json::Value| ["title", "pinned", "worktree", "running"].map(|key| tab[key].clone());
    let want = serde_json::json!(["Mine", true, "/elsewhere", true]);
    let listed = serde_json::to_value(&f.terms.list()[0]).expect("a row");
    assert_eq!(serde_json::json!(shown(&listed)), want);
    let told = lock(&f.events.bodies);
    let last = told.iter().rev().find_map(|body| match body {
        EventBody::Upsert { value, .. } if value["id"] == first.id.as_str() => Some(shown(value)),
        _ => None,
    });
    assert_eq!(serde_json::json!(last), want);
    drop(told);
    f.terms.close(&target(&first.id)).expect("closed");
}

/// A start writes what its program begins with (AC-RESUME-30): a plain shell drops the status its last run's program
/// reported; an agent keeps its turn, and a shell whose agent comes back a result nobody has seen.
#[test]
fn a_start_drops_a_plain_shells_status_only() {
    for (runs, seen, word) in [
        (Runs::Shell, false, None),
        (Runs::Inside, false, Some(Word::Done)),
        (Runs::Inside, true, None),
        (Runs::Agent, true, Some(Word::Done)),
    ] {
        let mut rec = lost_shell();
        rec.status.completion_gen = 1;
        rec.status.seen_gen = u32::from(seen);
        let mut stored = rec.clone();
        let taken = Taken::take(
            &mut stored,
            &rec,
            (&["sh".to_owned()], &Default::default()),
            (80, 24),
            runs,
            9,
        )
        .expect("taken");
        assert_eq!(stored.status.word, word, "{runs:?}, seen: {seen}");
        assert_eq!(taken.after, stored);
    }
}

/// AC-RESUME-30: a shell that was to bring its agent back but starts alone, its launch file not written, keeps no result
/// of it; one that brings it back does.
#[test]
fn a_shell_that_falls_back_keeps_no_unseen_result() {
    let dir = std::env::temp_dir().join(format!("zk-relaunch-{}", std::process::id()));
    // Below a file: refused to root as well.
    let refused = PathBuf::from("/dev/null/zk-relaunch");
    for (dir, word) in [(refused, None), (dir.clone(), Some(Word::Done))] {
        let before = lost_shell();
        let mut f = fixture(vec![before.clone()], None);
        f.terms.facts.resume = Some(crate::term::Relaunch {
            dir,
            helper: PathBuf::from("/bin/true"),
        });
        let params = TerminalNew {
            cwd: Some(std::env::temp_dir().to_string_lossy().into_owned()),
            ..TerminalNew::default()
        };
        let run = super::Resumed {
            inside: Some((None, vec!["codex".to_owned()])),
            reported: false,
            folders: None,
        };
        let settings = Settings {
            shell: "/bin/bash".to_owned(),
            ..Settings::default()
        };
        let shell = f.terms.respawn(before, params, None, run, &settings, None);
        assert_eq!(f.recs()[0].status.word, word);
        let shell = shell.expect("the shell starts");
        f.terms.close(&target(&shell.id)).expect("closed");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the user changed of a tab while its resume waited shows from the start.
#[cfg(target_os = "linux")]
#[test]
fn a_resumed_tab_shows_what_was_changed_while_it_waited() {
    let f = fixture(vec![earlier(1, TermKind::Shell, &["sh"], TermState::Pending)], None);
    let decided = f.recs()[0].clone();
    {
        let rec = &mut lock(&f.book.recs)[0];
        rec.pinned = true;
        rec.title_user = Some("mine".to_owned());
        rec.worktree = EnvPath("/moved".to_owned());
        rec.style.color = Some("red".to_owned());
    }
    let resumed = super::respawn(&f, decided).expect("resumed");
    assert_eq!(
        (resumed.pinned, resumed.title.as_str(), resumed.worktree.as_str()),
        (true, "mine", "/moved")
    );
    assert_eq!(resumed.style.color.as_deref(), Some("red"));
    f.terms.close(&target(&resumed.id)).expect("closed");
}

/// AC-RESUME-51: the agent of a terminal that comes back may name its session while the start still writes its record, and is
/// heard. Its hook reports once, so its options stayed unknown.
#[test]
fn a_report_during_the_start_is_heard() {
    let mut stored = lost_shell();
    stored.pid_start = None;
    let f = Arc::new(fixture(vec![stored.clone()], None));
    let report = serde_json::from_value::<zookeepr_proto::agent::SessionReport>(serde_json::json!({
        "terminal": stored.id, "harness": "codex", "session_id": "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c", "seq": 9
    }))
    .expect("a report");
    let (tell, told) = std::sync::mpsc::channel();
    let told = Arc::new(Mutex::new(told));
    *lock(&f.book.before_update) = Some(Box::new({
        let (reporter, told) = (Arc::clone(&f), Arc::clone(&told));
        move || {
            std::thread::spawn(move || tell.send(reporter.terms.typed_report(&report)));
            // Refused at once, or waiting for the start to end.
            let early = lock(&told).recv_timeout(std::time::Duration::from_millis(200));
            assert!(early.is_err(), "answered before the terminal was there: {early:?}");
        }
    }));
    let params = TerminalNew {
        cwd: Some(std::env::temp_dir().to_string_lossy().into_owned()),
        ..TerminalNew::default()
    };
    let settings = Settings {
        shell: "/bin/sh".to_owned(),
        ..Settings::default()
    };
    let run = super::Resumed::default();
    f.terms
        .respawn(stored.clone(), params, None, run, &settings, None)
        .expect("started");
    let answer = lock(&told).recv_timeout(std::time::Duration::from_secs(10));
    answer.expect("answered").expect("taken");
    assert_eq!(f.recs()[0].typed_agent.as_ref().map(|typed| typed.seq), Some(9));
    f.terms.close(&target(&stored.id)).expect("closed");
}
