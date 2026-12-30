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
        let taken = Taken::take(&mut stored, &rec, &["sh".to_owned()], (80, 24), runs, 9).expect("taken");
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
