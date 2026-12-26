//! The wire records of the registry's terminals: live (`record`), from an earlier run (`dormant`), and their `upsert` event.

use super::*;

impl Terminals {
    /// Terminal `id`'s record as its next `upsert` would say it; `None` once its tab is gone.
    pub fn current(&self, id: &TerminalId) -> Option<TerminalInfo> {
        match self.find(id) {
            Ok(entry) => {
                let info = lock(&entry.info);
                (!info.removed).then(|| record(id, &info, &self.facts))
            }
            Err(_) => self.persisted(id).map(|rec| dormant(&rec, &self.facts)),
        }
    }
}

/// `info` of terminal `entry` with what runs in it now: the program in front, and the jobs in the background of a shell. A
/// suspended program that comes back, by its own record or as the agent typed into the shell, is no job.
pub(super) fn with_programs(info: TerminalInfo, entry: &Entry, seen: &Processes) -> TerminalInfo {
    if !info.running {
        return info;
    }
    let proc = Path::new(PROC);
    let foreground = entry.session.foreground(proc, seen);
    let resumes = entry.program.as_ref().and_then(|watch| watch.resumes());
    let mut jobs = Vec::new();
    if info.kind == TerminalKind::Shell {
        jobs = entry.session.jobs(proc, seen, resumes);
        let agent = info.harness.as_deref().filter(|key| foreground.as_deref() != Some(key));
        if let Some(at) = agent.and_then(|key| jobs.iter().position(|job| job == key)) {
            jobs.remove(at);
        }
    }
    let latest = info.kind == TerminalKind::Command && info.harness.as_deref().is_some_and(resumes_latest);
    TerminalInfo {
        foreground,
        jobs,
        resumable: resumes.is_some() || latest,
        ..info
    }
}

pub(super) fn record(id: &TerminalId, info: &Info, facts: &Facts) -> TerminalInfo {
    let title = info
        .user_title
        .as_deref()
        .or(Some(info.vt_title.as_str()).filter(|title| !title.is_empty()))
        .unwrap_or(&info.program);
    TerminalInfo {
        id: id.clone(),
        title: title.to_owned(),
        env: facts.env.to_string(),
        cwd: info.cwd.clone(),
        worktree: info.worktree.clone(),
        kind: info.kind,
        harness: info.harness.clone(),
        running: info.exit.is_none(),
        // A terminal queued to start again (a spawned agent the user quit, now a shell) shows no exit: an exit 0
        // would close its tab.
        exit_code: info
            .exit
            .and_then(|exit| exit.code)
            .filter(|_| info.state != Some(TermState::Pending)),
        persistence: facts.persistence.get(),
        foreground: None,
        jobs: Vec::new(),
        resumable: false,
        status: status_view(&info.status),
        state: info.state.clone(),
        last_active_ms: Some(info.last_active_ms),
        // A shell's session is its typed agent's, and goes with it.
        sessions: if info.kind == TerminalKind::Shell && info.typed.is_none() {
            0
        } else {
            info.sessions
        },
    }
}

/// A record of an earlier run (not running in this one): titled like a live terminal, at its last cwd.
pub(super) fn dormant(rec: &TerminalRec, facts: &Facts) -> TerminalInfo {
    let (kind, harness) = match &rec.kind {
        TermKind::Shell => (TerminalKind::Shell, None),
        TermKind::Agent { harness, .. } => (TerminalKind::Command, Some(harness.clone())),
        TermKind::Command { .. } => (TerminalKind::Command, None),
        TermKind::Unknown => (TerminalKind::Unknown, None),
    };
    let program = harness.clone().unwrap_or_else(|| {
        let argv: Vec<OsString> = rec.argv.iter().take(1).map(OsString::from).collect();
        program_name(&argv)
    });
    TerminalInfo {
        id: rec.id.clone(),
        title: rec.title_user.clone().unwrap_or(program),
        env: facts.env.to_string(),
        cwd: rec.last_cwd.as_ref().unwrap_or(&rec.start_cwd).as_str().to_owned(),
        worktree: rec.worktree.as_str().to_owned(),
        kind,
        harness,
        running: false,
        exit_code: match rec.state {
            TermState::Exited { code } => code,
            _ => None,
        },
        persistence: facts.persistence.get(),
        foreground: None,
        jobs: Vec::new(),
        resumable: false,
        status: status_view(&rec.status),
        state: Some(rec.state.clone()),
        last_active_ms: None,
        sessions: u32::from(rec.typed_agent.is_some() || holds_session(&rec.kind)),
    }
}

/// Whether an agent's record names its session.
pub(super) fn holds_session(kind: &TermKind) -> bool {
    matches!(kind, TermKind::Agent { session_id, .. } if !session_id.is_empty())
}

/// The record's status: none until the program first reported one.
fn status_view(status: &AgentStatus) -> Option<StatusView> {
    (status.seq > 0).then(|| status::view(status))
}

pub(super) fn upsert(record: &TerminalInfo) -> EventBody {
    EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: serde_json::to_value(record).unwrap_or_default(),
    }
}
