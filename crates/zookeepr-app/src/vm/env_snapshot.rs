//! `envs/<env>.json`, the app's cached last snapshot of each environment (M2.D2; D9, D37, D42, D52, D53; PLAN
//! §State shapes, §States "WSL distro stopped"): the logical id, last-known name and registration GUID, the project
//! tree without git counts, the tabs, and the agent rows with the live-agent flag of the D42 boot rule. The app
//! draws an environment from it at start, before (or without) its core answering, so a stopped distro is never
//! booted to show its tree.
//!
//! Pure: the schema, the capture from a connection's lists and the tree and tabs rebuilt from it, whether a file
//! belongs to an environment (a renamed distro keeps its GUID's file, a re-registered one gets a new file), and when a
//! change is written: soon when the next start needs it, within [`QUIET_SAVE_MS`] when it only tells what the terminals
//! did ([`steady_tab`]). The writes go through [`Saver`]s over the `ui.json` store's procedures (temp + fsync, `.bak`,
//! quarantine).

use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use zookeepr_proto::ids::{ProjectId, WorktreeId};
use zookeepr_proto::json::Json as _;
use zookeepr_proto::layout::{ENVS_DIR, env_snapshot_file};
use zookeepr_proto::model::{
    EnvId, EnvPath, Group, Icon, Project, ProjectKind, ProjectView, Style, Worktree, WorktreeMeta,
};
use zookeepr_proto::msg::TerminalInfo;
use zookeepr_proto::statefile::{Migration, Schema, StateFile};

use crate::vm::saver::Saver;
use crate::vm::ui_state::{Document, SAVE_DEBOUNCE_MS, Source, Stage, UiStore};

/// The schema version this build reads and writes.
pub const VERSION: u32 = StateFile::EnvSnapshot.version();

/// The longest a change waits that only tells what the terminals did: their titles, statuses and activity change as long
/// as agents work, and the core tells them again at the next start.
pub const QUIET_SAVE_MS: u64 = 60_000;

/// Who an environment is: its logical id (`native`, `wsl:<distro>`), its name, and a distro's registration GUID
/// when the registry gave one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvKey {
    pub id: String,
    pub name: String,
    pub guid: Option<String>,
}

impl EnvKey {
    /// The snapshot's path below the state dir (`envs/native.json`, `envs/wsl-<hash8>.json`); `None` for an id
    /// that is not an environment id.
    pub fn relative(&self) -> Option<PathBuf> {
        let env = EnvId::from_str(&self.id).ok()?;
        Some(Path::new(ENVS_DIR).join(env_snapshot_file(&env, self.guid.as_deref())))
    }
}

/// One `envs/*.json` file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvSnapshot {
    pub version: u32,
    /// Unix ms of the write.
    #[serde(default)]
    pub saved_ms: u64,
    #[serde(flatten)]
    pub content: Content,
}

impl Default for EnvSnapshot {
    fn default() -> Self {
        Self {
            version: VERSION,
            saved_ms: 0,
            content: Content::default(),
        }
    }
}

impl Document for EnvSnapshot {
    const SCHEMA: Schema = Schema {
        current: VERSION,
        // Version 1 had no icons and colours of worktrees and tabs.
        ladder: &[Migration { from: 1, apply: Ok }],
    };

    fn version_mut(&mut self) -> &mut u32 {
        &mut self.version
    }
}

/// What a snapshot holds besides its envelope; a write happens only when this changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Content {
    /// The logical id when written (a renamed distro's file keeps the old one until its next write).
    pub env: String,
    /// The last-known name.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid: Option<String>,
    /// At least one agent terminal (a tab with a `harness`) was running: the D42 boot rule connects (and so boots)
    /// this environment at the next app start (`vm/boot.rs`).
    pub had_live_agents: bool,
    /// Projects in user order, each with its worktrees in user order.
    pub projects: Vec<SnapProject>,
    /// The agent rows of the cross-environment AGENTS list (M3); written empty until agent terminals exist.
    pub agents: Vec<serde_json::Value>,
    /// The tabs in strip order, as `terminal.list` gave them, without the programs that run in them.
    #[serde(deserialize_with = "terminals")]
    pub tabs: Vec<TerminalInfo>,
}

/// With the code that reads them from a core ([`Json`]), not a second one.
fn terminals<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<TerminalInfo>, D::Error> {
    let rows = Vec::<serde_json::Value>::deserialize(from)?.into_iter();
    rows.map(TerminalInfo::from_json)
        .collect::<Result<_, _>>()
        .map_err(D::Error::custom)
}

/// A project as the snapshot keeps it: the stored record without git facts, its worktrees inline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapProject {
    pub id: ProjectId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub kind: ProjectKind,
    pub root: EnvPath,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub worktrees: Vec<SnapWorktree>,
}

/// A worktree as the snapshot keeps it: identity, branch and grouping; never its git status counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapWorktree {
    pub id: WorktreeId,
    pub path: EnvPath,
    pub name: String,
    #[serde(default)]
    pub branch: Option<String>,
    pub main: bool,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<String>,
    #[serde(flatten)]
    pub style: Style,
}

/// The content for environment `key` from its connection's lists: `worktrees` in project order, then worktree
/// order; `tabs` in strip order. A lost connection keeps its last lists, so a distro that stopped under running
/// agents keeps the live-agent flag.
pub fn capture(key: &EnvKey, projects: &[ProjectView], worktrees: &[Worktree], tabs: &[TerminalInfo]) -> Content {
    let projects = projects
        .iter()
        .map(|view| {
            let p = &view.project;
            SnapProject {
                id: p.id.clone(),
                name: p.name.clone(),
                alias: p.alias.clone(),
                icon: p.icon.clone(),
                color: p.color.clone(),
                kind: p.kind,
                root: p.root.clone(),
                groups: p.groups.clone(),
                default_branch: p.default_branch.clone(),
                worktrees: worktrees
                    .iter()
                    .filter(|w| w.project == p.id)
                    .map(|w| SnapWorktree {
                        id: w.id.clone(),
                        path: w.path.clone(),
                        name: w.name.clone(),
                        branch: w.branch.clone(),
                        main: w.main,
                        group: w.group.clone(),
                        alias: w.alias.clone(),
                        detached: w.detached.clone(),
                        style: w.style.clone(),
                    })
                    .collect(),
            }
        })
        .collect();
    Content {
        env: key.id.clone(),
        name: key.name.clone(),
        guid: key.guid.clone(),
        had_live_agents: live_agents(tabs),
        projects,
        agents: Vec::new(),
        tabs: kept_tabs(tabs),
    }
}

fn live_agents(tabs: &[TerminalInfo]) -> bool {
    tabs.iter().any(|t| t.running && t.harness.is_some())
}

/// `tabs` without the programs that run in them.
fn kept_tabs(tabs: &[TerminalInfo]) -> Vec<TerminalInfo> {
    tabs.iter()
        .map(|t| TerminalInfo {
            foreground: None,
            program: None,
            jobs: Vec::new(),
            resumable: false,
            held: Vec::new(),
            ..t.clone()
        })
        .collect()
}

fn index(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// The project tree of `content` as environment `env`'s lists: user order as `order`, every worktree without a
/// git status (no counters), as `project.list` and `worktree.list` would give it.
pub fn tree(content: &Content, env: &EnvId) -> (Vec<ProjectView>, Vec<Worktree>) {
    let mut worktrees = Vec::new();
    let projects = content
        .projects
        .iter()
        .enumerate()
        .map(|(i, p)| {
            worktrees.extend(p.worktrees.iter().enumerate().map(|(j, w)| Worktree {
                hidden: false,
                style: w.style.clone(),
                id: w.id.clone(),
                project: p.id.clone(),
                env: env.clone(),
                name: w.name.clone(),
                path: w.path.clone(),
                main: w.main,
                order: index(j),
                branch: w.branch.clone(),
                detached: w.detached.clone(),
                locked: None,
                prunable: None,
                alias: w.alias.clone(),
                group: w.group.clone(),
                status: None,
            }));
            ProjectView {
                env: env.clone(),
                project: Project {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    alias: p.alias.clone(),
                    icon: p.icon.clone(),
                    color: p.color.clone(),
                    groups: p.groups.clone(),
                    root: p.root.clone(),
                    kind: p.kind,
                    default_branch: p.default_branch.clone(),
                    waits_for: None,
                    order: index(i),
                    worktrees: p
                        .worktrees
                        .iter()
                        .map(|w| WorktreeMeta {
                            hidden: false,
                            style: w.style.clone(),
                            path: w.path.clone(),
                            alias: w.alias.clone(),
                            group: w.group.clone(),
                            tab_order: Vec::new(),
                        })
                        .collect(),
                },
            }
        })
        .collect();
    (projects, worktrees)
}

/// The tabs of `content` as environment `env`'s (its current id; a renamed distro's tabs follow the rename).
pub fn tabs(content: &Content, env: &EnvId) -> Vec<TerminalInfo> {
    let id = env.to_string();
    content
        .tabs
        .iter()
        .map(|t| TerminalInfo {
            env: id.clone(),
            ..t.clone()
        })
        .collect()
}

/// Whether `content` is environment `key`'s: the same registration GUID when the registry gives one (a rename
/// keeps it), else no GUID on either side and the same id. A re-registered distro has a new GUID, so it never takes
/// the old registration's tree.
pub fn belongs(content: &Content, key: &EnvKey) -> bool {
    match (key.guid.as_deref(), content.guid.as_deref()) {
        (Some(want), Some(have)) => want.eq_ignore_ascii_case(have),
        (None, None) => content.env.to_lowercase() == key.id.to_lowercase(),
        _ => false,
    }
}

/// `content` re-labelled as environment `key` (its current id, name and GUID).
fn relabel(content: Content, key: &EnvKey) -> Content {
    Content {
        env: key.id.clone(),
        name: key.name.clone(),
        guid: key.guid.clone(),
        ..content
    }
}

/// What [`Snapshots::open`] found for one environment.
#[derive(Debug, Default)]
pub struct Opened {
    /// The cached content, when the file exists and is this environment's.
    pub cached: Option<Content>,
    /// Problems worth an error-level log line (each names the file).
    pub problems: Vec<String>,
    /// Why there is no file for this environment, or the one there is another's. It names environments, so it is for the
    /// log alone, never for a kept error.
    pub misfit: Option<String>,
}

/// Whether two records of a tab differ at most in what the terminal did: its title, status, directory and activity. A
/// tab without a worktree (from an old core) is placed by its directory.
fn steady_tab(a: &TerminalInfo, b: &TerminalInfo) -> bool {
    let TerminalInfo {
        id,
        title: _,
        env,
        cwd,
        worktree,
        kind,
        harness,
        running,
        exit_code,
        persistence,
        foreground: _,
        program: _,
        jobs: _,
        resumable: _,
        status: _,
        state,
        last_active_ms: _,
        sessions: _,
        held: _,
        command: _,
        pinned,
        quiet: _,
        style,
    } = a;
    (id, env, worktree, kind, harness) == (&b.id, &b.env, &b.worktree, &b.kind, &b.harness)
        && (running, exit_code, persistence, state) == (&b.running, &b.exit_code, &b.persistence, &b.state)
        && (*pinned, style) == (b.pinned, &b.style)
        && (!worktree.is_empty() || *cwd == b.cwd)
}

/// How long the change from what was saved to `current` may wait; `None` when nothing changed.
fn wait_ms(saved: Option<&Content>, current: &Content) -> Option<u64> {
    let Some(saved) = saved else {
        return Some(SAVE_DEBOUNCE_MS);
    };
    if saved == current {
        return None;
    }
    let Content {
        env,
        name,
        guid,
        had_live_agents,
        projects,
        agents,
        tabs,
    } = saved;
    let steady = (env, name, guid, had_live_agents)
        == (&current.env, &current.name, &current.guid, &current.had_live_agents)
        && (projects, agents) == (&current.projects, &current.agents)
        && tabs.len() == current.tabs.len()
        && tabs.iter().zip(&current.tabs).all(|(a, b)| steady_tab(a, b));
    Some(if steady { QUIET_SAVE_MS } else { SAVE_DEBOUNCE_MS })
}

impl Entry {
    /// Gives what differs from the file to the saver, stamped `unix_ms`; the saver, when it has something to write.
    fn give(&mut self, unix_ms: u64) -> Option<Saver<EnvSnapshot>> {
        self.due = None;
        if self.saved.as_ref() == Some(&self.current) && !self.saver.failed() {
            return None;
        }
        let doc = EnvSnapshot {
            version: VERSION,
            saved_ms: unix_ms,
            content: self.current.clone(),
        };
        self.saver.put(doc, unix_ms / 1000);
        self.saved = Some(self.current.clone());
        Some(self.saver.clone())
    }
}

struct Entry {
    key: EnvKey,
    saver: Saver<EnvSnapshot>,
    /// What the file holds, or was last given to its saver to hold; `None` until it is this environment's.
    saved: Option<Content>,
    /// What it should hold.
    current: Content,
    /// When it is to be written (ms on the caller's clock), if it is.
    due: Option<u64>,
    /// Another registration took its id: no lists reach it any more, only what is left to write.
    retired: bool,
}

/// Snapshots given to their savers, to be written on any thread.
#[derive(Default)]
pub struct Writes(Vec<Saver<EnvSnapshot>>);

impl Writes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Writes them; returns the failures for the log. A file a newer build wrote (or that could not be read) stays
    /// untouched; its load already reported it.
    pub fn run(self) -> Vec<String> {
        let mut problems = Vec::new();
        for saver in self.0 {
            if let Err(e) = saver.write()
                && e.stage != Stage::Blocked
            {
                problems.push(format!("{}: {e}", saver.store().file().display()));
            }
        }
        problems
    }
}

/// The app's snapshot files, one entry and so one writer per file, whatever its environment is called. Each is written
/// once per burst, at most [`SAVE_DEBOUNCE_MS`] after the first change the next start needs and [`QUIET_SAVE_MS`] after
/// any other: the caller keeps one timer at [`Snapshots::due`] and then has the [`Snapshots::take_due`] ones written. A
/// file that is missing or not yet this environment's (a new name, recovered from `.bak`) is due at once.
#[derive(Default)]
pub struct Snapshots {
    entries: Vec<Entry>,
}

impl Snapshots {
    /// Opens environment `key`'s snapshot next to `ui`'s file, over the same filesystem. A file that is open already (its
    /// distro was renamed) stays with its one writer: its entry, with all that is not written yet, becomes `key`'s.
    pub fn open(&mut self, ui: &UiStore, key: EnvKey, unix_secs: u64) -> Opened {
        let Some(relative) = key.relative() else {
            return Opened {
                misfit: Some(format!("{}: not an environment id, no snapshot", key.id)),
                ..Opened::default()
            };
        };
        if let Some(at) = self.position(&key.id) {
            self.entries[at].retired = true;
        }
        let mut store = ui.sibling::<EnvSnapshot>(&relative);
        let mut open = self.entries.iter_mut();
        if let Some(entry) = open.find(|e| e.saver.store().file() == store.file()) {
            let nothing = relabel(Content::default(), &entry.key);
            let cached = (entry.current != nothing).then(|| entry.current.clone());
            entry.current = relabel(std::mem::take(&mut entry.current), &key);
            entry.key = key;
            entry.retired = false;
            entry.due = Some(0);
            return Opened {
                cached,
                ..Opened::default()
            };
        }
        let loaded = store.load(unix_secs);
        let mut opened = Opened {
            problems: loaded.problems,
            ..Opened::default()
        };
        let found = matches!(loaded.source, Source::Primary | Source::Backup).then_some(loaded.state.content);
        let cached = found.filter(|content| {
            let mine = belongs(content, &key);
            if !mine {
                opened.misfit = Some(format!(
                    "{}: holds {} ({}), not {}; replaced",
                    store.file().display(),
                    content.env,
                    content.guid.as_deref().unwrap_or("no GUID"),
                    key.id
                ));
            }
            mine
        });
        // Only the primary itself counts as saved; a `.bak` recovery is written back.
        let saved = cached.clone().filter(|_| loaded.source == Source::Primary);
        let current = relabel(cached.clone().unwrap_or_default(), &key);
        opened.cached = cached;
        self.entries.push(Entry {
            key,
            due: (saved.as_ref() != Some(&current)).then_some(0),
            saver: Saver::new(store),
            saved,
            current,
            retired: false,
        });
        opened
    }

    /// Environment `id` is gone for good, and its file with it, whether it was opened or not; returns the failures for the
    /// log.
    pub fn remove(&mut self, ui: &UiStore, id: &str) -> Vec<String> {
        let key = EnvKey {
            id: id.to_owned(),
            name: String::new(),
            guid: None,
        };
        let at = self.entries.iter().position(|entry| entry.key.id == id);
        let saver = match (at, key.relative()) {
            (Some(at), _) => self.entries.remove(at).saver,
            (None, Some(relative)) => Saver::new(ui.sibling::<EnvSnapshot>(&relative)),
            (None, None) => return Vec::new(),
        };
        let failed = saver.delete().err();
        let told = failed.map(|e| format!("{}: {e}", saver.store().file().display()));
        told.into_iter().collect()
    }

    /// Whether environment `id`'s lists are kept.
    pub fn keeps(&self, id: &str) -> bool {
        self.position(id).is_some()
    }

    /// The entry environment `id`'s lists go to.
    fn position(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|e| !e.retired && e.key.id == id)
    }

    /// Environment `id`'s lists changed at `now` (ms): the snapshot follows them. `Some(delay)`: a write is due after
    /// `delay` ms, sooner than any before.
    pub fn update(
        &mut self,
        id: &str,
        projects: &[ProjectView],
        worktrees: &[Worktree],
        tabs: &[TerminalInfo],
        now: u64,
    ) -> Option<u64> {
        let at = self.position(id)?;
        let entry = &mut self.entries[at];
        entry.current = capture(&entry.key, projects, worktrees, tabs);
        self.arm(at, now)
    }

    /// [`Snapshots::update`] when only the tabs changed.
    pub fn update_tabs(&mut self, id: &str, tabs: &[TerminalInfo], now: u64) -> Option<u64> {
        let at = self.position(id)?;
        let current = &mut self.entries[at].current;
        current.had_live_agents = live_agents(tabs);
        current.tabs = kept_tabs(tabs);
        self.arm(at, now)
    }

    fn arm(&mut self, at: usize, now: u64) -> Option<u64> {
        let first = self.due();
        let entry = &mut self.entries[at];
        // A write that failed is tried again.
        let saved = entry.saved.as_ref().filter(|_| !entry.saver.failed());
        let wait = wait_ms(saved, &entry.current)?;
        let due = entry.due.map_or(now + wait, |due| due.min(now + wait));
        entry.due = Some(due);
        first.is_none_or(|first| due < first).then_some(wait)
    }

    /// Whether environment `id`'s snapshot has live agents: as cached until its core's lists arrive, then as they
    /// say. `false` for an environment without a snapshot.
    pub fn had_live_agents(&self, id: &str) -> bool {
        self.position(id)
            .is_some_and(|at| self.entries[at].current.had_live_agents)
    }

    /// When the next write is due, if one is.
    pub fn due(&self) -> Option<u64> {
        self.entries.iter().filter_map(|entry| entry.due).min()
    }

    /// The snapshots due at `now`, or whose last write failed, stamped `unix_ms`, to be written. The others wait for
    /// their own time.
    pub fn take_due(&mut self, now: u64, unix_ms: u64) -> Writes {
        let due = |entry: &&mut Entry| entry.due.is_some_and(|due| due <= now) || entry.saver.failed();
        let entries = self.entries.iter_mut().filter(due);
        Writes(entries.filter_map(|entry| entry.give(unix_ms)).collect())
    }

    /// Every snapshot that differs from its file, stamped `unix_ms`, to be written.
    pub fn changed(&mut self, unix_ms: u64) -> Writes {
        let entries = self.entries.iter_mut();
        Writes(entries.filter_map(|entry| entry.give(unix_ms)).collect())
    }

    /// Every snapshot: running them also waits for the writes still under way.
    pub fn writes(&self) -> Writes {
        Writes(self.entries.iter().map(|e| e.saver.clone()).collect())
    }

    /// Writes the changed ones on this thread; returns the failures for the log.
    pub fn flush(&mut self, unix_ms: u64) -> Vec<String> {
        self.changed(unix_ms);
        self.writes().run()
    }
}

#[cfg(test)]
mod tests;
