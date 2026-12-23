//! `envs/<env>.json`, the app's cached last snapshot of each environment (M2.D2; D9, D37, D42, D52, D53; PLAN
//! §State shapes, §States "WSL distro stopped"): the logical id, last-known name and registration GUID, the project
//! tree without git counts, the tabs, and the agent rows with the live-agent flag of the D42 boot rule. The app
//! draws an environment from it at start, before (or without) its core answering, so a stopped distro is never
//! booted to show its tree.
//!
//! Pure: the schema, the capture from a connection's lists and the tree and tabs rebuilt from it, whether a file
//! belongs to an environment (a renamed distro keeps its GUID's file, a re-registered one gets a new file), and the
//! debounced writer over the `ui.json` [`Store`] procedures (temp + fsync, `.bak`, quarantine).

use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use zookeepr_proto::ids::{ProjectId, WorktreeId};
use zookeepr_proto::layout::{ENVS_DIR, env_snapshot_file};
use zookeepr_proto::model::{EnvId, EnvPath, Group, Icon, Project, ProjectKind, ProjectView, Worktree, WorktreeMeta};
use zookeepr_proto::msg::TerminalInfo;
use zookeepr_proto::statefile::{Schema, StateFile};

use crate::vm::ui_state::{Document, SAVE_DEBOUNCE_MS, Source, Stage, Store, UiStore};

/// The schema version this build reads and writes.
pub const VERSION: u32 = StateFile::EnvSnapshot.version();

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
    const SCHEMA: Schema = Schema::new(VERSION);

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
    /// The tabs in strip order, as `terminal.list` gave them, without their live foreground program.
    pub tabs: Vec<TerminalInfo>,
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
                    })
                    .collect(),
            }
        })
        .collect();
    Content {
        env: key.id.clone(),
        name: key.name.clone(),
        guid: key.guid.clone(),
        had_live_agents: tabs.iter().any(|t| t.running && t.harness.is_some()),
        projects,
        agents: Vec::new(),
        tabs: tabs
            .iter()
            .map(|t| TerminalInfo {
                foreground: None,
                ..t.clone()
            })
            .collect(),
    }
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
                    order: index(i),
                    worktrees: p
                        .worktrees
                        .iter()
                        .map(|w| WorktreeMeta {
                            hidden: false,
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

struct Entry {
    key: EnvKey,
    store: Store<EnvSnapshot>,
    /// What the file holds, when it holds this environment's snapshot.
    written: Option<Content>,
    /// What it should hold.
    current: Content,
}

/// The app's snapshot files, one per environment it knows. Changes are written once per burst, at most
/// [`SAVE_DEBOUNCE_MS`] after the first change of the burst (the caller arms one timer per [`Snapshots::update`]
/// that asks for it and calls [`Snapshots::flush`]); a file that is missing or not yet this environment's (a new
/// name, recovered from `.bak`) is written by the next flush.
#[derive(Default)]
pub struct Snapshots {
    entries: Vec<Entry>,
    /// When the armed write is due (ms on the caller's clock).
    due: Option<u64>,
}

impl Snapshots {
    /// Opens environment `key`'s snapshot next to `ui`'s file, over the same filesystem.
    pub fn open(&mut self, ui: &UiStore, key: EnvKey, unix_secs: u64) -> Opened {
        let Some(relative) = key.relative() else {
            return Opened {
                misfit: Some(format!("{}: not an environment id, no snapshot", key.id)),
                ..Opened::default()
            };
        };
        let mut store = ui.sibling::<EnvSnapshot>(&relative);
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
        // Only the primary itself counts as written; a `.bak` recovery is written back.
        let written = cached.clone().filter(|_| loaded.source == Source::Primary);
        let current = relabel(cached.clone().unwrap_or_default(), &key);
        opened.cached = cached;
        self.entries.retain(|e| e.key.id != key.id);
        self.entries.push(Entry {
            key,
            store,
            written,
            current,
        });
        opened
    }

    /// Environment `id`'s lists changed at `now` (ms): the snapshot follows them. `Some(delay)` asks the caller to
    /// arm the one timer that calls [`Snapshots::flush`] after `delay` ms.
    pub fn update(
        &mut self,
        id: &str,
        projects: &[ProjectView],
        worktrees: &[Worktree],
        tabs: &[TerminalInfo],
        now: u64,
    ) -> Option<u64> {
        let entry = self.entries.iter_mut().find(|e| e.key.id == id)?;
        entry.current = capture(&entry.key, projects, worktrees, tabs);
        if entry.written.as_ref() == Some(&entry.current) || self.due.is_some() {
            return None;
        }
        self.due = Some(now + SAVE_DEBOUNCE_MS);
        Some(SAVE_DEBOUNCE_MS)
    }

    /// Whether environment `id`'s snapshot has live agents: as cached until its core's lists arrive, then as they
    /// say. `false` for an environment without a snapshot.
    pub fn had_live_agents(&self, id: &str) -> bool {
        self.entries.iter().any(|e| e.key.id == id && e.current.had_live_agents)
    }

    /// When the armed write is due, if one is.
    pub fn due(&self) -> Option<u64> {
        self.due
    }

    /// Writes every snapshot that differs from its file, stamped `unix_ms`; returns the failures for the log. A
    /// file a newer build wrote (or that could not be read) stays untouched; its load already reported it.
    pub fn flush(&mut self, unix_ms: u64) -> Vec<String> {
        self.due = None;
        let mut problems = Vec::new();
        for entry in &mut self.entries {
            if entry.written.as_ref() == Some(&entry.current) {
                continue;
            }
            let doc = EnvSnapshot {
                version: VERSION,
                saved_ms: unix_ms,
                content: entry.current.clone(),
            };
            match entry.store.save(&doc, unix_ms / 1000) {
                Ok(()) => entry.written = Some(doc.content),
                Err(e) if e.stage == Stage::Blocked => {}
                Err(e) => problems.push(format!("{}: {e}", entry.store.file().display())),
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests;
