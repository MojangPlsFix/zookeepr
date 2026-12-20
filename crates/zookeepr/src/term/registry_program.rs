//! Every terminal's OSC 7577 records (DECISIONS 2026-12-20 "Programs resume through OSC 7577"; the decisions live in
//! [`crate::resume::program`] and [`crate::resume::osc7577`]): a terminal gets a fresh random token in
//! `OSC7577_TOKEN` for its first process at every start, and each report authenticated by it, whose owner runs as
//! this user below that process, updates the terminal's records, saved at once to a private file
//! `<state>/resume/programs/<terminal>.json` (0600 in a 0700 dir; Windows a DACL for the user alone) with the token,
//! so a core that adopts the terminal from its PTY holder keeps taking its reports. The token never leaves the
//! daemon otherwise: never logged, never in `workspace.json`, never on the wire. A spawned Codex agent's session id
//! comes from its record (`codex resume <uuid>`, D40). Records are checked against their owners when the prompt
//! returns and once more after the exit grace; the file goes when the terminal exits normally or is closed.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zookeepr_proto::ids::TerminalId;
use zookeepr_vt::{Hooks, UnknownOsc};

use super::report::Report;
use super::spawn::Os;
use super::{Facts, Host, lock};
use crate::ipc::platform;
use crate::resume::osc7577::{self, Report as Reported};
use crate::resume::program::{self, Identity, Proc, Programs};

/// The largest records file read back.
const MAX_FILE: u64 = 256 * 1024;

/// One terminal's resume state while its program runs.
pub(crate) struct Watch {
    inner: Mutex<Inner>,
    /// The records file; `None` keeps them in memory only (not `core serve`).
    file: Option<PathBuf>,
    /// Whether the terminal is a Codex agent, whose record names its session.
    codex: bool,
    /// Where a Codex session id goes: the terminal's sink and id, set with its hooks.
    sink: OnceLock<(Arc<Report>, TerminalId)>,
}

struct Inner {
    programs: Programs,
    /// The Codex session id last stored.
    thread: Option<String>,
}

/// The records dir of the instance whose launch files live in `resume_dir`.
fn dir(resume_dir: &Path) -> PathBuf {
    resume_dir.join("programs")
}

/// Terminal `id`'s records file.
fn path(facts: &Facts, id: &TerminalId) -> Option<PathBuf> {
    Some(dir(&facts.resume.as_ref()?.dir).join(format!("{}.json", id.as_str())))
}

fn now() -> Option<std::time::Duration> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok()
}

fn now_ms() -> u64 {
    now().map_or(0, |now| u64::try_from(now.as_millis()).unwrap_or(u64::MAX))
}

/// The watch of terminal `id` starting now, its token added to `env`; `rearmed` when the start resumes a 7577
/// record. `None` (no token, no report taken) when the daemon runs as root or elevated, or has no random source.
pub(super) fn arm(
    facts: &Facts,
    id: &TerminalId,
    codex: bool,
    rearmed: bool,
    env: &mut Vec<(OsString, OsString)>,
) -> Option<Arc<Watch>> {
    let user = crate::pty::sys_resume_user()?;
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .inspect_err(|err| tracing::warn!(%err, "no random source; this terminal takes no OSC 7577 report"))
        .ok()?;
    let token = osc7577::token(bytes);
    env.retain(|(key, _)| !key.to_str().is_some_and(|key| Os::HOST.is(key, osc7577::TOKEN_VAR)));
    env.push((osc7577::TOKEN_VAR.into(), token.clone().into()));
    // Saved once the program runs ([`Watch::started`]): a start that fails keeps the records of the last run.
    Some(Arc::new(Watch {
        inner: Mutex::new(Inner {
            programs: Programs::new(token, user, rearmed),
            thread: None,
        }),
        file: path(facts, id),
        codex,
        sink: OnceLock::new(),
    }))
}

/// Checks `watch`'s owners now and, while one seen gone is in its grace, arms terminal `key`'s timer for the next
/// check (sooner when the session's own flush, `pending`, is due first: the timer holds one deadline per key).
pub(super) fn check(watch: &Watch, host: &dyn Host, key: u64, pending: Option<Instant>) {
    if let Some(at) = watch.check() {
        let mine = Instant::now() + Duration::from_millis(at.saturating_sub(now_ms()));
        host.flush_at(key, pending.map_or(mine, |pending| pending.min(mine)));
    }
}

/// The watch of adopted terminal `id`, whose first process runs as `pid`, from its records file: `None` (and the
/// file removed) when there is none, it is not private, its user is not this daemon's or its root is no longer
/// that process.
pub(super) fn adopt(facts: &Facts, id: &TerminalId, codex: bool, pid: u32) -> Option<Arc<Watch>> {
    let file = path(facts, id)?;
    let programs = read(&file);
    let valid = programs.filter(|programs| {
        let user = crate::pty::sys_resume_user();
        let root = match crate::pty::sys_process(pid) {
            Proc::Alive { identity, .. } => Some(identity),
            _ => None,
        };
        user.as_ref() == Some(&programs.user) && programs.root.is_some() && programs.root == root
    });
    let Some(programs) = valid else {
        let _ = std::fs::remove_file(&file);
        return None;
    };
    Some(Arc::new(Watch {
        inner: Mutex::new(Inner { programs, thread: None }),
        file: Some(file),
        codex,
        sink: OnceLock::new(),
    }))
}

/// The records saved for terminal `id`, if any.
pub(crate) fn load(facts: &Facts, id: &TerminalId) -> Option<Programs> {
    read(&path(facts, id)?)
}

/// Removes terminal `id`'s records: it was closed, or it ended and nothing resumes it.
pub(super) fn forget(facts: &Facts, id: &TerminalId) {
    if let Some(file) = path(facts, id) {
        let _ = std::fs::remove_file(file);
    }
}

/// At the start, once the held terminals were adopted: removes the records of terminals no record names.
pub(super) fn sweep(facts: &Facts, known: &dyn Fn(&str) -> bool) {
    let Some(resume) = &facts.resume else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir(&resume.dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let terminal = name.to_str().and_then(|name| name.strip_suffix(".json"));
        if !terminal.is_some_and(known) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Reads a records file: a private regular file of this user ([`platform::sys_owner_only`], on the opened handle).
fn read(file: &Path) -> Option<Programs> {
    let handle = platform::sys_open_nofollow(file).ok()?;
    if !platform::sys_owner_only(&handle).ok()? || !handle.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = Vec::new();
    handle.take(MAX_FILE).read_to_end(&mut text).ok()?;
    serde_json::from_slice(&text).ok()
}

impl Watch {
    /// `hooks` with the unknown-OSC hook taking terminal `id`'s reports; a Codex session id goes through `sink`.
    /// While `quiet` (an adopted screen rebuilt from old output), reports are not taken again.
    pub(super) fn hooks(
        self: &Arc<Watch>,
        hooks: Hooks,
        sink: Arc<Report>,
        id: TerminalId,
        quiet: Option<Arc<AtomicBool>>,
    ) -> Hooks {
        // Set once, before the spawn.
        let _ = self.sink.set((sink, id));
        let watch = Arc::clone(self);
        hooks.on_unknown_osc(move |osc: UnknownOsc<'_>| {
            if osc.code == osc7577::OSC && !quiet.as_ref().is_some_and(|quiet| quiet.load(Ordering::Acquire)) {
                watch.reported(osc.payload);
            }
        })
    }

    /// The first process runs as `pid`: it is the root reports must descend from, and the reports held until now
    /// are taken.
    pub(super) fn started(&self, pid: u32) {
        let mut inner = lock(&self.inner);
        let root = match crate::pty::sys_process(pid) {
            Proc::Alive { identity, user, .. } if user == inner.programs.user => Some(identity),
            _ => None,
        };
        let now = now().map_or(0, |now| now.as_secs());
        for report in inner.programs.start(root) {
            self.apply(&mut inner, report, now);
        }
        // The root is saved with the token: an adopting core checks it.
        self.save(&inner.programs);
        self.codex_thread(&mut inner);
    }

    /// A report from the terminal, applied under its lock so records change in report order.
    fn reported(&self, payload: &[u8]) {
        let Some(now) = now().map(|now| now.as_secs()) else {
            return;
        };
        let mut inner = lock(&self.inner);
        let Some(report) = osc7577::authenticate(payload, &inner.programs.token, now, Os::HOST) else {
            return;
        };
        if self.apply(&mut inner, report, now) {
            self.save(&inner.programs);
            self.codex_thread(&mut inner);
        }
    }

    /// Applies `report`, validating its owner against the root as this user (held until the root is known).
    fn apply(&self, inner: &mut Inner, report: Reported, now: u64) -> bool {
        let (root, user) = (inner.programs.root, inner.programs.user.clone());
        inner.programs.apply(report, now, |pid| {
            let (owner, ancestors) = program::owner(pid, root?, &user, crate::pty::sys_process)?;
            Some((owner, ancestors, crate::pty::sys_process_cwd(pid)))
        })
    }

    /// A Codex agent's chosen record names its session: stored when it changed.
    fn codex_thread(&self, inner: &mut Inner) {
        if !self.codex {
            return;
        }
        let thread = inner
            .programs
            .choice()
            .and_then(|record| program::codex_thread(&record.argv))
            .map(str::to_owned);
        if let (Some(thread), Some((sink, id))) = (&thread, self.sink.get())
            && inner.thread.as_ref() != Some(thread)
        {
            sink.session(id, thread);
            inner.thread = Some(thread.clone());
        }
    }

    /// Checks every record's owner now; returns when to check again (wall ms), while an owner seen gone is in its
    /// grace.
    pub(super) fn check(&self) -> Option<u64> {
        let owners = lock(&self.inner).programs.owners();
        if owners.is_empty() {
            return None;
        }
        let seen: Vec<(Identity, bool)> = owners
            .into_iter()
            .filter_map(|owner| match crate::pty::sys_process(owner.pid) {
                Proc::Alive { identity, .. } => Some((owner, identity != owner)),
                Proc::Gone => Some((owner, true)),
                Proc::Unknown => None,
            })
            .collect();
        let now = now_ms();
        let mut inner = lock(&self.inner);
        let mut changed = false;
        for (owner, gone) in seen {
            changed |= inner.programs.check_exit(owner, gone, now);
        }
        if changed {
            self.save(&inner.programs);
        }
        inner.programs.recheck_at()
    }

    /// The resume that started this terminal outlived its early window: a later loss resumes its records again.
    pub(super) fn settle(&self) {
        let mut inner = lock(&self.inner);
        if inner.programs.rearmed {
            inner.programs.rearmed = false;
            self.save(&inner.programs);
        }
    }

    /// Removes the records file: the terminal ended and nothing resumes it.
    pub(super) fn forget(&self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Writes the records file now, through a private temp file beside it.
    fn save(&self, programs: &Programs) {
        let Some(file) = &self.file else {
            return;
        };
        if let Err(err) = write(file, programs) {
            tracing::warn!(%err, "cannot save a terminal's OSC 7577 records");
        }
    }
}

fn write(file: &Path, programs: &Programs) -> std::io::Result<()> {
    let parent = file.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    platform::sys_private_dir(parent)?;
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    let text = serde_json::to_vec(programs).map_err(std::io::Error::other)?;
    let mut out = platform::sys_create_private(&tmp)?;
    let written = out.write_all(&text).and_then(|()| out.sync_all());
    drop(out);
    let replaced = written.and_then(|()| platform::sys_replace(&tmp, file));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    replaced
}
