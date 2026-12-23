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
    // A shell has no session; an unknown terminal is an error.
    assert_eq!(svc.set_agent_session(&three, "w"), Ok(false));
    assert_eq!(on_disk(&fs)[2], TermKind::Shell);
    assert!(svc.set_agent_session(&TermId::from_u32(9), "w").is_err());
}

#[test]
fn random_ids_differ() {
    let mut ids = random_ids();
    let drawn: std::collections::HashSet<u32> = (0..8).map(|_| ids()).collect();
    assert!(drawn.len() > 1);
}
