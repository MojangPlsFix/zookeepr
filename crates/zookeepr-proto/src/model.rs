//! Workspace record types shared by daemon, CLI and app (PLAN §Projects & worktrees › Data model, D31, D37).
//!
//! Records follow the `workspace.json` shapes: unknown keys are ignored and missing optional keys default, so
//! additions stay compatible within a proto.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{ProjectId, WorktreeId};
use crate::unknown::Unrecognized;

pub use crate::ids::TerminalId as TermId;

/// A string that is not an environment id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvIdError(pub String);

impl fmt::Display for EnvIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not `native` or `wsl:<distro>`", self.0)
    }
}

impl std::error::Error for EnvIdError {}

/// An environment: the native OS or one WSL distro (D7). Wire form `"native"` / `"wsl:<distro>"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EnvId {
    Native,
    Wsl(String),
}

impl fmt::Display for EnvId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvId::Native => f.write_str("native"),
            EnvId::Wsl(distro) => write!(f, "wsl:{distro}"),
        }
    }
}

impl FromStr for EnvId {
    type Err = EnvIdError;

    fn from_str(s: &str) -> Result<Self, EnvIdError> {
        if s == "native" {
            return Ok(EnvId::Native);
        }
        match s.strip_prefix("wsl:") {
            Some(distro) if !distro.is_empty() => Ok(EnvId::Wsl(distro.to_owned())),
            _ => Err(EnvIdError(s.to_owned())),
        }
    }
}

impl Serialize for EnvId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for EnvId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// A path in its environment's own syntax (Linux paths in WSL, D53).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnvPath(pub String);

impl EnvPath {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EnvPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// `w_<8 hex>` = fnv1a32(env + path): stable across re-lists (PLAN §Data model).
pub fn worktree_id(env: &EnvId, path: &EnvPath) -> WorktreeId {
    const OFFSET: u32 = 0x811c_9dc5;
    const PRIME: u32 = 0x0100_0193;
    let mut hash = OFFSET;
    for byte in env.to_string().bytes().chain(path.as_str().bytes()) {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    WorktreeId::from_u32(hash)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    Git,
    Folder,
    /// A kind a newer build sends: no git operation is offered or run on it.
    #[serde(other)]
    Unknown,
}

/// `{"nf": "<name or U+XXXX>"}` or `{"image": "<path>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Nf(String),
    Image(EnvPath),
    /// An icon form a newer build sends; shown like no chosen icon.
    #[serde(untagged)]
    Unknown(Unrecognized),
}

/// The eight muted swatches a colour may name (D31), in picker order.
pub const SWATCHES: [&str; 8] = ["clay", "sand", "olive", "sage", "teal", "slate", "iris", "rose"];

/// The word (any case) that clears an icon or colour choice; also the reserved group name meaning "no group" (R2).
pub const NONE: &str = "none";

/// A requested change of an optional choice: clear it, or set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice<T> {
    Clear,
    Set(T),
}

/// Whether `raw` is the clearing word [`NONE`].
pub fn is_none_word(raw: &str) -> bool {
    raw.eq_ignore_ascii_case(NONE)
}

/// An icon choice by syntax (R4): `none` clears; `U+` (any case) and 4–6 hex digits naming a Unicode scalar value
/// is a codepoint, stored upper-case; `^[a-z0-9]+(-[a-z0-9_]+)+$` is a Symbols Nerd Font glyph name; anything else
/// must name a `.png` or `.svg` file. Whether that file exists, and the absolute path, are the daemon's to check.
pub fn parse_icon(raw: &str) -> Result<Choice<Icon>, String> {
    if is_none_word(raw) {
        return Ok(Choice::Clear);
    }
    if let Some(hex) = raw.strip_prefix("U+").or_else(|| raw.strip_prefix("u+")) {
        return codepoint(hex).map(|cp| Choice::Set(Icon::Nf(cp)));
    }
    if is_glyph_name(raw) {
        return Ok(Choice::Set(Icon::Nf(raw.to_owned())));
    }
    if is_image_name(raw) {
        return Ok(Choice::Set(Icon::Image(EnvPath(raw.to_owned()))));
    }
    Err(format!(
        "icon {raw:?} is not a Nerd Font glyph name, a U+XXXX codepoint or a .png/.svg file"
    ))
}

/// `U+` and the upper-cased digits, when `hex` is 4–6 hex digits naming a Unicode scalar value.
fn codepoint(hex: &str) -> Result<String, String> {
    let scalar = (4..=6)
        .contains(&hex.len())
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
        .filter(|_| hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(char::from_u32);
    match scalar {
        Some(_) => Ok(format!("U+{}", hex.to_ascii_uppercase())),
        None => Err(format!(
            "codepoint U+{hex} is not 4 to 6 hex digits naming a Unicode scalar value"
        )),
    }
}

/// `^[a-z0-9]+(-[a-z0-9_]+)+$`: lower-case words joined by hyphens, as Symbols Nerd Font names its glyphs.
fn is_glyph_name(raw: &str) -> bool {
    let mut words = raw.split('-');
    let first = words.next().unwrap_or_default();
    let word = |w: &str, extra: &[u8]| {
        !w.is_empty()
            && w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || extra.contains(&b))
    };
    let mut rest = words.peekable();
    word(first, b"") && rest.peek().is_some() && rest.all(|w| word(w, b"_"))
}

/// Whether the last path component is a non-empty name with a `.png` or `.svg` extension (any case).
fn is_image_name(raw: &str) -> bool {
    let file = raw.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    file.len() > 4 && (file.ends_with(".png") || file.ends_with(".svg"))
}

/// A colour choice (D31): `none` clears; a swatch name is kept verbatim; `#rrggbb` is stored lower-case.
pub fn parse_color(raw: &str) -> Result<Choice<String>, String> {
    if is_none_word(raw) {
        return Ok(Choice::Clear);
    }
    if SWATCHES.contains(&raw) {
        return Ok(Choice::Set(raw.to_owned()));
    }
    match raw.strip_prefix('#') {
        Some(hex) if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Ok(Choice::Set(raw.to_ascii_lowercase()))
        }
        _ => Err(format!(
            "colour {raw:?} is not a swatch ({}) or #rrggbb",
            SWATCHES.join(", ")
        )),
    }
}

/// A manual folder inside a project, one level deep (D31).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Persisted metadata of one worktree, keyed by path. A folder project has exactly one, at the project root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeMeta {
    pub path: EnvPath,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub tab_order: Vec<TermId>,
    /// "Remove from list" (user 2026-12-15): kept in git and on disk, left out of the app's tree until picked as
    /// an existing checkout again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// A project as stored in `workspace.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    /// Unique in the environment.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub groups: Vec<Group>,
    pub root: EnvPath,
    pub kind: ProjectKind,
    /// The branch `origin/HEAD` names, for git projects whose origin has one; folder projects have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    pub order: u32,
    /// The worktrees' metadata in user order; the main checkout (at `root`) is always first.
    #[serde(default)]
    pub worktrees: Vec<WorktreeMeta>,
}

/// A project on the wire (`project add`/`list`, `upsert` events): the stored record plus its environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectView {
    pub env: EnvId,
    #[serde(flatten)]
    pub project: Project,
}

/// A worktree's git status (refreshed per D36; `untracked` is absent when the scan skipped untracked files).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    #[serde(default)]
    pub upstream: Option<String>,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
    #[serde(default)]
    pub staged: u32,
    #[serde(default)]
    pub unstaged: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untracked: Option<u32>,
    #[serde(default)]
    pub conflicted: u32,
    /// Unix ms of the scan.
    #[serde(default)]
    pub checked_at_ms: u64,
}

/// A worktree on the wire (`worktree list`, `upsert {kind:"worktree"}`): the persisted metadata joined with the
/// facts of the last `git worktree list --porcelain`. A folder project's single pseudo-worktree is `main` with
/// `branch` and `status` null.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    pub id: WorktreeId,
    pub project: ProjectId,
    pub env: EnvId,
    /// The alias, else the directory name.
    pub name: String,
    pub path: EnvPath,
    pub main: bool,
    /// Position in the project's worktree list; the main checkout is 0.
    pub order: u32,
    /// The checked-out branch; null when detached, not yet listed, or a folder.
    #[serde(default)]
    pub branch: Option<String>,
    /// The commit of a detached HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<String>,
    /// The lock reason (empty when locked without one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<String>,
    /// Why git considers the worktree prunable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prunable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub status: Option<GitStatus>,
    /// Removed from the app's list (`worktree.hide`); `worktree list` still shows it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// Hex digits of a detached HEAD's commit that [`Worktree::display_name`] shows.
pub const SHORT_COMMIT: usize = 7;

impl Worktree {
    /// The name every surface shows (tree, palette, CLI): the alias; else, for the main checkout, its branch, then
    /// its detached commit shortened to [`SHORT_COMMIT`] digits (a folder project's has neither); else `name`, the
    /// directory name. The main checkout's directory is the project's, so its branch says more (c3-main: `main`).
    pub fn display_name(&self) -> &str {
        if self.alias.is_some() || !self.main {
            return &self.name;
        }
        match (&self.branch, &self.detached) {
            (Some(branch), _) => branch,
            (None, Some(commit)) => commit.get(..SHORT_COMMIT).unwrap_or(commit),
            (None, None) => &self.name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TermKind {
    Shell,
    Agent {
        harness: String,
        session_id: String,
    },
    Command {
        argv: Vec<String>,
    },
    /// A kind a newer build sends: nothing is launched or resumed for it.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TermState {
    Pending,
    Running,
    Backoff,
    Exited {
        #[serde(default)]
        code: Option<i32>,
    },
    Lost,
    Stopped {
        reason: String,
    },
    /// A state a newer build sends: no program is assumed to run, and none is started.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
    /// A word a newer build sends: no state is claimed for it.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Permission,
    Question,
    Auth,
    /// Blocked on something a newer build names.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Completion {
    Done,
    Error,
    IdleAfterWorking,
    /// A result a newer build names.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Done,
    Error,
    Interrupted,
    Blocked,
    Exited,
    /// `state=clear` for the root, or OSC 133 A while working or blocked.
    Cleared,
    /// A reason a newer build names.
    #[serde(other)]
    Unknown,
}

/// The displayed agent state (D39); no record shows no badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    Working,
    /// Blocked, or an error not yet seen.
    Blocked,
    /// A result not yet seen.
    Done,
    Idle,
    /// A display state a newer daemon sends; shown like no state.
    #[serde(other)]
    Unknown,
}

/// The `status` event's payload and an agent row: the record, its display state, whether that is an unseen error
/// and whether its latest result was seen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusView {
    #[serde(flatten)]
    pub status: AgentStatus,
    pub state: Option<Shown>,
    #[serde(default)]
    pub error: bool,
    #[serde(default)]
    pub seen: bool,
}

/// The agent status record (PLAN §Status pipeline). All fields default, so a plain shell carries the empty one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStatus {
    #[serde(default)]
    pub word: Option<Word>,
    #[serde(default)]
    pub kind: Option<BlockKind>,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub msg: Option<String>,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub completion_gen: u32,
    #[serde(default)]
    pub completion: Option<Completion>,
    #[serde(default)]
    pub seen_gen: u32,
    #[serde(default)]
    pub last_reason: Option<Reason>,
    #[serde(default)]
    pub since_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Creator {
    App,
    Cli {
        #[serde(default)]
        caller: Option<TermId>,
    },
    /// A creator a newer build names.
    #[serde(other)]
    Unknown,
}

/// The harness agent the user typed into a shell tab, while it runs (D41, User decisions 2026-12-19): reported by
/// the harness's own session hook or extension, a lost shell whose record carries one comes back as a login shell
/// that runs this session's resume argv. Every field is validated again (harness table key, session id, path)
/// before anything is launched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedAgent {
    pub harness: String,
    /// The harness's session id; empty when only a session file was reported (omp, Pi).
    #[serde(default)]
    pub session_id: String,
    /// The session's transcript or session file, when the harness reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The report's sequence number: a report with a lower one is stale.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seq: u64,
    /// Set when a resume relaunched it and cleared once that launch outlived its early window: a record still set
    /// at the next start was lost again within it and is dropped (no relaunch loop).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumed: bool,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Resume retry bookkeeping (D41).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retry {
    pub failures: u32,
    pub next_at_ms: u64,
    pub eligible: bool,
}

/// A terminal tab record, owned by the worktree whose path is `worktree`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRec {
    pub id: TermId,
    pub worktree: EnvPath,
    pub kind: TermKind,
    #[serde(default)]
    pub argv: Vec<String>,
    pub start_cwd: EnvPath,
    #[serde(default)]
    pub last_cwd: Option<EnvPath>,
    #[serde(default)]
    pub title_user: Option<String>,
    pub size: (u16, u16),
    pub state: TermState,
    #[serde(default)]
    pub status: AgentStatus,
    pub created_by: Creator,
    #[serde(default)]
    pub pid_start: Option<(u32, u64)>,
    #[serde(default)]
    pub retry: Option<Retry>,
    /// A Codex resume without a captured id (`resume --last`, D40): its session is the latest in its directory, a
    /// guess the UI and `agent list` label.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session_ambiguous: bool,
    /// A shell tab's hand-typed agent with a known session, set when its reports name it and cleared when it ends
    /// (D41); `None` for every other terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed_agent: Option<TypedAgent>,
}

/// Model change events (`upsert` / `remove` of kind `project` or `worktree`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ProjectEvent {
    /// Boxed: a project view is an order of magnitude larger than a removal.
    Upsert {
        project: Box<ProjectView>,
    },
    Remove {
        id: ProjectId,
    },
    UpsertWorktree {
        worktree: Box<Worktree>,
    },
    RemoveWorktree {
        id: WorktreeId,
    },
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_typed_agent_writes_only_what_it_has() {
        let mut typed = super::TypedAgent {
            harness: "claude".into(),
            session_id: "s".into(),
            path: None,
            seq: 0,
            resumed: false,
        };
        assert_eq!(
            serde_json::to_value(&typed).unwrap(),
            serde_json::json!({"harness": "claude", "session_id": "s"})
        );
        typed.seq = 7;
        typed.resumed = true;
        assert_eq!(
            serde_json::to_value(&typed).unwrap(),
            serde_json::json!({"harness": "claude", "session_id": "s", "seq": 7, "resumed": true})
        );
    }
    use serde_json::json;

    use super::*;

    #[test]
    fn env_id_round_trips_as_a_string() {
        assert_eq!(serde_json::to_value(EnvId::Native).unwrap(), json!("native"));
        assert_eq!(
            serde_json::to_value(EnvId::Wsl("Ubuntu".into())).unwrap(),
            json!("wsl:Ubuntu")
        );
        assert_eq!(
            serde_json::from_value::<EnvId>(json!("wsl:Arch")).unwrap(),
            EnvId::Wsl("Arch".into())
        );
        assert_eq!(EnvId::Wsl("a:b".into()).to_string(), "wsl:a:b");
        for bad in ["", "Native", "wsl:", "wsl", "windows", "native "] {
            assert!(bad.parse::<EnvId>().is_err(), "{bad:?}");
            assert!(serde_json::from_value::<EnvId>(json!(bad)).is_err(), "{bad:?}");
        }
        assert!(EnvIdError("x".into()).to_string().contains("\"x\""));
    }

    /// An unaliased main checkout reads as its branch, then its short detached commit, then its directory.
    #[test]
    fn worktree_display_name() {
        let base = json!({"id": "w_0000000a", "project": "p_0000000a", "env": "native", "name": "app",
                          "path": "/src/app", "main": true, "order": 0});
        let with = |extra: serde_json::Value| {
            let mut value = base.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<Worktree>(value).unwrap()
        };
        assert_eq!(with(json!({"branch": "main"})).display_name(), "main");
        assert_eq!(with(json!({"detached": "1a2b3c4d5e6f"})).display_name(), "1a2b3c4");
        assert_eq!(with(json!({"detached": "1a2b"})).display_name(), "1a2b");
        assert_eq!(with(json!({})).display_name(), "app", "a folder project's main");
        let aliased = json!({"branch": "main", "alias": "Trunk", "name": "Trunk"});
        assert_eq!(with(aliased).display_name(), "Trunk");
        let linked = json!({"branch": "feat/x", "main": false, "name": "x", "order": 1});
        assert_eq!(with(linked).display_name(), "x");
    }

    #[test]
    fn worktree_id_is_fnv1a32_of_env_and_path() {
        // fnv1a32("native/a") computed independently.
        assert_eq!(
            worktree_id(&EnvId::Native, &EnvPath("/a".into())).as_str(),
            "w_a7c1ecfa"
        );
        assert_eq!(
            worktree_id(&EnvId::Native, &EnvPath("/a".into())),
            worktree_id(&EnvId::Native, &EnvPath("/a".into()))
        );
        assert_ne!(
            worktree_id(&EnvId::Native, &EnvPath("/a".into())),
            worktree_id(&EnvId::Native, &EnvPath("/b".into()))
        );
        assert_ne!(
            worktree_id(&EnvId::Native, &EnvPath("/a".into())),
            worktree_id(&EnvId::Wsl("U".into()), &EnvPath("/a".into()))
        );
    }

    #[test]
    fn project_matches_the_plan_shape_and_defaults_missing_keys() {
        let doc = json!({
            "id": "p_9f0c11aa", "name": "app", "root": "/home/u/app", "kind": "git", "order": 2,
            "groups": [{ "name": "Features" }],
            "worktrees": [{ "path": "/home/u/app", "tab_order": ["t_7a01c3e2"], "future_key": 1 }],
            "unknown": true
        });
        let p: Project = serde_json::from_value(doc).unwrap();
        assert_eq!(p.kind, ProjectKind::Git);
        assert_eq!(p.order, 2);
        assert_eq!(p.alias, None);
        assert_eq!(p.groups[0].name, "Features");
        assert_eq!(p.worktrees[0].tab_order[0].as_str(), "t_7a01c3e2");
        let out = serde_json::to_value(&p).unwrap();
        assert!(out.get("alias").is_none());
        assert!(out.get("icon").is_none());
        let minimal: Project =
            serde_json::from_value(json!({"id":"p_1","name":"n","root":"/r","kind":"folder","order":0})).unwrap();
        assert!(minimal.groups.is_empty() && minimal.worktrees.is_empty());
    }

    #[test]
    fn project_ids_are_validated() {
        let bad = json!({"id":"w_1","name":"n","root":"/r","kind":"folder","order":0});
        assert!(serde_json::from_value::<Project>(bad).is_err());
    }

    #[test]
    fn icon_choices_by_syntax() {
        let nf = |s: &str| Ok(Choice::Set(Icon::Nf(s.to_owned())));
        let image = |s: &str| Ok(Choice::Set(Icon::Image(EnvPath(s.to_owned()))));
        for clear in ["none", "None", "NONE"] {
            assert_eq!(parse_icon(clear), Ok(Choice::Clear));
        }
        assert_eq!(parse_icon("md-owl"), nf("md-owl"));
        assert_eq!(parse_icon("cod-squirrel"), nf("cod-squirrel"));
        assert_eq!(parse_icon("fa-2-x_y-z9"), nf("fa-2-x_y-z9"));
        assert_eq!(parse_icon("u+f03d2"), nf("U+F03D2"));
        assert_eq!(parse_icon("U+ec82"), nf("U+EC82"));
        assert_eq!(parse_icon("U+10FFFF"), nf("U+10FFFF"));
        assert_eq!(parse_icon("U+0041"), nf("U+0041"));
        assert_eq!(parse_icon("img/zebra.svg"), image("img/zebra.svg"));
        assert_eq!(parse_icon("/i/Z.PNG"), image("/i/Z.PNG"));
        assert_eq!(parse_icon(r"C:\i\a.png"), image(r"C:\i\a.png"));
        assert_eq!(parse_icon("a.Svg"), image("a.Svg"));
        for bad in [
            "U+110000",
            "U+D800",
            "U+DFFF",
            "U+ZZZZ",
            "U+12",
            "U+123",
            "U+1234567",
            "U++123",
            "U+-123",
            "md owl",
            "MD-OWL",
            "-owl",
            "owl-",
            "owl",
            "md--owl",
            "md_x-owl",
            "md-Owl",
            "md-ow.l",
            "zebra.gif",
            ".png",
            "/i/.svg",
            r"C:\i\.png",
            "",
            "nonee",
        ] {
            assert!(parse_icon(bad).is_err(), "{bad:?}");
        }
        assert!(parse_icon("U+D800").unwrap_err().contains("U+D800"));
        assert!(parse_icon("md owl").unwrap_err().contains("\"md owl\""));
    }

    #[test]
    fn color_choices_are_swatches_or_hex() {
        for swatch in SWATCHES {
            assert_eq!(parse_color(swatch), Ok(Choice::Set(swatch.to_owned())));
        }
        assert_eq!(parse_color("none"), Ok(Choice::Clear));
        assert_eq!(parse_color("NoNe"), Ok(Choice::Clear));
        assert_eq!(parse_color("#A1B2C3"), Ok(Choice::Set("#a1b2c3".to_owned())));
        assert_eq!(parse_color("#00ff7f"), Ok(Choice::Set("#00ff7f".to_owned())));
        for bad in [
            "#abc", "red", "#12345g", "a1b2c3", "#a1b2c3d", "Sage", "", "#", "##a1b2c",
        ] {
            assert!(parse_color(bad).is_err(), "{bad:?}");
        }
        assert!(parse_color("red").unwrap_err().contains("clay, sand"));
    }

    #[test]
    fn icon_wire_forms() {
        assert_eq!(
            serde_json::to_value(Icon::Nf("md-owl".into())).unwrap(),
            json!({"nf": "md-owl"})
        );
        assert_eq!(
            serde_json::to_value(Icon::Image(EnvPath("/i.png".into()))).unwrap(),
            json!({"image": "/i.png"})
        );
    }

    #[test]
    fn project_view_flattens_the_record_next_to_env() {
        let p: Project =
            serde_json::from_value(json!({"id":"p_1","name":"n","root":"/r","kind":"folder","order":0})).unwrap();
        let view = ProjectView {
            env: EnvId::Native,
            project: p,
        };
        let v = serde_json::to_value(&view).unwrap();
        assert_eq!(
            (v["env"].as_str(), v["name"].as_str(), v["kind"].as_str()),
            (Some("native"), Some("n"), Some("folder"))
        );
        assert!(v.get("default_branch").is_none());
        assert_eq!(serde_json::from_value::<ProjectView>(v).unwrap(), view);
    }

    #[test]
    fn git_project_carries_its_default_branch() {
        let p: Project = serde_json::from_value(
            json!({"id":"p_1","name":"app","root":"/r","kind":"git","default_branch":"main","order":0}),
        )
        .unwrap();
        assert_eq!(p.default_branch.as_deref(), Some("main"));
        assert_eq!(serde_json::to_value(&p).unwrap()["default_branch"], "main");
    }

    #[test]
    fn worktree_matches_the_cli_shape() {
        let wt = Worktree {
            hidden: false,
            id: WorktreeId::from_u32(1),
            project: ProjectId::from_u32(2),
            env: EnvId::Native,
            name: "notes".into(),
            path: EnvPath("/n".into()),
            main: true,
            order: 0,
            branch: None,
            detached: None,
            locked: None,
            prunable: None,
            alias: None,
            group: None,
            status: None,
        };
        let v = serde_json::to_value(&wt).unwrap();
        assert_eq!(
            v,
            json!({"id":"w_00000001","project":"p_00000002","env":"native","name":"notes","path":"/n",
                   "main":true,"order":0,"branch":null,"status":null})
        );
        assert_eq!(serde_json::from_value::<Worktree>(v).unwrap(), wt);
        let status = GitStatus {
            upstream: Some("origin/main".into()),
            ahead: 2,
            untracked: None,
            ..GitStatus::default()
        };
        let s = serde_json::to_value(&status).unwrap();
        assert!(s.get("untracked").is_none());
        assert_eq!(s["upstream"], "origin/main");
        assert_eq!(s["ahead"], 2);
        let detached = Worktree {
            detached: Some("abc".into()),
            locked: Some(String::new()),
            status: Some(status),
            ..wt
        };
        let v = serde_json::to_value(&detached).unwrap();
        assert_eq!((v["detached"].as_str(), v["locked"].as_str()), (Some("abc"), Some("")));
        assert_eq!(v["status"]["ahead"], 2);
    }

    #[test]
    fn terminal_record_matches_the_plan_shape() {
        let doc = json!({
            "id": "t_7a01c3e2", "worktree": "/w",
            "kind": { "type": "agent", "harness": "claude", "session_id": "550e8400" },
            "argv": ["claude"], "start_cwd": "/w", "last_cwd": null, "title_user": null, "size": [130, 48],
            "state": { "type": "exited", "code": 0 }, "pid_start": [31337, 1765612340000u64], "retry": null,
            "status": { "word": "blocked", "kind": "permission", "msg": "approve", "seq": 41,
                        "completion_gen": 3, "seen_gen": 2, "last_reason": "blocked", "since_ms": 5 },
            "created_by": { "type": "cli", "caller": "t_0b2f6c1e" }
        });
        let rec: TerminalRec = serde_json::from_value(doc).unwrap();
        assert_eq!(rec.size, (130, 48));
        assert_eq!(rec.state, TermState::Exited { code: Some(0) });
        assert_eq!(rec.status.word, Some(Word::Blocked));
        assert_eq!(rec.status.kind, Some(BlockKind::Permission));
        assert_eq!(rec.status.last_reason, Some(Reason::Blocked));
        assert_eq!(
            rec.created_by,
            Creator::Cli {
                caller: Some(TermId::from_u32(0x0b2f6c1e))
            }
        );
        assert!(matches!(rec.kind, TermKind::Agent { .. }));
        let again: TerminalRec = serde_json::from_value(serde_json::to_value(&rec).unwrap()).unwrap();
        assert_eq!(again, rec);
    }

    #[test]
    fn state_and_creator_tags() {
        assert_eq!(
            serde_json::to_value(TermState::Running).unwrap(),
            json!({"type":"running"})
        );
        assert_eq!(
            serde_json::to_value(TermState::Stopped { reason: "user".into() }).unwrap(),
            json!({"type":"stopped","reason":"user"})
        );
        assert_eq!(serde_json::to_value(Creator::App).unwrap(), json!({"type":"app"}));
        assert_eq!(
            serde_json::from_value::<TermState>(json!({"type":"exited"})).unwrap(),
            TermState::Exited { code: None }
        );
        assert_eq!(
            serde_json::to_value(TermKind::Command {
                argv: vec!["ls".into()]
            })
            .unwrap(),
            json!({"type":"command","argv":["ls"]})
        );
    }

    #[test]
    fn events_are_tagged_and_env_path_displays_raw() {
        let id = ProjectId::from_u32(1);
        let v = serde_json::to_value(ProjectEvent::Remove { id }).unwrap();
        assert_eq!(v, json!({"event":"remove","id":"p_00000001"}));
        let v = serde_json::to_value(ProjectEvent::RemoveWorktree {
            id: WorktreeId::from_u32(1),
        })
        .unwrap();
        assert_eq!(v, json!({"event":"remove_worktree","id":"w_00000001"}));
        assert_eq!(EnvPath("/a b".into()).to_string(), "/a b");
        assert_eq!(EnvPath("/a".into()).as_str(), "/a");
    }
}
