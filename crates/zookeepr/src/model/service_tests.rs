//! Unit tests of the model service: ids, folding, the placement and path rules.

use super::*;

#[test]
fn fold_mixes_both_halves() {
    assert_eq!(fold(0x1234_5678_9abc_def0), 0x1234_5678 ^ 0x9abc_def0);
    assert_eq!(fold(0x0000_0001_0000_0000), 1);
    assert_eq!(fold(0xffff_ffff_0000_0000), 0xffff_ffff);
    assert_eq!(fold(0xf0f0_f0f0_0f0f_0f0f), 0xffff_ffff);
}

/// An in-memory filesystem whose writes can be made to fail.
#[derive(Default)]
struct MapFs {
    files: std::sync::Mutex<std::collections::HashMap<PathBuf, Vec<u8>>>,
    fail: std::sync::atomic::AtomicBool,
    writes: std::sync::atomic::AtomicUsize,
}

impl MapFs {
    fn files(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<PathBuf, Vec<u8>>> {
        self.files.lock().unwrap()
    }

    fn check(&self) -> std::io::Result<()> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other("injected"));
        }
        Ok(())
    }
}

impl crate::store::Fs for MapFs {
    fn read(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.files().get(path).cloned())
    }
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        self.check()?;
        self.writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.files().insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        let bytes = self.files().remove(from).ok_or(std::io::ErrorKind::NotFound)?;
        self.files().insert(to.to_owned(), bytes);
        Ok(())
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.rename(from, to)
    }
    fn replace(&self, tmp: &Path, file: &Path) -> std::io::Result<()> {
        self.rename(tmp, file)
    }
    fn sync_dir(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }
    fn remove(&self, path: &Path) -> std::io::Result<()> {
        self.files().remove(path);
        Ok(())
    }
}

/// A clock a test moves.
#[derive(Default)]
struct Hand(std::sync::atomic::AtomicU64);

impl Hand {
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }
}

impl crate::store::Clock for Hand {
    fn mono_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn unix_secs(&self) -> u64 {
        0
    }
}

struct Zero;

impl crate::store::Clock for Zero {
    fn mono_ms(&self) -> u64 {
        0
    }
    fn unix_secs(&self) -> u64 {
        0
    }
}

fn rec(n: u32, state: TermState) -> TerminalRec {
    TerminalRec {
        input_left: None,
        id: TermId::from_u32(n),
        worktree: zookeepr_proto::model::EnvPath("/r".to_owned()),
        kind: zookeepr_proto::model::TermKind::Shell,
        argv: Vec::new(),
        start_cwd: zookeepr_proto::model::EnvPath("/r".to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state,
        status: Default::default(),
        created_by: zookeepr_proto::model::Creator::App,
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

#[test]
fn terminal_states_change_durably_or_not_at_all() {
    let fs = Arc::new(MapFs::default());
    let file = PathBuf::from("/s/workspace.json");
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = vec![
        rec(1, TermState::Running),
        rec(2, TermState::Lost),
        rec(3, TermState::Running),
    ];
    let working = zookeepr_proto::model::AgentStatus {
        word: Some(zookeepr_proto::model::Word::Working),
        seq: 4,
        since_ms: 9,
        ..Default::default()
    };
    ws.terminals[0].status = working.clone();
    ws.terminals[1].status = working.clone();
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    let env = Env {
        fs: fs.clone(),
        clock: Arc::new(Zero),
        pid: 1,
    };
    let (mut svc, _) = Service::open(env, file.clone(), EnvId::Native, false, || 7).unwrap();
    let lost = |r: &TerminalRec| (r.state == TermState::Running).then_some(TermState::Lost);
    let on_disk = |fs: &MapFs| -> Vec<TermState> {
        let doc: Workspace = serde_json::from_slice(&fs.files()[&file]).unwrap();
        doc.terminals.into_iter().map(|t| t.state).collect()
    };

    // A failed write changes neither the records nor the file.
    fs.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(svc.set_terminal_states(lost).unwrap_err().code, ErrorCode::Internal);
    assert_eq!(svc.workspace().terminals[0].state, TermState::Running);
    assert_eq!(on_disk(&fs)[0], TermState::Running);
    fs.fail.store(false, std::sync::atomic::Ordering::SeqCst);

    // Only real changes count; the new states are on disk when the call returns.
    let changed = svc
        .set_terminal_states(|r| {
            Some(if r.state == TermState::Running {
                TermState::Lost
            } else {
                r.state.clone()
            })
        })
        .unwrap();
    assert_eq!(changed, vec![TermId::from_u32(1), TermId::from_u32(3)]);
    assert_eq!(on_disk(&fs), vec![TermState::Lost; 3]);
    assert!(svc.workspace().terminals.iter().all(|t| t.state == TermState::Lost));

    // Nothing changes → nothing is written.
    let writes = fs.writes.load(std::sync::atomic::Ordering::SeqCst);
    assert!(svc.set_terminal_states(lost).unwrap().is_empty());
    assert_eq!(fs.writes.load(std::sync::atomic::Ordering::SeqCst), writes);

    // Leaving running ends the agent's turn as an exit at its last known time; other changes keep it.
    let ended = &svc.workspace().terminals[0].status;
    assert_eq!((ended.word, ended.seq, ended.since_ms), (None, 5, 9));
    assert_eq!(ended.last_reason, Some(zookeepr_proto::model::Reason::Exited));
    assert_eq!(svc.workspace().terminals[1].status, working);
    svc.set_terminal_states(|_| Some(TermState::Exited { code: Some(0) }))
        .unwrap();
    assert_eq!(svc.workspace().terminals[1].status, working);

    // A status change is stored; the same status again is no change.
    let three = TermId::from_u32(3);
    assert_eq!(svc.set_terminal_status(&three, &working), Ok(true));
    assert_eq!(svc.workspace().terminals[2].status, working);
    assert_eq!(svc.set_terminal_status(&three, &working), Ok(false));
}

/// A service of terminals 1 and 2 on a clock the test moves, and what its file holds.
struct Quiet {
    fs: Arc<MapFs>,
    clock: Arc<Hand>,
    svc: Service<fn() -> u32>,
}

impl Quiet {
    fn new() -> Quiet {
        let (fs, clock) = (Arc::new(MapFs::default()), Arc::new(Hand::default()));
        let mut ws = Workspace::new(EnvId::Native, false);
        ws.terminals = vec![rec(1, TermState::Running), rec(2, TermState::Running)];
        let file = PathBuf::from("/s/workspace.json");
        fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
        let env = Env {
            fs: fs.clone(),
            clock: clock.clone(),
            pid: 1,
        };
        let ids: fn() -> u32 = || 7;
        let (svc, _) = Service::open(env, file, EnvId::Native, false, ids).unwrap();
        Quiet { fs, clock, svc }
    }

    /// Terminal `n` reports `word` with `msg`.
    fn report(&mut self, n: u32, word: zookeepr_proto::model::Word, msg: &str) {
        let id = TermId::from_u32(n);
        let mut status = self.svc.workspace().terminals[n as usize - 1].status.clone();
        let report = crate::status::Report {
            word: Some(word),
            kind: None,
            id: "",
            app: "claude-code",
            msg,
        };
        crate::status::apply(&mut status, crate::status::Event::Report(report), true, 5);
        assert_eq!(self.svc.set_terminal_status(&id, &status), Ok(true));
    }

    /// The timer fires after `ms`: whether the file was written.
    fn after(&mut self, ms: u64) -> bool {
        self.clock.advance(ms);
        let due = self.svc.writer().take_due(|| to_bytes(self.svc.workspace()));
        due.is_some_and(|due| due.unwrap().publish().is_ok())
    }

    /// The word and the message of terminal `n` in the file.
    fn stored(&self, n: u32) -> (Option<zookeepr_proto::model::Word>, Option<String>) {
        let doc: Workspace = serde_json::from_slice(&self.fs.files()[Path::new("/s/workspace.json")]).unwrap();
        let status = &doc.terminals[n as usize - 1].status;
        (status.word, status.msg.clone())
    }
}

#[test]
fn an_agents_messages_wait_and_its_turn_does_not() {
    use zookeepr_proto::model::Word::{Done, Working};
    let says = |word, msg: &str| (Some(word), Some(msg.to_owned()));
    let mut q = Quiet::new();
    q.report(1, Working, "a");
    assert_eq!(q.svc.writer().wait_ms(), Some(DEBOUNCE_MS));
    assert!(!q.after(DEBOUNCE_MS - 1));
    assert!(q.after(1));
    assert_eq!(q.stored(1), says(Working, "a"));

    // Messages alone wait, and later ones do not put the write off.
    q.report(1, Working, "b");
    assert_eq!(q.svc.writer().wait_ms(), Some(MESSAGE_SAVE_MS));
    // The timer that another change armed fires meanwhile.
    assert!(!q.after(1_000) && !q.after(DEBOUNCE_MS));
    assert!(!q.after(MESSAGE_SAVE_MS - 1_000 - DEBOUNCE_MS - 10));
    q.report(1, Working, "c");
    assert!(!q.after(9));
    assert_eq!(q.stored(1), says(Working, "a"));
    assert!(q.after(1));
    assert_eq!(q.stored(1), says(Working, "c"));
    assert_eq!(q.svc.writer().wait_ms(), None, "nothing waits: no timer runs");

    // Whatever is written meanwhile takes them along: another agent's result, a rename, a durable change.
    q.report(1, Working, "d");
    q.report(2, Done, "");
    assert!(q.after(DEBOUNCE_MS));
    assert_eq!((q.stored(1), q.stored(2)), (says(Working, "d"), (Some(Done), None)));
    q.report(1, Working, "e");
    q.svc.rename_terminal(&TermId::from_u32(2), Some("x")).unwrap();
    q.report(1, Working, "f");
    assert!(q.after(DEBOUNCE_MS));
    assert_eq!(q.stored(1), says(Working, "f"));
    q.report(1, Working, "g");
    q.svc
        .update_terminal(&TermId::from_u32(2), |rec| rec.quiet = true)
        .unwrap();
    assert_eq!((q.stored(1), q.svc.writer().wait_ms()), (says(Working, "g"), None));
}

/// Between the taking of the due bytes and their write.
#[test]
fn a_status_after_the_bytes_were_taken_has_its_own_deadline() {
    use zookeepr_proto::model::Word::{Done, Working};
    let mut q = Quiet::new();
    q.report(1, Working, "a");
    q.clock.advance(DEBOUNCE_MS);
    let writer = Arc::clone(q.svc.writer());
    let due = writer.take_due(|| to_bytes(q.svc.workspace())).unwrap().unwrap();
    q.report(2, Done, "");
    due.publish().unwrap();
    assert_eq!((q.stored(2).0, writer.wait_ms()), (None, Some(DEBOUNCE_MS)));
    assert!(q.after(DEBOUNCE_MS));
    assert_eq!(q.stored(2).0, Some(Done));
}

#[test]
fn messages_that_wait_survive_a_failed_write_and_the_end() {
    use zookeepr_proto::model::Word::Working;
    let mut q = Quiet::new();
    q.report(1, Working, "a");
    q.fs.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let two = TermId::from_u32(2);
    assert!(q.svc.update_terminal(&two, |rec| rec.quiet = true).is_err());
    assert_eq!(q.svc.writer().wait_ms(), Some(DEBOUNCE_MS), "tried again");
    assert!(!q.after(DEBOUNCE_MS));
    q.fs.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(q.after(DEBOUNCE_MS));
    assert_eq!(q.stored(1).1.as_deref(), Some("a"));
    q.report(1, Working, "b");
    q.svc.flush().unwrap();
    assert_eq!(q.stored(1).1.as_deref(), Some("b"));
    // Without anything that waits, a failed write leaves no timer.
    q.fs.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(q.svc.update_terminal(&two, |rec| rec.quiet = true).is_err());
    assert_eq!(q.svc.writer().wait_ms(), None);
}

#[test]
fn agent_sessions_are_durable_and_never_shared() {
    let fs = Arc::new(MapFs::default());
    let file = PathBuf::from("/s/workspace.json");
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = vec![
        rec(1, TermState::Running),
        rec(2, TermState::Running),
        rec(3, TermState::Running),
    ];
    for t in &mut ws.terminals[..2] {
        t.kind = TermKind::Agent {
            harness: "codex".to_owned(),
            session_id: String::new(),
        };
    }
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    let env = Env {
        fs: fs.clone(),
        clock: Arc::new(Zero),
        pid: 1,
    };
    let (mut svc, _) = Service::open(env, file.clone(), EnvId::Native, false, || 7).unwrap();
    let on_disk = |fs: &MapFs| -> Vec<TermKind> {
        let doc: Workspace = serde_json::from_slice(&fs.files()[&file]).unwrap();
        doc.terminals.into_iter().map(|t| t.kind).collect()
    };
    let session = |kinds: &[TermKind], at: usize| match &kinds[at] {
        TermKind::Agent { session_id, .. } => session_id.clone(),
        other => panic!("{other:?}"),
    };
    let (one, two, three) = (TermId::from_u32(1), TermId::from_u32(2), TermId::from_u32(3));

    fs.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(svc.set_agent_session(&one, "u").unwrap_err().code, ErrorCode::Internal);
    assert_eq!(session(&on_disk(&fs), 0), "");
    assert_eq!(session(&[svc.workspace().terminals[0].kind.clone()], 0), "");
    fs.fail.store(false, std::sync::atomic::Ordering::SeqCst);

    // Stored on disk when the call returns; the same id again is no change.
    assert_eq!(svc.set_agent_session(&one, "u"), Ok(true));
    assert_eq!(session(&on_disk(&fs), 0), "u");
    let writes = fs.writes.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(svc.set_agent_session(&one, "u"), Ok(false));
    assert_eq!(fs.writes.load(std::sync::atomic::Ordering::SeqCst), writes);
    // Another pane reporting the same id gets none; its own new id is taken; then the first pane's is cleared.
    assert_eq!(svc.set_agent_session(&two, "u"), Ok(false));
    assert_eq!(svc.set_agent_session(&two, "v"), Ok(true));
    assert_eq!(svc.set_agent_session(&one, "v"), Ok(true));
    assert_eq!(svc.set_agent_session(&two, "u"), Ok(true));
    let kinds = on_disk(&fs);
    assert_eq!(
        (session(&kinds, 0), session(&kinds, 1)),
        (String::new(), "u".to_owned())
    );
    // A guessed session (`resume --last`) is no guess once its id is bound; a refused id keeps the label.
    svc.update_terminal(&two, |rec| rec.session_ambiguous = true).unwrap();
    svc.update_terminal(&one, |rec| rec.session_ambiguous = true).unwrap();
    assert_eq!(svc.set_agent_session(&one, "u"), Ok(false));
    assert!(svc.workspace().terminals[0].session_ambiguous);
    assert_eq!(svc.set_agent_session(&two, "u"), Ok(true));
    assert!(!svc.workspace().terminals[1].session_ambiguous);
    let doc: Workspace = serde_json::from_slice(&fs.files()[&file]).unwrap();
    assert!(!doc.terminals[1].session_ambiguous && doc.terminals[0].session_ambiguous);
    assert_eq!(svc.set_agent_session(&two, "u"), Ok(false));
    // What its hook reported stays while it is the same session and is over with the next one.
    let reports = |svc: &mut Service<_>, id: &TermId, session: &str| {
        let typed = zookeepr_proto::model::TypedAgent {
            options: Vec::new(),
            harness: "codex".to_owned(),
            session_id: session.to_owned(),
            path: None,
            seq: 1,
            resumed: false,
        };
        svc.update_terminal(id, |rec| crate::agent::typed::show(rec, &typed))
            .unwrap();
    };
    let shown = |svc: &Service<_>, at: usize| {
        let rec = &svc.workspace().terminals[at];
        rec.typed_agent.as_ref().map(|typed| typed.session_id.clone())
    };
    let (x, y) = (
        "0150dfa9-cfda-469c-aca4-03b1d25b2a8f",
        "7c9e6679-7425-40de-944b-e07fc1f90ae7",
    );
    reports(&mut svc, &one, x);
    assert_eq!(svc.set_agent_session(&two, x), Ok(true));
    assert_eq!(session(&on_disk(&fs), 1), "", "the first pane shows it");
    assert_eq!(svc.set_agent_session(&one, x), Ok(true), "no guess any more");
    assert_eq!(svc.set_agent_session(&one, x), Ok(false));
    assert_eq!(shown(&svc, 0).as_deref(), Some(x));
    assert_eq!(svc.set_agent_session(&one, y), Ok(true));
    assert_eq!(shown(&svc, 0), None);
    reports(&mut svc, &one, x);
    assert_eq!(svc.set_agent_session(&one, y), Ok(true), "it says itself where it is");
    assert_eq!((shown(&svc, 0), session(&on_disk(&fs), 0)), (None, y.to_owned()));
    // One that another pane holds is not this one's, whatever its hook said.
    reports(&mut svc, &two, y);
    assert_eq!(svc.set_agent_session(&two, y), Ok(true));
    assert_eq!((shown(&svc, 1), session(&on_disk(&fs), 1)), (None, String::new()));
    // A shell has no session; an unknown terminal is an error.
    assert_eq!(svc.set_agent_session(&three, "w"), Ok(false));
    assert_eq!(on_disk(&fs)[2], TermKind::Shell);
    assert!(svc.set_agent_session(&TermId::from_u32(9), "w").is_err());
}

/// A change without a core starts no workspace and leaves the file's environment to the next core.
#[test]
fn an_idle_workspace_is_opened_as_it_is() {
    let fs = Arc::new(MapFs::default());
    let file = PathBuf::from("/s/workspace.json");
    let open = || {
        let env = Env {
            fs: fs.clone(),
            clock: Arc::new(Zero),
            pid: 1,
        };
        Service::open_idle(env, file.clone(), || 7).unwrap()
    };
    assert!(open().is_none());
    assert!(fs.files().is_empty());
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = vec![rec(1, TermState::Lost)];
    let bytes = to_bytes(&ws).unwrap();
    fs.files().insert(file.clone(), bytes.clone());
    let mut idle = open().expect("there");
    assert_eq!(fs.files()[&file], bytes);
    let stop = |_: &TerminalRec| Some(TermState::Stopped { reason: "user".into() });
    idle.set_terminal_states(stop).unwrap();
    let doc: Workspace = serde_json::from_slice(&fs.files()[&file]).unwrap();
    assert!(matches!(doc.terminals[0].state, TermState::Stopped { .. }));
}

#[test]
fn random_ids_differ() {
    let mut ids = random_ids();
    let drawn: std::collections::HashSet<u32> = (0..8).map(|_| ids()).collect();
    assert!(drawn.len() > 1);
}

/// A resume that the user's Quit ends within its early window is not taken for one that was lost in it; one a crash
/// ended is, so an agent that brings the computer down is not started again and again.
#[test]
fn a_stop_is_no_loss_of_a_resume_just_launched_and_a_crash_is() {
    for on_purpose in [true, false] {
        relaunch_mark_after(on_purpose);
    }
}

fn relaunch_mark_after(on_purpose: bool) {
    let fs = Arc::new(MapFs::default());
    let env = Env {
        fs: fs.clone(),
        clock: Arc::new(Zero),
        pid: 1,
    };
    let file = PathBuf::from("/s/workspace.json");
    let mut ws = Workspace::new(EnvId::Native, false);
    let mut shell = rec(1, TermState::Running);
    shell.typed_agent = Some(zookeepr_proto::model::TypedAgent {
        harness: "claude".into(),
        session_id: "0150dfa9-cfda-469c-aca4-03b1d25b2a8f".into(),
        path: None,
        seq: 1,
        resumed: true,
        options: Vec::new(),
    });
    ws.terminals = vec![shell];
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    let mut service = Service::open_idle(env, file, || 7).unwrap().expect("there");
    let lost = |_: &TerminalRec| Some(TermState::Lost);
    if on_purpose {
        service.stop_terminals(lost).unwrap();
    } else {
        service.set_terminal_states(lost).unwrap();
    }
    let typed = service.workspace().terminals[0].typed_agent.as_ref().expect("kept");
    assert_eq!(typed.resumed, !on_purpose, "{on_purpose}");
}

fn typed_claude(session: &str, options: &[&str]) -> Option<zookeepr_proto::model::TypedAgent> {
    Some(zookeepr_proto::model::TypedAgent {
        harness: "claude".into(),
        session_id: session.into(),
        path: None,
        seq: 1,
        resumed: false,
        options: options.iter().map(|&option| option.to_owned()).collect(),
    })
}

/// The options of a hand-typed agent and the notes of closed tabs are on disk at once, in their own file, and come back
/// only to the terminal and session they belong to.
#[test]
fn typed_options_and_closed_tabs_survive_the_next_start() {
    let fs = Arc::new(MapFs::default());
    let file = PathBuf::from("/s/workspace.json");
    let start = || {
        let env = Env {
            fs: fs.clone(),
            clock: Arc::new(Zero),
            pid: 1,
        };
        Service::open(env, file.clone(), EnvId::Native, false, || 7).unwrap().0
    };
    let options = |ws: &Workspace, n: usize| {
        let typed = ws.terminals[n].typed_agent.clone();
        typed.expect("typed").options
    };
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = (1..=3).map(|n| rec(n, TermState::Running)).collect();
    ws.terminals[1].typed_agent = typed_claude("one", &[]);
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());

    let mut service = start();
    let first = TermId::from_u32(1);
    let types = |rec: &mut TerminalRec| rec.typed_agent = typed_claude("one", &["--model", "opus"]);
    service.update_terminal(&first, types).unwrap();
    let service = start();
    assert_eq!(options(service.workspace(), 0), ["--model", "opus"]);
    assert!(
        options(service.workspace(), 1).is_empty(),
        "another terminal with the same session"
    );

    // The same terminal, by then with another session.
    let mut ws = service.workspace().clone();
    ws.terminals[0].typed_agent = typed_claude("two", &[]);
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    let mut service = start();
    assert!(options(service.workspace(), 0).is_empty());

    let limits = zookeepr_proto::closed::ClosedLimits { tabs: 9, days: 7 };
    service.close_terminal(&TermId::from_u32(3), 5, limits).unwrap();
    let service = start();
    let closed = &service.workspace().closed;
    assert_eq!(
        closed.iter().map(|note| &note.terminal.id).collect::<Vec<_>>(),
        [&TermId::from_u32(3)]
    );
}

/// Each thing that `marks.json` holds of a terminal is kept where it is the only one, and one without any takes no room.
#[test]
fn every_mark_of_a_terminal_stands_alone() {
    use crate::model::marks_file::Marks;
    use zookeepr_proto::model::InputLeft;
    let plain = || rec(1, TermState::Running);
    let changes: [fn(&mut TerminalRec); 5] = [
        |rec| rec.pinned = true,
        |rec| rec.style.color = Some("clay".to_owned()),
        |rec| rec.program = Some("Dev server".to_owned()),
        |rec| {
            rec.input_left = Some(InputLeft {
                composer: true,
                ..InputLeft::default()
            });
        },
        |rec| {
            rec.input_left = Some(InputLeft {
                unfinished: true,
                ..InputLeft::default()
            });
        },
    ];
    let held = changes.map(|change| {
        let mut ws = Workspace::new(EnvId::Native, false);
        let mut rec = plain();
        change(&mut rec);
        ws.terminals = vec![rec];
        let marks = Marks::of(&ws);
        let mut next = ws.clone();
        next.terminals[0].program = None;
        marks.clone().give(&mut next);
        assert_eq!(next.terminals[0].program, ws.terminals[0].program);
        let marks = serde_json::to_value(marks).unwrap();
        marks["terminals"].as_array().map_or(0, Vec::len)
    });
    assert_eq!(held, [1, 1, 1, 1, 0], "the line itself stands in tabs.json");
}

/// What a core knew of an agent is of no use once another core, which does not read it, ran on: the agent there may be a new
/// one.
#[test]
fn what_was_known_of_an_agent_goes_with_its_status() {
    use crate::model::marks_file::Marks;
    use zookeepr_proto::model::InputLeft;
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = vec![rec(1, TermState::Running)];
    let left = InputLeft {
        worked: true,
        ..InputLeft::default()
    };
    ws.terminals[0].input_left = Some(left);
    let marks = Marks::of(&ws);
    for (later, worked) in [(0, true), (1, false)] {
        let mut next = ws.clone();
        next.terminals[0].input_left = Some(InputLeft::default());
        next.terminals[0].status.seq += later;
        marks.clone().give(&mut next);
        assert_eq!(next.terminals[0].input_left.unwrap().worked, worked, "{later}");
    }
}

/// The next core reads whether the user had a line in each terminal, or that nobody said so.
#[test]
fn what_is_known_of_the_users_lines_survives_the_next_start() {
    let fs = Arc::new(MapFs::default());
    let file = PathBuf::from("/s/workspace.json");
    let start = || {
        let env = Env {
            fs: fs.clone(),
            clock: Arc::new(Zero),
            pid: 1,
        };
        Service::open(env, file.clone(), EnvId::Native, false, || 7).unwrap().0
    };
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = (1..=3).map(|n| rec(n, TermState::Running)).collect();
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    use zookeepr_proto::model::InputLeft;
    let line = |unfinished| {
        Some(InputLeft {
            unfinished,
            ..InputLeft::default()
        })
    };
    let agent = |worked, composer, typed_for| {
        Some(InputLeft {
            unfinished: false,
            worked,
            composer,
            typed_for,
            pending: worked,
        })
    };
    for left in [
        [line(true), line(false), None],
        [None, line(true), line(false)],
        [
            agent(true, false, false),
            agent(false, true, false),
            agent(false, false, true),
        ],
        [agent(true, true, true), line(false), line(false)],
    ] {
        let mut lines = left.into_iter();
        let says = |rec: &mut TerminalRec| {
            rec.input_left = lines.next().unwrap();
            true
        };
        start().update_terminals(says).unwrap();
        let kept: Vec<_> = start().workspace().terminals.iter().map(|rec| rec.input_left).collect();
        assert_eq!(kept, left);
    }
}

/// AC-PERSIST-39: the pins a development build kept in `workspace.json` and in the notes of closed tabs go to `marks.json`
/// once, and neither file has the key again; one that is taken away stays away.
#[test]
fn pins_leave_the_files_the_release_before_reads() {
    use serde_json::{Value, json};
    let fs = Arc::new(MapFs::default());
    let [file, tabs, marks] = ["workspace.json", "tabs.json", "marks.json"].map(|name| Path::new("/s").join(name));
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = [1, 2].map(|n| rec(n, TermState::Lost)).to_vec();
    ws.terminals[1].pinned_here = true;
    let mut closed = rec(3, TermState::Lost);
    closed.pinned_here = true;
    let notes = json!({"version": 1, "closed": [{"closed_ms": 5, "terminal": closed}]});
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    fs.files().insert(tabs.clone(), to_bytes(&notes).unwrap());
    let read = |path: &Path| serde_json::from_slice::<Value>(&fs.files()[path]).unwrap();
    assert_eq!(read(&file)["terminals"][1]["pinned"], true, "as it was written");

    let open = || {
        let env = Env {
            fs: fs.clone(),
            clock: Arc::new(Zero),
            pid: 1,
        };
        Service::open(env, file.clone(), EnvId::Native, false, || 1).unwrap().0
    };
    let pins = |ws: &Workspace| -> Vec<bool> {
        let closed = ws.closed.iter().map(|note| note.terminal.pinned);
        ws.terminals.iter().map(|rec| rec.pinned).chain(closed).collect()
    };
    fs.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        pins(open().workspace()),
        [true, false, true],
        "also where nothing can be written"
    );
    assert_eq!(read(&file)["terminals"][1]["pinned"], true, "and nothing is lost");
    fs.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut svc = open();
    // Pinned tabs stand first, whoever wrote the file (AC-TABS-43).
    assert_eq!(pins(svc.workspace()), [true, false, true]);
    for path in [&file, &tabs] {
        assert!(!read(path).to_string().contains("pinned"), "{}", path.display());
    }
    assert_eq!(read(&marks)["terminals"].as_array().map(Vec::len), Some(2));
    svc.update_terminal(&TermId::from_u32(2), |rec| rec.pinned = false)
        .unwrap();
    drop(svc);
    assert_eq!(pins(open().workspace()), [false, false, true]);
}

/// AC-PERSIST-40: a `marks.json` or `tabs.json` that a newer build wrote stays as it is until something in it changes; then
/// it is kept beside the new one, and what the user says from then on is there at the next start.
#[test]
fn an_unread_file_beside_the_workspace_is_kept_and_what_comes_after_too() {
    let fs = Arc::new(MapFs::default());
    let [file, tabs, marks] = ["workspace.json", "tabs.json", "marks.json"].map(|name| Path::new("/s").join(name));
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = vec![rec(1, TermState::Lost)];
    ws.terminals[0].typed_agent = typed_claude("one", &[]);
    fs.files().insert(file.clone(), to_bytes(&ws).unwrap());
    let newer = |what: &str| format!(r#"{{"version":99,"{what}":[]}}"#).into_bytes();
    fs.files().insert(tabs.clone(), newer("tabs"));
    fs.files().insert(marks.clone(), newer("marks"));
    fs.files().insert(crate::store::bak_path(&marks), newer("before"));
    let open = || {
        let env = Env {
            fs: fs.clone(),
            clock: Arc::new(Zero),
            pid: 1,
        };
        Service::open(env, file.clone(), EnvId::Native, false, || 1).unwrap().0
    };
    let kept = |path: &Path| fs.files().get(&crate::store::quarantine_name(path, 0, 0)).cloned();

    let mut svc = open();
    let typed = svc.workspace().terminals[0].typed_agent.as_ref().unwrap();
    assert!(
        crate::agent::options::are_unknown(&typed.options),
        "nobody knows what `tabs.json` says of them"
    );
    let id = TermId::from_u32(1);
    svc.update_terminal(&id, |rec| rec.size = (90, 30)).unwrap();
    assert_eq!(
        (kept(&marks), &fs.files()[&marks]),
        (None, &newer("marks")),
        "untouched"
    );
    for pinned in [true, false, true] {
        svc.update_terminal(&id, |rec| rec.pinned = pinned).unwrap();
    }
    drop(svc);
    assert_eq!(kept(&marks), Some(newer("marks")));
    assert_eq!(kept(&crate::store::bak_path(&marks)), Some(newer("before")));
    assert_eq!(
        (kept(&tabs), &fs.files()[&tabs]),
        (None, &newer("tabs")),
        "nothing in it changed"
    );
    assert!(open().workspace().terminals[0].pinned);
}
