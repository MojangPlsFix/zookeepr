//! IO around the pure model: filesystem checks and `workspace.json` persistence through [`crate::store`].
//!
//! Every handler works on a clone and swaps it in only after the write succeeded, so a failed publication
//! leaves both the file and the in-memory state as they were.

use std::fmt;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{
    AgentStatus, EnvId, EnvPath, GitStatus, Group, ProjectEvent, ProjectView, TermId, TermKind, TermState, TerminalRec,
    Worktree,
};

use super::groups::Choices;
use super::path::{PathStyle, normalize};
use super::workspace::{AddOutcome, RemoveOutcome, Workspace};
use super::worktrees::{GitRoot, Listed, SyncOutcome};
use crate::store::{Env, LoadError, LoadReport, PublishError, Schema, Source, Writer, load, to_bytes};

const SCHEMA: Schema = Schema {
    current: super::VERSION,
    ladder: super::migrate::LADDER,
};

/// The physical spelling of `path` (symlinks resolved), normalised in `style`; `None` when it cannot be resolved.
fn physical(style: PathStyle, path: &str) -> Option<String> {
    let real = std::fs::canonicalize(path).ok()?;
    normalize(style, &real.to_string_lossy()).ok()
}

/// A handler result with the events to broadcast.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome<T> {
    pub value: T,
    pub events: Vec<ProjectEvent>,
}

#[derive(Debug)]
pub enum OpenError {
    Load(LoadError),
    Serialize(serde_json::Error),
    Publish(PublishError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::Load(e) => e.fmt(f),
            OpenError::Serialize(e) => write!(f, "cannot serialize the initial workspace: {e}"),
            OpenError::Publish(e) => write!(f, "cannot publish the initial workspace: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Random id bits: every `RandomState` carries fresh random keys.
pub fn random_ids() -> impl FnMut() -> u32 {
    || fold(RandomState::new().build_hasher().finish())
}

/// Both halves of a 64-bit hash, so no entropy is dropped.
fn fold(bits: u64) -> u32 {
    (bits ^ (bits >> 32)) as u32
}

#[cfg(test)]
mod tests {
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
}

/// Whether a change must be on disk before the call returns.
#[derive(Clone, Copy)]
enum Durability {
    Sync,
    Debounced,
}

pub struct Service<I> {
    ws: Workspace,
    writer: Arc<Writer>,
    ids: I,
}

fn internal(e: impl fmt::Display) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, format!("cannot persist workspace.json: {e}"))
}

impl<I: FnMut() -> u32> Service<I> {
    /// Loads `file` (with `.bak` recovery). Nothing usable starts an empty workspace that is published at once,
    /// so `workspace.json` always exists afterwards; a clean primary or a `.bak` recovery writes nothing.
    pub fn open(
        env: Env,
        file: PathBuf,
        env_id: EnvId,
        windows_host: bool,
        ids: I,
    ) -> Result<(Self, LoadReport), OpenError> {
        let loaded = load::<Workspace>(&env, &file, &SCHEMA).map_err(OpenError::Load)?;
        let writer = Writer::new(env, file);
        let mut ws = loaded
            .value
            .unwrap_or_else(|| Workspace::new(env_id.clone(), windows_host));
        ws.adopt(env_id, windows_host);
        if loaded.report.source == Source::Empty {
            let bytes = to_bytes(&ws).map_err(OpenError::Serialize)?;
            writer.commit(&bytes).map_err(OpenError::Publish)?;
        }
        Ok((Self { ws, writer, ids }, loaded.report))
    }

    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    /// Sets the home folder that `project add` paths starting with `~` or without a root begin at.
    pub fn set_home(&mut self, home: &str) {
        self.ws.set_home(home);
    }

    pub fn writer(&self) -> &Arc<Writer> {
        &self.writer
    }

    /// Runs `f` on a copy; when the document changed, publishes the copy, and only then adopts it (runtime git
    /// facts are adopted without a write).
    fn apply<T>(
        &mut self,
        durability: Durability,
        f: impl FnOnce(&mut Workspace, &mut I) -> Result<(T, Vec<ProjectEvent>), ErrorBody>,
    ) -> Result<Outcome<T>, ErrorBody> {
        let mut next = self.ws.clone();
        let (value, events) = f(&mut next, &mut self.ids)?;
        if !next.same_document(&self.ws) {
            let bytes = to_bytes(&next).map_err(internal)?;
            match durability {
                Durability::Sync => self.writer.commit(&bytes).map_err(internal)?,
                Durability::Debounced => self.writer.schedule(bytes),
            }
        }
        self.ws = next;
        Ok(Outcome { value, events })
    }

    /// [`Workspace::resolve_path`] against the real filesystem.
    pub fn resolve_path(&self, raw: &str) -> Result<EnvPath, ErrorBody> {
        let style = self.ws.style();
        self.ws.resolve_path(raw, |p| physical(style, p))
    }

    /// [`Workspace::in_a_worktree`] against the real filesystem.
    pub fn in_a_worktree(&self, dir: &str) -> bool {
        let style = self.ws.style();
        self.ws.in_a_worktree(dir, |p| physical(style, p))
    }

    /// `project add`. The path (relative to home or `~/…` as typed, [`Workspace::resolve_path`]) must be an
    /// existing directory. Without `folder`, the caller resolves the
    /// repository first ([`Service::add_git_project`]); here the request is refused with `not_a_repo` and the
    /// `--folder` hint.
    pub fn add_project(
        &mut self,
        path: &str,
        name: Option<&str>,
        folder: bool,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        let root = self.resolve_path(path)?;
        if !Path::new(root.as_str()).is_dir() {
            return Err(ErrorBody::new(
                ErrorCode::PathNotFound,
                format!("{root} is not an existing directory"),
            ));
        }
        if !folder {
            return Err(
                ErrorBody::new(ErrorCode::NotARepo, format!("{root} is not a git repository"))
                    .with_hint("pass --folder to add a plain folder"),
            );
        }
        let style = self.ws.style();
        self.apply(Durability::Sync, |ws, ids| {
            let AddOutcome { project, events, .. } = ws.add_folder(root.as_str(), name, ids, |p| physical(style, p))?;
            Ok((project, events))
        })
    }

    /// `project add` of a repository that project resolution (M2.G2) found: idempotent on its main checkout,
    /// physically compared.
    pub fn add_git_project(&mut self, repo: &GitRoot, name: Option<&str>) -> Result<Outcome<ProjectView>, ErrorBody> {
        let style = self.ws.style();
        self.apply(Durability::Sync, |ws, ids| {
            let AddOutcome { project, events, .. } = ws.add_git(repo, name, ids, |p| physical(style, p))?;
            Ok((project, events))
        })
    }

    pub fn list_projects(&self) -> Vec<ProjectView> {
        self.ws.list()
    }

    pub fn remove_project(&mut self, reference: &str) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let RemoveOutcome {
                terminals_closed,
                events,
            } = ws.remove(reference)?;
            Ok((terminals_closed, events))
        })
    }

    pub fn update_project_order(&mut self, reference: &str, position: u32) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.update_order(reference, position)?))
        })
    }

    /// `worktree list [--project P]`.
    pub fn worktrees(&self, reference: Option<&str>) -> Result<Vec<Worktree>, ErrorBody> {
        self.ws.worktrees(reference)
    }

    /// `worktree.update {id, order}`, durable like `project.update`.
    pub fn update_worktree_order(&mut self, reference: &str, position: u32) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.update_worktree_order(reference, position)?))
        })
    }

    /// A successful git listing of a project (M2.G3). Dropping vanished worktrees forgets their terminal records,
    /// which decides resume: durable before it returns. Facts alone are not written.
    pub fn sync_worktrees(&mut self, reference: &str, listed: &[Listed]) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let SyncOutcome {
                terminals_closed,
                events,
            } = ws.sync_worktrees(reference, listed)?;
            Ok((terminals_closed, events))
        })
    }

    /// `worktree.hide` / unhide: durable before it returns (hiding forgets terminal records, which decides resume).
    pub fn set_worktree_hidden(&mut self, reference: &str, hidden: bool) -> Result<Outcome<Vec<TermId>>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            let SyncOutcome {
                terminals_closed,
                events,
            } = ws.set_worktree_hidden(reference, hidden)?;
            Ok((terminals_closed, events))
        })
    }

    /// A worktree's git status (M2.G4): runtime only, never written.
    pub fn set_worktree_status(
        &mut self,
        reference: &str,
        status: Option<GitStatus>,
    ) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| {
            Ok(((), ws.set_worktree_status(reference, status)?))
        })
    }

    /// Terminal creation is resume-relevant: durable before it returns.
    pub fn add_terminal(&mut self, rec: TerminalRec) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.add_terminal(rec)?)))
    }

    pub fn remove_terminal(&mut self, id: &TermId) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Sync, |ws, _| Ok(((), ws.remove_terminal(id)?)))
    }

    /// Lifecycle transitions (start reconcile, stop, restart, shutdown): every record for which `next` returns a
    /// new state takes it. State changes decide resume eligibility, so they are durable before this returns; on
    /// a failed write neither the file nor the records change. Returns the ids that changed, in record order. A
    /// record that stops running ends its agent's working or blocked turn as an exit (D38) at its last known time.
    pub fn set_terminal_states(
        &mut self,
        mut next: impl FnMut(&TerminalRec) -> Option<TermState>,
    ) -> Result<Vec<TermId>, ErrorBody> {
        let mut ws = self.ws.clone();
        let mut changed = Vec::new();
        for rec in &mut ws.terminals {
            if let Some(state) = next(rec).filter(|state| *state != rec.state) {
                if rec.state == TermState::Running {
                    let at = rec.status.since_ms;
                    crate::status::apply(&mut rec.status, crate::status::Event::Exited, true, at);
                }
                rec.state = state;
                changed.push(rec.id.clone());
            }
        }
        if !changed.is_empty() {
            self.writer
                .commit(&to_bytes(&ws).map_err(internal)?)
                .map_err(internal)?;
            self.ws = ws;
        }
        Ok(changed)
    }

    /// A resume-relevant change to one record (state, retry, argv, process): durable before it returns; an
    /// unchanged record writes nothing.
    pub fn update_terminal(&mut self, id: &TermId, change: impl FnOnce(&mut TerminalRec)) -> Result<(), ErrorBody> {
        let at = self.terminal_at(id)?;
        let mut next = self.ws.clone();
        change(&mut next.terminals[at]);
        if next.terminals[at] == self.ws.terminals[at] {
            return Ok(());
        }
        self.swap_in(Durability::Sync, next)
    }

    /// Tab order is cosmetic: debounced.
    pub fn move_tab(&mut self, id: &TermId, index: usize) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| Ok(((), ws.move_tab(id, index)?)))
    }

    /// `project rename` (M2.P8): alias, icon and colour are cosmetic, so debounced like every metadata change
    /// below. An image icon must be an existing file.
    pub fn rename_project(
        &mut self,
        reference: &str,
        name: Option<&str>,
        choices: Choices<'_>,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            ws.rename_project(reference, name, choices, is_file)
        })
    }

    /// `worktree rename`.
    pub fn rename_worktree(&mut self, reference: &str, name: &str) -> Result<Outcome<Worktree>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| ws.rename_worktree(reference, name))
    }

    /// `worktree move --group`.
    pub fn move_worktree(&mut self, reference: &str, group: &str) -> Result<Outcome<Worktree>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| ws.move_worktree(reference, group))
    }

    /// `group create`.
    pub fn create_group(
        &mut self,
        project: &str,
        name: &str,
        choices: Choices<'_>,
    ) -> Result<Outcome<Group>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            ws.create_group(project, name, choices, is_file)
        })
    }

    /// `group rename`: the members follow in the same write.
    pub fn rename_group(
        &mut self,
        project: &str,
        group: &str,
        name: Option<&str>,
        choices: Choices<'_>,
    ) -> Result<Outcome<Group>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            ws.rename_group(project, group, name, choices, is_file)
        })
    }

    /// `group remove`: the members stay, unassigned.
    pub fn remove_group(&mut self, project: &str, group: &str) -> Result<Outcome<()>, ErrorBody> {
        self.apply(Durability::Debounced, |ws, _| {
            Ok(((), ws.remove_group(project, group)?))
        })
    }
}

/// Whether `path` names an existing file (symlinks followed): an image icon's check.
fn is_file(path: &str) -> bool {
    Path::new(path).is_file()
}

/// The worktree a terminal started in `cwd` belongs to: the deepest one at or above it.
fn worktree_of(ws: &Workspace, cwd: &EnvPath) -> Option<EnvPath> {
    ws.projects
        .iter()
        .flat_map(|p| &p.worktrees)
        .map(|w| &w.path)
        .filter(|w| contains(ws.style(), w.as_str(), cwd.as_str()))
        .max_by_key(|w| w.as_str().len())
        .cloned()
}

/// Whether `path` is `root` or below it, component-wise in `style`: `\` separates only on Windows, where case
/// does not matter. Both are absolute and normalised.
pub(crate) fn contains(style: PathStyle, root: &str, path: &str) -> bool {
    let absolute = |s: &str| match style {
        PathStyle::Posix => s.starts_with('/'),
        PathStyle::Windows => true,
    };
    if !absolute(root) || !absolute(path) {
        return false;
    }
    fn parts(style: PathStyle, s: &str) -> Vec<&str> {
        s.split(|c| style.is_sep(c)).filter(|p| !p.is_empty()).collect()
    }
    let (root, path) = (parts(style, root), parts(style, path));
    path.len() >= root.len()
        && root.iter().zip(&path).all(|(a, b)| match style {
            PathStyle::Posix => a == b,
            PathStyle::Windows => a
                .chars()
                .flat_map(char::to_lowercase)
                .eq(b.chars().flat_map(char::to_lowercase)),
        })
}

fn terminal_not_found(id: &TermId) -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}"))
}

/// Terminal records of the daemon's terminals, inside a project's worktree or not.
impl<I: FnMut() -> u32> Service<I> {
    /// Publishes `next` and only then adopts it.
    fn swap_in(&mut self, durability: Durability, next: Workspace) -> Result<(), ErrorBody> {
        let bytes = to_bytes(&next).map_err(internal)?;
        match durability {
            Durability::Sync => self.writer.commit(&bytes).map_err(internal)?,
            Durability::Debounced => self.writer.schedule(bytes),
        }
        self.ws = next;
        Ok(())
    }

    fn terminal_at(&self, id: &TermId) -> Result<usize, ErrorBody> {
        self.ws
            .terminals
            .iter()
            .position(|t| t.id == *id)
            .ok_or_else(|| terminal_not_found(id))
    }

    /// `terminal.new`: records the terminal, durable before it returns. It belongs to the deepest project worktree
    /// at or above its start cwd (appended to that worktree's tab order, whose project is upserted); outside every
    /// project its start cwd stands for the worktree.
    pub fn record_terminal(&mut self, mut rec: TerminalRec) -> Result<Outcome<()>, ErrorBody> {
        let cwd = self
            .ws
            .normalize_path(rec.start_cwd.as_str())
            .unwrap_or_else(|_| rec.start_cwd.clone());
        if let Some(worktree) = worktree_of(&self.ws, &cwd) {
            rec.worktree = worktree;
            return self.add_terminal(rec);
        }
        if self.ws.terminals.iter().any(|t| t.id == rec.id) {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                format!("terminal {} exists", rec.id),
            ));
        }
        rec.worktree = cwd;
        let mut next = self.ws.clone();
        next.terminals.push(rec);
        self.swap_in(Durability::Sync, next)?;
        Ok(Outcome {
            value: (),
            events: Vec::new(),
        })
    }

    /// `terminal.close`: forgets the record and its place in the tab order, durable before it returns.
    pub fn forget_terminal(&mut self, id: &TermId) -> Result<Outcome<()>, ErrorBody> {
        let mut next = self.ws.clone();
        let events = next.remove_terminal(id)?;
        self.swap_in(Durability::Sync, next)?;
        Ok(Outcome { value: (), events })
    }

    /// The shell's last reported cwd (cosmetic, debounced). Returns whether it changed.
    pub fn set_terminal_cwd(&mut self, id: &TermId, cwd: &str) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        if self.ws.terminals[at]
            .last_cwd
            .as_ref()
            .is_some_and(|last| last.as_str() == cwd)
        {
            return Ok(false);
        }
        let mut next = self.ws.clone();
        next.terminals[at].last_cwd = Some(EnvPath(cwd.to_owned()));
        self.swap_in(Durability::Debounced, next)?;
        Ok(true)
    }

    /// The terminal's agent status (M3.A1, debounced). Returns whether it changed.
    pub fn set_terminal_status(&mut self, id: &TermId, status: &AgentStatus) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        if self.ws.terminals[at].status == *status {
            return Ok(false);
        }
        let mut next = self.ws.clone();
        next.terminals[at].status = status.clone();
        self.swap_in(Durability::Debounced, next)?;
        Ok(true)
    }

    /// An agent's captured session id (Codex, M3.A7), durable: resume reads it. An id another record already holds
    /// is never bound twice (D40): this record's id is cleared instead. A bound id is no guess: the record loses
    /// its `session_ambiguous` label. Returns whether it changed.
    pub fn set_agent_session(&mut self, id: &TermId, session: &str) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        let holds =
            |rec: &TerminalRec| matches!(&rec.kind, TermKind::Agent { session_id, .. } if session_id == session);
        let taken = self.ws.terminals.iter().any(|rec| rec.id != *id && holds(rec));
        let wanted = if taken { "" } else { session };
        let rec = &self.ws.terminals[at];
        let ambiguous = rec.session_ambiguous && wanted.is_empty();
        match &rec.kind {
            TermKind::Agent { session_id, .. } if session_id != wanted || rec.session_ambiguous != ambiguous => {}
            _ => return Ok(false),
        }
        let mut next = self.ws.clone();
        let rec = &mut next.terminals[at];
        if let TermKind::Agent { session_id, .. } = &mut rec.kind {
            wanted.clone_into(session_id);
        }
        rec.session_ambiguous = ambiguous;
        self.swap_in(Durability::Sync, next)?;
        Ok(true)
    }

    /// `terminal.update {title}` (cosmetic, debounced); `None` clears it. Returns whether it changed.
    pub fn rename_terminal(&mut self, id: &TermId, title: Option<&str>) -> Result<bool, ErrorBody> {
        let at = self.terminal_at(id)?;
        if self.ws.terminals[at].title_user.as_deref() == title {
            return Ok(false);
        }
        let mut next = self.ws.clone();
        next.terminals[at].title_user = title.map(str::to_owned);
        self.swap_in(Durability::Debounced, next)?;
        Ok(true)
    }

    /// `terminal.update {order}` (cosmetic, debounced): moves the terminal to `order` (clamped) among the records of
    /// its worktree, which keep the slots they had in the record list. A project worktree's tab order follows,
    /// and its project is upserted. `value` says whether anything moved.
    pub fn move_terminal(&mut self, id: &TermId, order: usize) -> Result<Outcome<bool>, ErrorBody> {
        let at = self.terminal_at(id)?;
        let worktree = self.ws.terminals[at].worktree.clone();
        let slots: Vec<usize> = (0..self.ws.terminals.len())
            .filter(|&i| self.ws.terminals[i].worktree == worktree)
            .collect();
        let from = slots.iter().position(|&i| i == at).unwrap_or_default();
        let to = order.min(slots.len() - 1);
        if from == to {
            return Ok(Outcome {
                value: false,
                events: Vec::new(),
            });
        }
        let mut next = self.ws.clone();
        let mut group: Vec<TerminalRec> = slots.iter().map(|&i| next.terminals[i].clone()).collect();
        let moved = group.remove(from);
        group.insert(to, moved);
        let ids: Vec<TermId> = group.iter().map(|t| t.id.clone()).collect();
        for (&slot, rec) in slots.iter().zip(group) {
            next.terminals[slot] = rec;
        }
        let mut events = Vec::new();
        let env = next.env.clone();
        for project in &mut next.projects {
            if let Some(meta) = project.worktrees.iter_mut().find(|w| w.path == worktree) {
                meta.tab_order.clone_from(&ids);
                events.push(ProjectEvent::Upsert {
                    project: Box::new(ProjectView {
                        env: env.clone(),
                        project: project.clone(),
                    }),
                });
            }
        }
        self.swap_in(Durability::Debounced, next)?;
        Ok(Outcome { value: true, events })
    }
}

#[cfg(test)]
mod worktree_tests {
    use super::{PathStyle, contains};

    #[test]
    fn a_worktree_contains_itself_and_what_is_below_it_only() {
        let (p, w) = (PathStyle::Posix, PathStyle::Windows);
        assert!(contains(p, "/r", "/r"));
        assert!(contains(p, "/r", "/r/src"));
        assert!(!contains(p, "/r", "/rs"));
        assert!(!contains(p, "/r/src", "/r"));
        // A relative side is never inside, whichever side it is.
        assert!(!contains(p, "/r", "r/src"));
        assert!(!contains(p, "r", "/r/src"));
        assert!(contains(p, "/", "/r"));
        assert!(contains(w, r"C:\", r"C:\r"));
        assert!(contains(w, r"C:\r", r"C:\r\src"));
        assert!(!contains(w, r"C:\r", r"C:\rs"));
    }

    #[test]
    fn a_backslash_separates_only_on_windows() {
        assert!(!contains(PathStyle::Posix, "/src/repo", r"/src/repo\other"));
        assert!(contains(PathStyle::Windows, r"C:\src\repo", r"C:\src\repo\other"));
    }

    #[test]
    fn windows_paths_compare_ignoring_case() {
        assert!(contains(PathStyle::Windows, r"C:\Src\Repo", r"c:\src\REPO\x"));
        assert!(!contains(PathStyle::Posix, "/Src", "/src/x"));
    }
}
