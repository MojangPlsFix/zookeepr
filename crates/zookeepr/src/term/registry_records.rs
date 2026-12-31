//! The wire records of the registry's terminals: live (`record`), from an earlier run (`dormant`), and their `upsert` event.

use zookeepr_proto::model::{Choice, HARNESS_UNSUPPORTED, parse_color, parse_icon};
use zookeepr_proto::msg::{Lost, MULTIPLEXERS};
use zookeepr_proto::terminal::Detached;

use super::*;
use crate::pty::{self, Shell};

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

    /// `terminal.detached`: what the user left running outside every terminal, or past its terminal's end, that ends with
    /// the PTY holders. Read now.
    pub fn detached(&self) -> Detached {
        self.detached_among(&Processes::default())
    }

    fn detached_among(&self, seen: &Processes) -> Detached {
        let Some(holders) = self.holders.get() else {
            return Detached::default();
        };
        let entries = self.lock().entries.clone();
        let is_shell = |entry: &&Arc<Entry>| {
            let info = lock(&entry.info);
            info.exit.is_none() && info.kind == TerminalKind::Shell
        };
        let shells: Vec<Shell> = entries.iter().filter(is_shell).map(|entry| shell(entry)).collect();
        let (pids, units) = holders.units();
        Detached {
            programs: pty::detached(&shells, &pids, &units, Path::new(PROC), seen),
        }
    }

    /// The names of the agents and programs that a stop ends and the next start does not bring back; `resumes`: it resumes
    /// what it can ([`TerminalInfo::lost`]).
    pub fn ending(&self, resumes: bool) -> Vec<String> {
        let seen = Processes::default();
        let mut names = Vec::new();
        for t in self.list_among(&seen) {
            if let Some(Lost::Agent(name) | Lost::Program(name)) = t.lost(resumes) {
                names.push(name.to_owned());
            }
            names.extend(t.jobs);
        }
        names.extend(self.detached_among(&seen).programs);
        names
    }
}

/// The look a new terminal is given, once [`crate::ipc::term_ops::placed`] has checked it.
pub(super) fn chosen(icon: Option<String>, color: Option<String>) -> Style {
    fn set<T>(choice: Result<Choice<T>, String>) -> Option<T> {
        match choice {
            Ok(Choice::Set(chosen)) => Some(chosen),
            Ok(Choice::Clear) | Err(_) => None,
        }
    }
    Style {
        icon: icon.and_then(|text| set(parse_icon(&text))),
        color: color.and_then(|text| set(parse_color(&text))),
    }
}

fn shell(entry: &Entry) -> Shell {
    Shell {
        pid: entry.session.pid(),
        known: entry.program.as_ref().and_then(|watch| watch.resumes()),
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
    let resumes = shell(entry).known;
    let mut jobs = Vec::new();
    if info.kind == TerminalKind::Shell {
        jobs = pty::jobs_of(shell(entry), proc, seen);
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

/// What is told of a tab that does not run and is in `state`: that its `agent`'s harness is not supported, when nothing
/// else is to come of it. A tab that ended with 0 closes as any other.
fn told(agent: Option<&str>, state: Option<TermState>) -> Option<TermState> {
    let ended = matches!(state, Some(TermState::Exited { code: Some(0) }));
    if ended || agent.is_none_or(|key| Harness::from_key(key).is_some()) {
        return state;
    }
    Some(TermState::Stopped {
        reason: HARNESS_UNSUPPORTED.to_owned(),
    })
}

/// [`TerminalInfo::program`] of `info`.
fn own_program(info: &Info) -> Option<String> {
    if info.kind != TerminalKind::Command || info.harness.is_some() {
        return None;
    }
    if MULTIPLEXERS.contains(&info.program.as_str()) {
        return Some(String::new());
    }
    let given = info.user_title.as_ref().or(info.label.as_ref());
    Some(given.unwrap_or(&info.program).clone())
}

pub(super) fn record(id: &TerminalId, info: &Info, facts: &Facts) -> TerminalInfo {
    let title = info
        .user_title
        .as_deref()
        .or(Some(info.vt_title.as_str()).filter(|title| !title.is_empty()))
        // What came back in its place is the shell.
        .or(info.label.as_deref().filter(|_| info.kind != TerminalKind::Shell))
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
        file: own_program(info).map(|_| info.program.clone()),
        program: own_program(info),
        jobs: Vec::new(),
        resumable: false,
        status: status_view(&info.status),
        state: match info.exit {
            Some(exit) if exit.code != Some(0) && info.kind == TerminalKind::Command => {
                told(info.harness.as_deref(), info.state.clone())
            }
            _ => info.state.clone(),
        },
        last_active_ms: Some(info.last_active_ms),
        // A shell's session is its typed agent's, and goes with it.
        sessions: if info.kind == TerminalKind::Shell && info.typed.is_none() {
            0
        } else {
            info.sessions
        },
        held: info.held.clone(),
        command: info.command,
        pinned: info.pinned,
        quiet: info.marks.quiet,
        style: info.style.clone(),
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
    let state = told(harness.as_deref(), Some(rec.state.clone()));
    TerminalInfo {
        id: rec.id.clone(),
        title: rec.title_user.clone().or(rec.program.clone()).unwrap_or(program),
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
        program: None,
        file: None,
        jobs: Vec::new(),
        resumable: false,
        status: status_view(&rec.status),
        state,
        last_active_ms: None,
        sessions: u32::from(rec.typed_agent.is_some() || holds_session(&rec.kind)),
        held: Vec::new(),
        command: None,
        pinned: rec.pinned,
        quiet: rec.quiet,
        style: rec.style.clone(),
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

/// The display facts as VT colours; palette entries the app did not send keep their defaults.
pub(super) fn colors(display: &Display) -> Colors {
    let rgb = |c: &zookeepr_proto::msg::Rgb| Rgb {
        r: c.0[0],
        g: c.0[1],
        b: c.0[2],
    };
    let mut colors = Colors {
        foreground: rgb(&display.fg),
        background: rgb(&display.bg),
        cursor: rgb(&display.cursor),
        ..Colors::ZOOKEEPR_OLED
    };
    for (slot, color) in colors.ansi.iter_mut().zip(&display.palette) {
        *slot = rgb(color);
    }
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_of_an_unsupported_agent_says_so_until_it_ended_well() {
        let ended = |code| Some(TermState::Exited { code });
        let unsupported = Some(TermState::Stopped {
            reason: HARNESS_UNSUPPORTED.to_owned(),
        });
        let gone = Some(Harness::Test.key());
        for state in [Some(TermState::Lost), ended(Some(1)), ended(None), None] {
            assert_eq!(told(gone, state.clone()), unsupported);
            assert_eq!(told(Some("later"), state.clone()), unsupported);
            assert_eq!(
                told(
                    crate::agent::harness::supported().next().map(Harness::key),
                    state.clone()
                ),
                state
            );
            assert_eq!(told(None, state.clone()), state, "no agent");
        }
        assert_eq!(told(gone, ended(Some(0))), ended(Some(0)));
    }
}
