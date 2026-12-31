//! Unit tests of the registry's records (M1.D7: written before the program starts, ended before the end is
//! announced, forgotten on close; earlier runs listed until closed) and of `foreground` on a real PTY (M1.U14).

#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

use zookeepr_proto::model::{EnvId, TermId};
use zookeepr_proto::msg::TerminalTarget;
use zookeepr_proto::terminal::TerminalUpdate;
use zookeepr_proto::variables::Place;

use super::*;
use crate::core::lifecycle::STOPPED_BY_USER;
#[cfg(target_os = "linux")]
use crate::term::ExitWait;

/// What the fake records and host saw, in order.
type Log = Arc<Mutex<Vec<String>>>;

/// Runs before the next record update.
type Hook = Box<dyn FnOnce() + Send>;

struct Book {
    recs: Mutex<Vec<TerminalRec>>,
    log: Log,
    /// `add` refuses with this.
    refuse: Option<ErrorBody>,
    before_update: Mutex<Option<Hook>>,
    before_remove: Mutex<Option<Hook>>,
}

impl Records for Book {
    fn terminals(&self) -> Vec<TerminalRec> {
        lock(&self.recs).clone()
    }

    fn update_all(&self, change: &mut dyn FnMut(&mut TerminalRec) -> bool) -> Result<(), ErrorBody> {
        lock(&self.recs).iter_mut().for_each(|rec| _ = change(rec));
        Ok(())
    }

    fn add(&self, rec: TerminalRec) -> Result<EnvPath, ErrorBody> {
        if let Some(err) = &self.refuse {
            return Err(err.clone());
        }
        lock(&self.log).push("add".to_owned());
        let worktree = rec.worktree.clone();
        lock(&self.recs).push(rec);
        Ok(worktree)
    }

    fn place(&self, folder: &str) -> Place {
        Place {
            project: None,
            worktree: Some(folder.to_owned()),
        }
    }

    fn remove(&self, id: &TermId) -> Result<(), ErrorBody> {
        let hook = lock(&self.before_remove).take();
        if let Some(hook) = hook {
            hook();
        }
        let mut recs = lock(&self.recs);
        let at = recs.iter().position(|rec| rec.id == *id).ok_or_else(|| not_found(id))?;
        recs.remove(at);
        lock(&self.log).push("remove".to_owned());
        Ok(())
    }

    fn close(&self, id: &TermId, _: u64) -> Result<(), ErrorBody> {
        self.remove(id)
    }

    fn end(&self, id: &TermId, state: TermState) -> Result<(), ErrorBody> {
        lock(&self.log).push(format!("end {state:?}"));
        for rec in lock(&self.recs).iter_mut() {
            if rec.id == *id && rec.state == TermState::Running {
                rec.state = state.clone();
            }
        }
        Ok(())
    }

    fn update(&self, id: &TermId, change: &mut dyn FnMut(&mut TerminalRec)) -> Result<(), ErrorBody> {
        let hook = lock(&self.before_update).take();
        if let Some(hook) = hook {
            hook();
        }
        let mut recs = lock(&self.recs);
        let rec = recs.iter_mut().find(|rec| rec.id == *id).ok_or_else(|| not_found(id))?;
        change(rec);
        Ok(())
    }

    fn set_cwd(&self, id: &TermId, cwd: &str) {
        for rec in lock(&self.recs).iter_mut().filter(|rec| rec.id == *id) {
            rec.last_cwd = Some(EnvPath(cwd.to_owned()));
        }
    }

    fn command_finished(&self, id: &TermId) {
        lock(&self.log).push(format!("command finished {id}"));
    }

    fn set_title(&self, id: &TermId, title: Option<&str>) -> Result<(), ErrorBody> {
        lock(&self.log).push(format!("title {title:?}"));
        for rec in lock(&self.recs).iter_mut().filter(|rec| rec.id == *id) {
            rec.title_user = title.map(str::to_owned);
        }
        Ok(())
    }

    fn move_to(&self, id: &TermId, order: usize) -> Result<(), ErrorBody> {
        lock(&self.log).push(format!("move {id} {order}"));
        Ok(())
    }

    fn move_to_worktree(&self, id: &TermId, worktree: &EnvPath) -> Result<(), ErrorBody> {
        for rec in lock(&self.recs).iter_mut().filter(|rec| rec.id == *id) {
            rec.worktree.clone_from(worktree);
        }
        Ok(())
    }

    fn set_status(&self, id: &TermId, status: &AgentStatus) {
        for rec in lock(&self.recs).iter_mut().filter(|rec| rec.id == *id) {
            rec.status = status.clone();
        }
    }

    fn set_session(&self, id: &TermId, session: &str) {
        lock(&self.log).push(format!("session {id} {session}"));
    }
}

struct Events {
    log: Log,
    bodies: Mutex<Vec<EventBody>>,
    /// The latest flush a session asked for.
    flush: Mutex<Option<Instant>>,
    /// The daemon's wall clock, ms.
    wall: std::sync::atomic::AtomicU64,
}

impl Host for Events {
    fn publish(&self, body: &EventBody) {
        let line = match body {
            EventBody::Upsert { value, .. } => format!("upsert running={}", value["running"]),
            EventBody::Remove { id, .. } => format!("remove event {id}"),
            _ => "other".to_owned(),
        };
        lock(&self.log).push(line);
        lock(&self.bodies).push(body.clone());
    }

    fn to_apps(&self, body: &EventBody) -> bool {
        self.publish(body);
        true
    }

    fn to_current_app(&self, body: &EventBody) {
        self.publish(body);
    }

    fn set_live(&self, _running: &std::sync::atomic::AtomicU32) {}

    fn flush_at(&self, _key: u64, at: Instant) {
        *lock(&self.flush) = Some(at);
    }

    fn wall_ms(&self) -> u64 {
        self.wall.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn watched(&self, _terminal: &TerminalId) -> bool {
        false
    }
}

struct Fixture {
    terms: Terminals,
    book: Arc<Book>,
    events: Arc<Events>,
    log: Log,
}

fn fixture(recs: Vec<TerminalRec>, refuse: Option<ErrorBody>) -> Fixture {
    let log = Log::default();
    let book = Arc::new(Book {
        recs: Mutex::new(recs),
        log: Arc::clone(&log),
        refuse,
        before_update: Mutex::default(),
        before_remove: Mutex::default(),
    });
    let events = Arc::new(Events {
        log: Arc::clone(&log),
        bodies: Mutex::default(),
        flush: Mutex::default(),
        wall: std::sync::atomic::AtomicU64::new(1_000),
    });
    let facts = Facts {
        env: EnvId::Native,
        home: std::env::temp_dir(),
        socket: PathBuf::from("/nonexistent/core.sock"),
        bin_dir: PathBuf::new(),
        shell_dir: None,
        probe: None,
        persistence: zookeepr_proto::handshake::Persistence::Durable.into(),
        resume: None,
        files: Some(files::files_root()),
    };
    let terms = Terminals::new(
        Arc::clone(&events) as Arc<dyn Host>,
        facts,
        Arc::clone(&book) as Arc<dyn Records>,
    );
    Fixture {
        terms,
        book,
        events,
        log,
    }
}

impl Fixture {
    fn log(&self) -> Vec<String> {
        lock(&self.log).clone()
    }

    fn recs(&self) -> Vec<TerminalRec> {
        lock(&self.book.recs).clone()
    }
}

#[cfg(any(target_os = "linux", windows))]
fn create(f: &Fixture, argv: &[&str]) -> Result<TerminalInfo, ErrorBody> {
    let params = TerminalNew {
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        title: Some("job".to_owned()),
        ..TerminalNew::default()
    };
    f.terms.create(params, Creator::App, &Settings::default(), None)
}

#[cfg(target_os = "linux")]
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn target(id: &TerminalId) -> TerminalTarget {
    TerminalTarget { id: id.clone() }
}

/// `terminal.new` with the app's grid: the program starts at that size (its first `stty size` sees it, no resize
/// first), and the record and the daemon's VT have it too.
#[cfg(target_os = "linux")]
#[test]
fn a_requested_grid_is_the_spawn_size() {
    let f = fixture(Vec::new(), None);
    let params = TerminalNew {
        argv: vec!["sh".to_owned(), "-c".to_owned(), "stty size; exec sleep 30".to_owned()],
        cols: Some(122),
        rows: Some(41),
        ..TerminalNew::default()
    };
    let info = f
        .terms
        .create(params, Creator::App, &Settings::default(), None)
        .expect("created");
    assert_eq!(f.recs()[0].size, (122, 41));
    assert_eq!(
        f.terms.with_vt(&info.id, |vt| vt.size().ok()).flatten(),
        Some((122, 41))
    );
    wait_until("stty size", || {
        f.terms
            .with_vt(&info.id, |vt| vt.read_text(5).unwrap_or_default())
            .is_some_and(|text| text.lines().any(|line| line.trim() == "41 122"))
    });
    f.terms.close(&target(&info.id)).expect("closed");
}

/// AC-PERSIST-15 (unit): the record is written before the program starts and holds `exited` before the
/// `upsert` with `running:false` goes out; closing forgets it before the `remove` event.
#[cfg(target_os = "linux")]
#[test]
fn records_lead_the_lifecycle_events() {
    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sh", "-c", "exit 3"]).expect("created");
    let rec = f.recs().into_iter().next().expect("recorded");
    assert_eq!(rec.id, info.id);
    assert_eq!(
        rec.kind,
        TermKind::Command {
            argv: vec!["sh".to_owned(), "-c".to_owned(), "exit 3".to_owned()]
        }
    );
    assert!(rec.argv[0].ends_with("/sh"), "the resolved program: {:?}", rec.argv);
    assert_eq!(rec.argv[1..], ["-c", "exit 3"]);
    assert_eq!(rec.start_cwd.as_str(), std::env::temp_dir().to_string_lossy());
    assert_eq!(rec.title_user.as_deref(), Some("job"));
    assert_eq!(rec.created_by, Creator::App);
    assert_eq!(rec.size, settings::DEFAULT_GRID);
    assert_eq!(f.log()[0], "add", "recorded before anything is announced");

    wait_until("the exit", || f.log().contains(&"upsert running=false".to_owned()));
    let log = f.log();
    let ended = log
        .iter()
        .position(|l| l == "end Exited { code: Some(3) }")
        .expect("exit recorded");
    let announced = log
        .iter()
        .position(|l| l == "upsert running=false")
        .expect("exit announced");
    assert!(ended < announced, "{log:?}");
    assert_eq!(f.recs()[0].state, TermState::Exited { code: Some(3) });
    let listed = f.terms.list();
    assert_eq!(
        (listed.len(), listed[0].running, listed[0].exit_code),
        (1, false, Some(3))
    );
    assert_eq!(listed[0].foreground, None);

    f.terms.close(&target(&info.id)).expect("closed");
    assert!(f.recs().is_empty());
    let log = f.log();
    let tail: Vec<&str> = log.iter().rev().take(2).rev().map(String::as_str).collect();
    assert_eq!(tail, ["remove", format!("remove event {}", info.id).as_str()]);
    assert!(f.terms.list().is_empty());
}

/// AC-AGENT-07: which program reports decides whether `idle` after `working` is a result.
#[cfg(target_os = "linux")]
#[test]
fn an_idle_ends_the_turn_of_a_harness_that_never_says_done() {
    for harness in crate::agent::harness::supported() {
        let (app, results) = (harness.app_ids()[0], u32::from(!harness.spec().reports_done));
        let f = fixture(Vec::new(), None);
        let script = format!(
            r"printf '\033]7501;state=working:app={app}\033\\\033]7501;state=idle:app={app}\033\\'; read -r go"
        );
        let info = create(&f, &["sh", "-c", &script]).expect("created");
        wait_until("the end of the turn", || {
            f.recs()[0].status.word == Some(zookeepr_proto::model::Word::Idle)
        });
        assert_eq!(f.recs()[0].status.completion_gen, results, "{app}");
        f.terms.close(&target(&info.id)).expect("closed");
    }
}

/// M3.A1: a root OSC 7501 report is persisted in the record and published as a `status` event with its display
/// state; a child report changes nothing; the program's exit keeps an unseen done; `terminal.update {seen}` makes it
/// idle, also on the record of an exited terminal.
#[cfg(target_os = "linux")]
#[test]
fn program_status_reaches_record_and_events() {
    use zookeepr_proto::model::{Shown, Word};

    let f = fixture(Vec::new(), None);
    let script = r"read -r go; printf '\033]7501;state=working:app=pi\033\\\033]7501;state=done:id=sub\033\\\033]7501;state=done\033\\'";
    let info = create(&f, &["sh", "-c", script]).expect("created");
    // The program reports only now: a fast one could otherwise be ahead of `create`'s reply.
    assert_eq!(info.status, None, "no record before the first report");
    f.terms
        .find(&info.id)
        .expect("live")
        .session
        .send(b"\n".to_vec())
        .expect("go");
    wait_until("the exit", || f.log().contains(&"upsert running=false".to_owned()));
    let status = f.recs()[0].status.clone();
    assert_eq!((status.word, status.app.as_deref()), (Some(Word::Done), Some("pi")));
    assert_eq!(
        (status.seq, status.completion_gen, status.seen_gen, status.since_ms),
        (2, 1, 0, 1_000)
    );
    let shown: Vec<serde_json::Value> = lock(&f.events.bodies)
        .iter()
        .filter_map(|body| match body {
            EventBody::Status { terminal, status } if *terminal == info.id => Some(status["state"].clone()),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [serde_json::json!("working"), serde_json::json!("done")]);
    let listed = f.terms.list()[0]
        .status
        .clone()
        .expect("the listed record carries the status");
    assert_eq!(
        (listed.state, listed.status.word),
        (Some(Shown::Done), Some(Word::Done))
    );
    let seen = TerminalUpdate {
        id: info.id.clone(),
        worktree: None,
        order: None,
        title: None,
        seen: Some(true),
        pinned: None,
        icon: None,
        color: None,
    };
    f.terms.update(&seen, None).expect("seen");
    assert_eq!(f.recs()[0].status.seen_gen, 1);
    let last = lock(&f.events.bodies).last().cloned();
    let Some(EventBody::Status { status, .. }) = last else {
        panic!("no status event: {last:?}")
    };
    assert_eq!(
        (status["state"].as_str(), status["seen"].as_bool()),
        (Some("idle"), Some(true))
    );
    // An earlier run's record is seen the same way.
    let mut rec = f.recs()[0].clone();
    f.terms.close(&target(&info.id)).expect("closed");
    rec.status.completion_gen = 2;
    lock(&f.book.recs).push(rec.clone());
    f.terms.seen(&rec.id);
    assert_eq!(f.recs()[0].status.seen_gen, 2);
    let dormant = f.terms.list()[0]
        .status
        .clone()
        .expect("an earlier run's record carries its status");
    assert_eq!((dormant.state, dormant.seen), (Some(Shown::Idle), true));
}

/// A terminal's `last_active_ms` is its start on the daemon's wall clock until the program prints, then the time
/// of that output (typing echoes, so input counts); the listing and the upserts carry it, an earlier run's record
/// has none (Go to session shows it as a shell row's time).
#[cfg(target_os = "linux")]
#[test]
fn last_active_follows_the_ptys_output() {
    use std::sync::atomic::Ordering;

    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sh", "-c", "read line; sleep 30"]).expect("created");
    assert_eq!(info.last_active_ms, Some(1_000), "the start");
    assert_eq!(f.terms.list()[0].last_active_ms, Some(1_000), "nothing printed yet");
    f.events.wall.store(5_000, Ordering::Relaxed);
    let typed = zookeepr_proto::terminal::TerminalSend {
        id: info.id.clone(),
        text: "go".to_owned(),
        enter: true,
        force: false,
    };
    f.terms.send(&typed).expect("sent");
    wait_until("the echo", || f.terms.list()[0].last_active_ms == Some(5_000));
    let upserted = lock(&f.events.bodies).iter().any(
        |body| matches!(body, EventBody::Upsert { value, .. } if value["last_active_ms"] == serde_json::json!(1_000)),
    );
    assert!(upserted, "the start's upsert carries it");
    f.terms.close(&target(&info.id)).expect("closed");
    lock(&f.book.recs).push(earlier(
        7,
        TermKind::Shell,
        &["sh"],
        TermState::Exited { code: Some(0) },
    ));
    assert_eq!(f.terms.list()[0].last_active_ms, None, "an earlier run's record");
}

/// A program that titles itself at once, its coalescing window over before the registry lists it: subscribers get
/// its title last, never the record without it after the title.
#[cfg(target_os = "linux")]
#[test]
fn a_title_set_before_the_listing_reaches_subscribers_last() {
    let f = fixture(Vec::new(), None);
    // The record update after the spawn waits until the title's window has ended.
    let events = Arc::clone(&f.events);
    *lock(&f.book.before_update) = Some(Box::new(move || {
        wait_until("the title's window", || {
            lock(&events.flush).is_some_and(|at| Instant::now() >= at)
        });
    }));
    let params = TerminalNew {
        argv: vec![
            "sh".to_owned(),
            "-c".to_owned(),
            r"printf '\033]2;named\007'; exec sleep 30".to_owned(),
        ],
        ..TerminalNew::default()
    };
    let info = f
        .terms
        .create(params, Creator::App, &Settings::default(), None)
        .expect("created");
    let titles: Vec<String> = lock(&f.events.bodies)
        .iter()
        .filter_map(|body| match body {
            EventBody::Upsert { value, .. } if value["id"] == info.id.as_str() => {
                value["title"].as_str().map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    assert_eq!(titles.last().map(String::as_str), Some("named"), "{titles:?}");
    assert_eq!(f.terms.list()[0].title, "named");
    f.terms.close(&target(&info.id)).expect("closed");
}

/// A kill while the program's exit is still being recorded (it has exited, its record still says `running`)
/// stops the record: the exit keeps the stop instead of a retry.
#[cfg(target_os = "linux")]
#[test]
fn a_kill_racing_the_exit_stops_the_record() {
    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sh", "-c", "exit 1"]).expect("created");
    wait_until("the exit", || !f.terms.is_live(&info.id));
    lock(&f.book.recs)[0].state = TermState::Running;
    f.terms.kill(&target(&info.id)).expect("stopped");
    assert_eq!(
        f.recs()[0].state,
        TermState::Stopped {
            reason: STOPPED_BY_USER.to_owned()
        }
    );
    assert_eq!(f.terms.kill(&target(&info.id)).unwrap_err().code, ErrorCode::NotRunning);
    assert_eq!(
        f.terms.kill(&target(&TerminalId::from_u32(9))).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// `terminal.kill` stops the record for good (no resume) before the program is hung up; its exit keeps it.
#[cfg(target_os = "linux")]
#[test]
fn kill_stops_the_record_for_good() {
    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sleep", "30"]).expect("created");
    f.terms.kill(&target(&info.id)).expect("killed");
    let stopped = TermState::Stopped {
        reason: STOPPED_BY_USER.to_owned(),
    };
    assert_eq!(f.recs()[0].state, stopped);
    wait_until("the exit", || f.log().contains(&"upsert running=false".to_owned()));
    assert_eq!(f.recs()[0].state, stopped, "the exit does not replace the stop");
    assert_eq!(f.terms.kill(&target(&info.id)).unwrap_err().code, ErrorCode::NotRunning);
}

#[cfg(target_os = "linux")]
fn sleeper() -> TerminalNew {
    TerminalNew {
        cwd: Some(std::env::temp_dir().to_string_lossy().into_owned()),
        argv: vec!["sleep".to_owned(), "30".to_owned()],
        ..TerminalNew::default()
    }
}

#[cfg(target_os = "linux")]
fn respawn(f: &Fixture, rec: TerminalRec) -> Result<TerminalInfo, ErrorBody> {
    f.terms.respawn(
        rec,
        sleeper(),
        None,
        super::Resumed::default(),
        &Settings::default(),
        None,
    )
}

/// A resume decided on a record that a user stop (or a close) changed meanwhile never starts over it.
#[cfg(target_os = "linux")]
#[test]
fn a_resume_never_overrides_a_stop_or_a_close() {
    let stopped = TermState::Exited { code: None };
    let f = fixture(vec![earlier(1, TermKind::Shell, &["sh"], stopped.clone())], None);
    let mut decided = f.recs()[0].clone();
    decided.state = TermState::Pending;
    assert_eq!(respawn(&f, decided.clone()).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(f.recs()[0].state, stopped);
    assert!(!f.terms.list()[0].running);
    assert!(!f.terms.is_live(&decided.id));
    let closed = fixture(Vec::new(), None);
    assert_eq!(respawn(&closed, decided).unwrap_err().code, ErrorCode::TerminalNotFound);
    assert!(closed.terms.list().is_empty());
}

/// A resume of a terminal whose program ended in this run replaces its ended tab (one entry per id), and the
/// record takes the decided retry state and ambiguity label; a live one is refused.
#[cfg(target_os = "linux")]
#[test]
fn a_resume_replaces_this_runs_ended_tab() {
    let f = fixture(Vec::new(), None);
    let first = create(&f, &["sh", "-c", "exit 3"]).expect("created");
    wait_until("the exit", || !f.terms.is_live(&first.id));
    let mut rec = f.recs()[0].clone();
    lock(&f.book.recs)[0].retry = Some(zookeepr_proto::model::Retry {
        failures: 5,
        next_at_ms: 0,
        eligible: false,
    });
    rec.session_ambiguous = true;
    let resumed = respawn(&f, rec.clone()).expect("resumed");
    assert!(resumed.running);
    let listed = f.terms.list();
    assert_eq!(listed.len(), 1);
    assert_eq!((&listed[0].id, listed[0].running), (&first.id, true));
    let stored = &f.recs()[0];
    assert_eq!(stored.state, TermState::Running);
    assert_eq!((stored.retry.clone(), stored.session_ambiguous), (None, true));
    rec.state = TermState::Running;
    assert_eq!(respawn(&f, rec).unwrap_err().code, ErrorCode::Conflict);
    f.terms.close(&target(&first.id)).expect("closed");
}

/// A user stop of a terminal waiting to be resumed sticks even while the ended tab of its failed attempt shows.
#[cfg(target_os = "linux")]
#[test]
fn stopping_a_waiting_resume_sticks_beside_its_ended_tab() {
    for waiting in [TermState::Backoff, TermState::Pending] {
        let f = fixture(Vec::new(), None);
        let info = create(&f, &["sh", "-c", "exit 1"]).expect("created");
        wait_until("the exit", || !f.terms.is_live(&info.id));
        {
            let mut recs = lock(&f.book.recs);
            recs[0].state = waiting.clone();
            recs[0].retry = Some(zookeepr_proto::model::Retry {
                failures: 1,
                next_at_ms: 0,
                eligible: true,
            });
        }
        f.terms.kill(&target(&info.id)).expect("stopped");
        let stored = &f.recs()[0];
        assert_eq!(
            (stored.state.clone(), stored.retry.clone()),
            (TermState::Exited { code: None }, None),
            "{waiting:?}"
        );
        assert_eq!(f.terms.kill(&target(&info.id)).unwrap_err().code, ErrorCode::NotRunning);
    }
}

/// Once the drain closed starts, neither a new terminal nor a resume starts (`busy`), and nothing is recorded.
#[cfg(target_os = "linux")]
#[test]
fn nothing_starts_once_starts_are_closed() {
    let f = fixture(vec![earlier(1, TermKind::Shell, &["sh"], TermState::Pending)], None);
    f.terms.close_starts();
    assert_eq!(create(&f, &["sh", "-c", "exit 0"]).unwrap_err().code, ErrorCode::Busy);
    let rec = f.recs()[0].clone();
    assert_eq!(respawn(&f, rec.clone()).unwrap_err().code, ErrorCode::Busy);
    assert_eq!(f.recs(), [rec]);
    assert!(f.log().is_empty(), "nothing announced: {:?}", f.log());
    assert_eq!(f.terms.running.load(Ordering::Acquire), 0);
}

/// A terminal whose record cannot be written is not started.
#[cfg(target_os = "linux")]
#[test]
fn an_unrecorded_terminal_never_starts() {
    let refused = ErrorBody::new(ErrorCode::Internal, "cannot persist workspace.json: disk full");
    let f = fixture(Vec::new(), Some(refused.clone()));
    assert_eq!(create(&f, &["sh", "-c", "exit 0"]).unwrap_err(), refused);
    assert!(f.terms.list().is_empty());
    assert!(f.log().is_empty(), "nothing announced: {:?}", f.log());
    assert_eq!(f.terms.running.load(Ordering::Acquire), 0);
}

/// M1.U14: a shell running `sleep 30` in front reports `sleep`; once it is idle again, `None`.
#[cfg(target_os = "linux")]
#[test]
fn foreground_names_the_child_and_none_for_an_idle_shell() {
    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sh", "-i"]).expect("created");
    let session = || f.terms.find(&info.id).expect("live");
    let foreground = || f.terms.list()[0].foreground.clone();
    session().session.send(b"sleep 30\n".to_vec()).expect("typed");
    wait_until("sleep in front", || foreground().as_deref() == Some("sleep"));
    session().session.send(vec![0x03]).expect("interrupted");
    wait_until("the shell in front again", || foreground().is_none());
    assert_eq!(f.terms.list()[0].foreground, None);
    f.terms.close(&target(&info.id)).expect("closed");
}

fn earlier(id: u32, kind: TermKind, argv: &[&str], state: TermState) -> TerminalRec {
    TerminalRec {
        input_left: None,
        id: TermId::from_u32(id),
        worktree: EnvPath("/w".to_owned()),
        kind,
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        start_cwd: EnvPath("/w".to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state,
        status: Default::default(),
        created_by: Creator::App,
        pid_start: None,
        retry: None,
        session_ambiguous: false,
        quiet: false,
        unread_hold: false,
        typed_agent: None,
        pinned: false,
        pinned_here: false,
        program: None,
        folders: Default::default(),
        style: Default::default(),
    }
}

/// Records of an earlier run are listed (not running) in record order until closed; they cannot be killed or
/// read, and `terminal.update` reaches their records.
#[test]
fn earlier_runs_are_listed_until_closed() {
    let mut shell = earlier(1, TermKind::Shell, &["/bin/bash", "-l"], TermState::Lost);
    shell.last_cwd = Some(EnvPath("/w/src".to_owned()));
    let mut build = earlier(
        2,
        TermKind::Command {
            argv: vec!["make".to_owned()],
        },
        &["/usr/bin/make"],
        TermState::Exited { code: Some(2) },
    );
    build.title_user = Some("build".to_owned());
    let agent = earlier(
        3,
        TermKind::Agent {
            harness: "claude".to_owned(),
            session_id: "s".to_owned(),
        },
        &[],
        TermState::Stopped {
            reason: STOPPED_BY_USER.to_owned(),
        },
    );
    let f = fixture(vec![shell, build, agent], None);
    let listed = f.terms.list();
    let shown: Vec<_> = listed
        .iter()
        .map(|t| {
            (
                t.id.to_string(),
                t.title.as_str(),
                t.cwd.as_str(),
                t.kind,
                t.running,
                t.exit_code,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "t_00000001".to_owned(),
                "bash",
                "/w/src",
                TerminalKind::Shell,
                false,
                None
            ),
            (
                "t_00000002".to_owned(),
                "build",
                "/w",
                TerminalKind::Command,
                false,
                Some(2)
            ),
            (
                "t_00000003".to_owned(),
                "claude",
                "/w",
                TerminalKind::Command,
                false,
                None
            ),
        ]
    );
    assert!(listed.iter().all(|t| t.foreground.is_none() && t.env == "native"));

    let one = TermId::from_u32(1);
    assert_eq!(f.terms.kill(&target(&one)).unwrap_err().code, ErrorCode::NotRunning);
    let read = TerminalRead {
        id: one.clone(),
        lines: None,
    };
    assert_eq!(f.terms.read(&read).unwrap_err().code, ErrorCode::NotRunning);

    let update = |order: Option<u32>, title: Option<&str>| TerminalUpdate {
        id: one.clone(),
        worktree: None,
        order,
        title: title.map(str::to_owned),
        seen: None,
        pinned: None,
        icon: None,
        color: None,
    };
    f.terms.update(&update(Some(2), None), None).expect("moved");
    assert_eq!(f.log(), ["move t_00000001 2"]);
    f.terms.update(&update(None, Some("logs")), None).expect("renamed");
    assert_eq!(f.log()[1..], ["title Some(\"logs\")", "upsert running=false"]);
    let Some(EventBody::Upsert { value, .. }) = lock(&f.events.bodies).last().cloned() else {
        panic!("the rename is published");
    };
    assert_eq!(value["title"], "logs");
    f.terms.update(&update(None, Some("")), None).expect("cleared");
    assert_eq!(f.recs()[0].title_user, None, "an empty title clears it");
    assert_eq!(f.terms.list()[0].title, "bash");

    f.terms.close(&target(&one)).expect("closed");
    assert_eq!(f.recs().len(), 2);
    assert_eq!(f.log().last().map(String::as_str), Some("remove event t_00000001"));
    assert_eq!(
        f.terms.close(&target(&one)).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
    let gone = update(Some(0), None);
    assert_eq!(
        f.terms.update(&gone, None).unwrap_err().code,
        ErrorCode::TerminalNotFound
    );
}

/// Runs `discard` of `id` on a thread with a 10 s bound read on `now` and the hold `held`; returns the waiter.
#[cfg(target_os = "linux")]
fn discard_on<'s>(
    s: &'s thread::Scope<'s, '_>,
    f: &'s Fixture,
    id: &'s TerminalId,
    now: &'s std::sync::atomic::AtomicU64,
    held: &'s std::sync::atomic::AtomicBool,
) -> thread::ScopedJoinHandle<'s, bool> {
    s.spawn(move || {
        let clock = || now.load(Ordering::Acquire);
        let hold = || held.load(Ordering::Acquire);
        let wait = ExitWait {
            within: Duration::from_secs(10),
            clock: Some(&clock),
            held: Some(&hold),
        };
        f.terms.discard(std::slice::from_ref(id), wait)
    })
}

/// AC-WTREE-21 (unit, E2E-07): the exit wait runs on the clock it is given, not on real time; while the
/// `worktree.remove.wait_exit` hold stands, the killed program counts as running until that clock reaches the
/// bound, and then the wait reports that not every program exited.
#[cfg(target_os = "linux")]
#[test]
fn discard_waits_on_the_given_clock_while_held() {
    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sleep", "30"]).expect("created");
    let now = std::sync::atomic::AtomicU64::new(1_000);
    let held = std::sync::atomic::AtomicBool::new(true);
    // Every observation is taken before asserting, so a failure never leaves the waiter running.
    let (early, short, exited) = thread::scope(|s| {
        let waiter = discard_on(s, &f, &info.id, &now, &held);
        thread::sleep(Duration::from_millis(50));
        let early = waiter.is_finished();
        now.store(10_999, Ordering::Release);
        thread::sleep(Duration::from_millis(50));
        let short = waiter.is_finished();
        now.store(11_000, Ordering::Release);
        (early, short, waiter.join().expect("waiter"))
    });
    assert!(!early, "real time does not end the wait, nor does the program's exit");
    assert!(!short, "1 ms short of the bound");
    assert!(!exited, "held to the bound: not every program exited");
}

/// Releasing the hold mid-wait lets the wait end with the program exited, without the clock moving.
#[cfg(target_os = "linux")]
#[test]
fn discard_ends_once_released_and_exited() {
    let f = fixture(Vec::new(), None);
    let info = create(&f, &["sleep", "30"]).expect("created");
    let now = std::sync::atomic::AtomicU64::new(0);
    let held = std::sync::atomic::AtomicBool::new(true);
    let (early, exited) = thread::scope(|s| {
        let waiter = discard_on(s, &f, &info.id, &now, &held);
        thread::sleep(Duration::from_millis(50));
        let early = waiter.is_finished();
        held.store(false, Ordering::Release);
        (early, waiter.join().expect("waiter"))
    });
    assert!(!early, "held");
    assert!(exited, "released: the killed program has exited");
}

#[cfg(target_os = "linux")]
#[path = "registry_race_tests.rs"]
mod races;

#[path = "registry_held_tests.rs"]
mod adoption;

#[path = "registry_quit_tests.rs"]
mod quit;

#[cfg(target_os = "linux")]
#[path = "registry_resume_tests.rs"]
mod resume_start;

#[path = "registry_suspend_tests.rs"]
mod suspend;

#[path = "registry_files_tests.rs"]
mod files;
