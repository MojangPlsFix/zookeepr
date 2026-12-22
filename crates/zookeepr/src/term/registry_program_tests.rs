//! Unit tests of a terminal's OSC 7577 watch: its locks never wait on each other, it never keeps its terminal's
//! sink alive, an adoption settles the resume it came from, and its file is always read back whole.

use std::sync::mpsc;
use std::thread;

use zookeepr_proto::model::EnvId;

use super::*;
use crate::resume::osc7577::Action;

const U: &str = "0b4c5c1e-1111-4222-8333-444455556666";

/// A fresh dir, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(what: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("zk-term-program-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The terminal's sink: it stores a session id under the terminal's info lock, as [`Report::session`] does, and
/// holds the watch, as [`Report`] does.
#[derive(Default)]
struct Sink {
    info: Mutex<()>,
    /// A session is on its way in (it may still wait for `info`).
    entered: AtomicBool,
    sessions: Mutex<Vec<String>>,
    watch: Mutex<Option<Arc<Watch>>>,
}

impl Sessions for Sink {
    fn session(&self, _: &TerminalId, session: &str) {
        self.entered.store(true, Ordering::Release);
        let _info = lock(&self.info);
        lock(&self.sessions).push(session.to_owned());
    }
}

fn id() -> TerminalId {
    TerminalId::from_u32(1)
}

fn facts(state: &Path) -> Facts {
    Facts {
        env: EnvId::Native,
        home: state.to_path_buf(),
        socket: PathBuf::from("/nonexistent/core.sock"),
        bin_dir: PathBuf::new(),
        shell_dir: None,
        probe: None,
        persistence: zookeepr_proto::handshake::Persistence::Durable.into(),
        resume: Some(crate::term::Relaunch::at(state, PathBuf::from("zookeepr"))),
        files: None,
    }
}

/// This process and its user, when that is a user a daemon takes reports of (neither root nor elevated).
fn me() -> Option<(String, Identity)> {
    let user = crate::pty::sys_resume_user()?;
    match crate::pty::sys_process(std::process::id()) {
        Proc::Alive { identity, .. } => Some((user, identity)),
        other => panic!("this process is alive: {other:?}"),
    }
}

const NO_REPORTS: &str = "a root or elevated daemon takes no OSC 7577 report";

fn set(argv: &[&str], pid: u32, time: u64) -> Reported {
    Reported {
        pid,
        time,
        action: Some(Action::Set {
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: None,
        }),
    }
}

#[track_caller]
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// A Codex agent's report taken at its start stores its session while the reader, holding the terminal's info,
/// checks the owners at a prompt's return: the start never holds the records while it waits for the info. The records
/// file follows the stored session, so a daemon lost in between has the session on the terminal's record.
#[test]
fn a_codex_session_stored_at_the_start_never_waits_with_the_records_held() {
    let Some((user, me)) = me() else {
        return zookeepr_testkit::skip_without("unprivileged", NO_REPORTS);
    };
    let dir = Dir::new("deadlock");
    let file = dir.0.join("t1.json");
    let mut programs = Programs::new("token".to_owned(), user, false);
    let now = now().unwrap().as_secs();
    // Held until the root is known, as a report the PTY gave before the spawn returned.
    assert!(!programs.apply(set(&["codex", "resume", U], me.pid, now), now, |_| None));
    let watch = Watch::new(programs, Some(file.clone()), true);
    let sink = Arc::new(Sink::default());
    drop(watch.hooks(Hooks::new(), Arc::clone(&sink), id(), None));
    let info = lock(&sink.info);
    let starting = thread::spawn({
        let watch = Arc::clone(&watch);
        move || watch.started(me.pid)
    });
    wait_until("the session on its way", || sink.entered.load(Ordering::Acquire));
    assert!(!file.exists(), "saved before its session was stored");
    let (checked, check) = mpsc::channel();
    let checking = thread::spawn({
        let watch = Arc::clone(&watch);
        move || checked.send(watch.check()).unwrap()
    });
    let check = check.recv_timeout(Duration::from_secs(10));
    drop(info);
    starting.join().unwrap();
    checking.join().unwrap();
    assert_eq!(
        check,
        Ok(None),
        "the owners were checked while the start waited for the info"
    );
    assert_eq!(*lock(&sink.sessions), [U]);
    assert!(file.exists());
}

/// A closed terminal's watch and sink go with it: the watch holds its sink weakly.
#[test]
fn a_watch_and_its_sink_holding_it_are_dropped_together() {
    let watch = Watch::new(Programs::new("token".to_owned(), "user".to_owned(), false), None, true);
    let sink = Arc::new(Sink::default());
    *lock(&sink.watch) = Some(Arc::clone(&watch));
    let hooks = watch.hooks(Hooks::new(), Arc::clone(&sink), id(), None);
    let (watched, sunk) = (Arc::downgrade(&watch), Arc::downgrade(&sink));
    drop((hooks, watch, sink));
    assert_eq!((watched.strong_count(), sunk.strong_count()), (0, 0));
}

/// A terminal a resume of its record started, adopted by a new core within its early window: the window's timer
/// went with the old core, so the adoption settles it and a later loss resumes the record again.
#[test]
fn an_adoption_settles_the_resume_the_terminal_came_from() {
    let Some((user, me)) = me() else {
        return zookeepr_testkit::skip_without("unprivileged", NO_REPORTS);
    };
    let dir = Dir::new("adopt");
    let facts = facts(&dir.0);
    let mut programs = Programs::new("token".to_owned(), user, true);
    assert!(programs.start(Some(me)).is_empty());
    assert!(programs.apply(set(&["nvim"], me.pid, 1), 1, |_| Some((me, Vec::new(), None))));
    let text = serde_json::to_vec(&programs).unwrap();
    write(&path(&facts, &id()).unwrap(), &text).unwrap();
    assert!(
        load(&facts, &id()).unwrap().resumable().is_none(),
        "lost again in the window"
    );
    let watch = adopt(&facts, &id(), false, me.pid).expect("adopted");
    assert!(!lock(&watch.programs).rearmed);
    let saved = load(&facts, &id()).unwrap();
    assert_eq!(
        saved.resumable().map(|record| record.argv.as_slice()),
        Some(&["nvim".to_owned()][..])
    );
}

/// However many records come in, the file stays within what is read back, the choice kept; a file of exactly that
/// size reads back, one byte more does not.
#[test]
fn a_records_file_is_always_read_back() {
    let dir = Dir::new("budget");
    let file = dir.0.join("t1.json");
    let mut programs = Programs::new("token".to_owned(), "user".to_owned(), false);
    assert!(programs.start(Some(Identity { pid: 1, start: 1 })).is_empty());
    let big = "x".repeat(4000);
    for pid in 2..80 {
        let owner = Identity {
            pid,
            start: u64::from(pid),
        };
        let argv = [format!("p{pid}"), big.clone()];
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        assert!(programs.apply(set(&argv, pid, 1), 1, |_| Some((owner, Vec::new(), None))));
    }
    assert!(serde_json::to_vec(&programs).unwrap().len() > program::MAX_BYTES);
    let watch = Watch::new(programs, Some(file.clone()), false);
    watch.save(&mut lock(&watch.programs));
    let size = usize::try_from(std::fs::metadata(&file).unwrap().len()).unwrap();
    assert!(size <= program::MAX_BYTES && size > program::MAX_BYTES - 5000, "{size}");
    let back = read(&file).expect("read back");
    assert_eq!(back.choice().unwrap().argv[0], "p79");
    assert!(back == *lock(&watch.programs), "the file holds what the watch does");

    let mut exact = Programs::new(String::new(), "user".to_owned(), false);
    let pad = program::MAX_BYTES - serde_json::to_vec(&exact).unwrap().len();
    exact.token = "t".repeat(pad);
    let text = exact.fit(program::MAX_BYTES).unwrap();
    assert_eq!(text.len(), program::MAX_BYTES);
    write(&file, &text).unwrap();
    assert!(read(&file).is_some(), "a file of the budget is read back");
    exact.token.push('t');
    write(&file, &serde_json::to_vec(&exact).unwrap()).unwrap();
    assert!(read(&file).is_none(), "one byte more is cut short");
}

/// AC-PERSIST-30: a records file a newer build wrote is neither read, replaced nor removed, so it is all there when
/// that build runs again.
#[test]
fn a_newer_records_file_is_left_as_it_is() {
    let Some((user, me)) = me() else {
        return zookeepr_testkit::skip_without("unprivileged", NO_REPORTS);
    };
    let dir = Dir::new("newer");
    let facts = facts(&dir.0);
    let file = path(&facts, &id()).unwrap();
    let mut programs = Programs::new("token".to_owned(), user, false);
    assert!(programs.start(Some(me)).is_empty());
    let current = String::from_utf8(serde_json::to_vec(&programs).unwrap()).unwrap();
    let newer = [
        current.replacen("\"version\":1", "\"version\":2", 1),
        current.replacen('{', "{\"restart\":\"always\",", 1),
        format!("{current}{}", " ".repeat(program::MAX_BYTES)),
    ];
    for newer in newer {
        write(&file, newer.as_bytes()).unwrap();
        let kept = |after: &str| assert_eq!(std::fs::read(&file).unwrap(), newer.as_bytes(), "{after}");
        assert!(load(&facts, &id()).is_none());
        assert!(adopt(&facts, &id(), false, me.pid).is_none());
        kept("an adoption");
        let watch = arm(&facts, &id(), false, false, &mut Vec::new()).expect("armed");
        watch.started(me.pid);
        kept("a start");
        watch.forget();
        forget(&facts, &id());
        kept("a close");
    }
    // Junk is still dropped.
    write(&file, b"junk").unwrap();
    assert!(adopt(&facts, &id(), false, me.pid).is_none());
    assert!(!file.exists());
}
