//! Every terminal's OSC 7577 records (DECISIONS 2026-12-20 "Programs resume through OSC 7577"; the decisions live in
//! [`crate::resume::program`] and [`crate::resume::osc7577`]): a terminal gets a fresh random token in
//! `OSC7577_TOKEN` for its first process at every start, and each report authenticated by it, whose owner runs as
//! this user below that process, updates the terminal's records, saved at once to a private file
//! `<state>/resume/programs/<terminal>.json` (0600 in a 0700 dir; Windows a DACL for the user alone) with the token,
//! so a core that adopts the terminal from its PTY holder keeps taking its reports. The token never leaves the
//! daemon otherwise: never logged, never in `workspace.json`, never on the wire. A spawned Codex agent's session id
//! comes from its record (`codex resume <uuid>`, D40). Records are checked against their owners when the prompt
//! returns and once more after the exit grace; the file goes when the terminal exits normally or is closed. A file
//! never outgrows what is read back ([`program::MAX_BYTES`]): the records least likely to resume go first. Records
//! resume only the run they were taken in: their `root` must be the terminal record's `pid_start`
//! ([`crate::resume::plan`]), so a newer build's file this build leaves as it is goes stale with the next run.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::statefile::{Parsed, parse_unversioned};
use zookeepr_vt::{Hooks, UnknownOsc};

use super::report::Report;
use super::spawn::Os;
use super::{Facts, Host, Terminals, lock};
use crate::ipc::platform;
use crate::resume::osc7577::{self, Report as Reported};
use crate::resume::plan::program_harness;
use crate::resume::program::{self, Identity, Proc, Programs};

/// One terminal's resume state while its program runs.
pub(crate) struct Watch {
    programs: Mutex<Programs>,
    /// The records file; `None` keeps them in memory only (not `core serve`).
    file: Option<PathBuf>,
    /// Whether the terminal is an agent whose record names its session ([`captures_session`](
    /// crate::agent::harness::captures_session)).
    captures: bool,
    /// Where that session id goes: the terminal's sink (weak: the sink holds this watch) and id, set with its
    /// hooks.
    sink: OnceLock<(Weak<dyn Sessions>, TerminalId)>,
    /// The session id last stored. Held while one is stored, so ids reach the sink in the order the records
    /// changed; never taken with `programs` held (the sink takes the terminal's info, whose holder may be waiting
    /// for `programs`: a prompt's return checks the owners).
    thread: Mutex<Option<String>>,
    /// The terminal ends to come back ([`Terminals::suspend`]): its records stay as they are.
    frozen: AtomicBool,
}

/// Holds a terminal's records as they are ([`Watch::freeze`]).
pub(super) struct Frozen<'a> {
    watch: &'a Watch,
    stays: bool,
}

impl Frozen<'_> {
    /// The terminal ends: they stay so, and resume also when it had only just been resumed.
    pub(super) fn keep(mut self) {
        self.watch.settle();
        self.stays = true;
    }
}

impl Drop for Frozen<'_> {
    fn drop(&mut self) {
        if !self.stays {
            self.watch.frozen.store(false, Ordering::Release);
        }
    }
}

/// Where a captured session id goes: the terminal's sink.
pub(super) trait Sessions: Send + Sync {
    fn session(&self, terminal: &TerminalId, session: &str);
}

impl Sessions for Report {
    fn session(&self, terminal: &TerminalId, session: &str) {
        Report::session(self, terminal, session);
    }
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
    captures: bool,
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
    // Saved once the program runs ([`Watch::started`]): a start that fails keeps the records of the last run. A
    // newer build's file stays as it is: this run's records are kept in memory only.
    let file = path(facts, id).filter(|file| !newer(file));
    Some(Watch::new(Programs::new(token, user, rearmed), file, captures))
}

/// The identity of the run whose first process is `pid`, as its terminal record keeps it (`pid_start`, on Windows
/// too): a records file's `root` is that run's.
pub(super) fn run(pid: u32) -> Option<(u32, u64)> {
    match crate::pty::sys_process(pid) {
        Proc::Alive { identity, .. } => Some((identity.pid, identity.start)),
        Proc::Gone | Proc::Unknown => None,
    }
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
/// file removed, unless a newer build wrote it) when there is none, it is not private, its user is not this
/// daemon's or its root is no longer that process. The resume that started the terminal has recovered ([`crate::core::holder::settle_adopted`]: the
/// early window's timer went with the old core), so a later loss resumes its records again.
pub(super) fn adopt(facts: &Facts, id: &TerminalId, captures: bool, pid: u32) -> Option<Arc<Watch>> {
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
        remove(&file);
        return None;
    };
    let watch = Watch::new(programs, Some(file), captures);
    watch.settle();
    Some(watch)
}

/// The records saved for terminal `id`, if any.
pub(crate) fn load(facts: &Facts, id: &TerminalId) -> Option<Programs> {
    read(&path(facts, id)?)
}

/// Removes terminal `id`'s records: it was closed, or it ended and nothing resumes it.
pub(super) fn forget(facts: &Facts, id: &TerminalId) {
    if let Some(file) = path(facts, id) {
        remove(&file);
    }
}

/// Removes a records file, unless a newer build wrote it (the start sweep takes it once no record names its
/// terminal).
fn remove(file: &Path) {
    if !newer(file) {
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

/// What a records file holds for this build: `TooNew` when a newer one wrote it, which is then never replaced or
/// removed. Only a private regular file of this user is read ([`platform::sys_owner_only`], on the opened handle);
/// anything else is `Unusable`.
fn saved(file: &Path) -> Parsed<Programs> {
    let unusable = || Parsed::Unusable("not a private records file".to_owned());
    let Some(text) = private_text(file) else {
        return unusable();
    };
    // Larger than this build ever writes: a newer one's.
    if text.len() > program::MAX_BYTES {
        return Parsed::TooNew(program::SCHEMA.current);
    }
    parse_unversioned(&text, &program::SCHEMA)
}

/// The first [`program::MAX_BYTES`] and one more of a private file.
fn private_text(file: &Path) -> Option<Vec<u8>> {
    let handle = platform::sys_open_nofollow(file).ok()?;
    if !platform::sys_owner_only(&handle).ok()? || !handle.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = Vec::new();
    handle
        .take(u64::try_from(program::MAX_BYTES).ok()? + 1)
        .read_to_end(&mut text)
        .ok()?;
    Some(text)
}

fn newer(file: &Path) -> bool {
    matches!(saved(file), Parsed::TooNew(_))
}

/// The records of a file this build reads.
fn read(file: &Path) -> Option<Programs> {
    match saved(file) {
        Parsed::Ok { value, .. } => Some(value),
        _ => None,
    }
}

impl Terminals {
    /// Lost terminal `id`'s OSC 7577 record of `owner` could not start (its program is gone): it no longer resumes.
    /// Returns whether it is gone (its file rewritten, else removed); `false` when it was not there.
    pub fn invalidate_program(&self, id: &TerminalId, owner: Identity) -> bool {
        let Some(file) = path(&self.facts, id) else {
            return false;
        };
        let Some(mut programs) = read(&file) else {
            return false;
        };
        if !programs.invalidate(owner) {
            return false;
        }
        let saved = programs
            .fit(program::MAX_BYTES)
            .map_err(std::io::Error::other)
            .and_then(|text| write(&file, &text));
        if let Err(err) = saved {
            tracing::warn!(terminal = %id, %err, "cannot save the OSC 7577 records; dropping them");
            return std::fs::remove_file(&file).is_ok();
        }
        true
    }
}

impl Watch {
    fn new(programs: Programs, file: Option<PathBuf>, captures: bool) -> Arc<Watch> {
        Arc::new(Watch {
            programs: Mutex::new(programs),
            file,
            captures,
            sink: OnceLock::new(),
            thread: Mutex::new(None),
            frozen: AtomicBool::new(false),
        })
    }

    /// `hooks` with the unknown-OSC hook taking terminal `id`'s reports; a Codex session id goes through `sink`.
    /// While `quiet` (an adopted screen rebuilt from old output), reports are not taken again.
    pub(super) fn hooks<S: Sessions + 'static>(
        self: &Arc<Watch>,
        hooks: Hooks,
        sink: Arc<S>,
        id: TerminalId,
        quiet: Option<Arc<AtomicBool>>,
    ) -> Hooks {
        // Set once, before the spawn.
        let sink: Weak<dyn Sessions> = Arc::downgrade(&sink) as Weak<S>;
        let _ = self.sink.set((sink, id));
        let watch = Arc::clone(self);
        hooks.on_unknown_osc(move |osc: UnknownOsc<'_>| {
            if osc.code == osc7577::OSC && !quiet.as_ref().is_some_and(|quiet| quiet.load(Ordering::Acquire)) {
                watch.reported(osc.payload);
            }
        })
    }

    /// The process of the program that a loss resumes by its own record.
    pub(super) fn resumes(&self) -> Option<u32> {
        lock(&self.programs).resumable().map(|record| record.owner.pid)
    }

    /// The first process runs as `pid`: it is the root reports must descend from, and the reports held until now
    /// are taken.
    pub(super) fn started(&self, pid: u32) {
        {
            let mut programs = lock(&self.programs);
            let root = match crate::pty::sys_process(pid) {
                Proc::Alive { identity, user, .. } if user == programs.user => Some(identity),
                _ => None,
            };
            let now = now().map_or(0, |now| now.as_secs());
            for report in programs.start(root) {
                apply(&mut programs, report, now);
            }
        }
        // The root is saved with the token: an adopting core checks it.
        self.keep();
    }

    /// A report from the terminal, applied under its lock so records change in report order.
    fn reported(&self, payload: &[u8]) {
        let Some(now) = now().map(|now| now.as_secs()) else {
            return;
        };
        {
            let mut programs = lock(&self.programs);
            if self.frozen.load(Ordering::Acquire) {
                return;
            }
            let Some(report) = osc7577::authenticate(payload, &programs.token, now, Os::HOST) else {
                return;
            };
            if !apply(&mut programs, report, now) {
                return;
            }
        }
        self.keep();
    }

    /// Stores the session the records name, then saves them: a loss in between finds the session on the terminal's
    /// record, so a saved file never names a session its terminal does not.
    fn keep(&self) {
        self.capture_session();
        self.save(&mut lock(&self.programs));
    }

    /// The chosen record of a capturing agent names its session: stored when it changed.
    fn capture_session(&self) {
        let Some((sink, id)) = self.sink.get().filter(|_| self.captures) else {
            return;
        };
        let mut stored = lock(&self.thread);
        let thread = lock(&self.programs)
            .choice()
            .and_then(|record| program::codex_thread(&record.argv))
            .map(str::to_owned);
        if let Some(thread) = thread
            && stored.as_ref() != Some(&thread)
            && let Some(sink) = sink.upgrade()
        {
            sink.session(id, &thread);
            *stored = Some(thread);
        }
    }

    /// Checks every record's owner now; returns when to check again (wall ms), while an owner seen gone is in its
    /// grace.
    pub(super) fn check(&self) -> Option<u64> {
        let owners = lock(&self.programs).owners();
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
        let mut programs = lock(&self.programs);
        if self.frozen.load(Ordering::Acquire) {
            return None;
        }
        let mut changed = false;
        for (owner, gone) in seen {
            changed |= programs.check_exit(owner, gone, now);
        }
        if changed {
            self.save(&mut programs);
        }
        programs.recheck_at()
    }

    /// The resume that started this terminal outlived its early window: a later loss resumes its records again.
    pub(super) fn settle(&self) {
        let mut programs = lock(&self.programs);
        if programs.rearmed {
            programs.rearmed = false;
            self.save(&mut programs);
        }
    }

    /// The terminal is about to end and come back: what its records name now is stored, and neither a last report nor the
    /// owners' end changes it, until the guard is dropped. Not under the terminal's info lock, which storing a session
    /// takes.
    pub(super) fn freeze(&self) -> Frozen<'_> {
        {
            let _programs = lock(&self.programs);
            self.frozen.store(true, Ordering::Release);
        }
        // One taken right before may not be stored yet.
        self.keep();
        Frozen {
            watch: self,
            stays: false,
        }
    }

    /// The daemon stops and the terminal comes back with the next one: its records stay as they are.
    pub(super) fn hold(&self) {
        let _programs = lock(&self.programs);
        self.frozen.store(true, Ordering::Release);
    }

    /// Whether its records stay as they are.
    pub(super) fn held(&self) -> bool {
        self.frozen.load(Ordering::Acquire)
    }

    /// Removes the records file: the terminal ended and nothing resumes it.
    pub(super) fn forget(&self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Writes the records file now, within what is read back, through a private temp file beside it.
    fn save(&self, programs: &mut Programs) {
        let Some(file) = &self.file else {
            return;
        };
        let saved = programs
            .fit(program::MAX_BYTES)
            .map_err(std::io::Error::other)
            .and_then(|text| write(file, &text));
        if let Err(err) = saved {
            tracing::warn!(%err, "cannot save a terminal's OSC 7577 records");
        }
    }
}

/// Applies `report`, validating its owner against the root as this user (held until the root is known).
fn apply(programs: &mut Programs, report: Reported, now: u64) -> bool {
    let (root, user) = (programs.root, programs.user.clone());
    let pid = report.pid;
    let changed = programs.apply(report, now, |pid| {
        let (owner, ancestors) = program::owner(pid, root?, &user, crate::pty::sys_process)?;
        Some((owner, ancestors, crate::pty::sys_process_cwd(pid)))
    });
    if changed {
        programs.runs_with(pid, own_options);
    }
    changed
}

/// The options the program of `record` was started with, when it is one of the harnesses'.
fn own_options(record: &program::Record) -> Option<Vec<String>> {
    let harness = program_harness(&record.argv)?;
    let front = crate::pty::sys_process_command(record.owner.pid)?;
    // What it told itself is on the record, which counts where nothing is known here.
    super::typed::options_of(&front, harness, None)
}

fn write(file: &Path, text: &[u8]) -> std::io::Result<()> {
    let parent = file.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    platform::sys_private_dir(parent)?;
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    let mut out = platform::sys_create_private(&tmp)?;
    let written = out.write_all(text).and_then(|()| out.sync_all());
    drop(out);
    let replaced = written.and_then(|()| platform::sys_replace(&tmp, file));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    replaced
}

#[cfg(test)]
#[path = "registry_program_tests.rs"]
mod tests;
