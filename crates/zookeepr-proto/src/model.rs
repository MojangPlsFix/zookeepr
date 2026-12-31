//! Workspace record types shared by daemon, CLI and app (PLAN §Projects & worktrees › Data model, D31, D37).
//!
//! Records follow the `workspace.json` shapes: unknown keys are ignored and missing optional keys default, so
//! additions stay compatible within a proto.

use std::fmt;
use std::str::FromStr;

use crate::slug::slug;
use crate::variables::Named;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{ProjectId, WorktreeId};
use crate::unknown::Unrecognized;

pub use crate::ids::TerminalId as TermId;

/// A string that is not an environment id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvIdError(pub String);

impl fmt::Display for EnvIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not `native`, `wsl:<distro>` or `ssh:<server>`", self.0)
    }
}

impl std::error::Error for EnvIdError {}

/// The longest [`ServerKey`], in bytes.
pub const SERVER_KEY_MAX: usize = 32;

/// The name of a server's entry in `config.toml` (`[servers.<key>]`) and so its identity: 1 to [`SERVER_KEY_MAX`] of
/// `a-z`, `0-9` and `-`. It goes into a file name as it is ([`crate::layout::env_snapshot_file`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerKey(String);

impl ServerKey {
    /// `None` for a text that is no key.
    pub fn new(key: &str) -> Option<ServerKey> {
        let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        ((1..=SERVER_KEY_MAX).contains(&key.len()) && key.bytes().all(ok)).then(|| ServerKey(key.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ServerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An environment: the native OS, one WSL distro, or a server over SSH (D7). Wire form `"native"`, `"wsl:<distro>"`,
/// `"ssh:<key>"`.
///
/// Match on it, or on what [`str::parse`] makes of an id, without a wildcard: whoever asks "is it a distro?" and takes the
/// rest for this computer opens a server's paths here.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EnvId {
    Native,
    Wsl(String),
    /// Only the app calls it that: the core on a server is `native` to itself.
    Ssh(ServerKey),
}

impl fmt::Display for EnvId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvId::Native => f.write_str("native"),
            EnvId::Wsl(distro) => write!(f, "wsl:{distro}"),
            EnvId::Ssh(key) => write!(f, "ssh:{key}"),
        }
    }
}

impl FromStr for EnvId {
    type Err = EnvIdError;

    fn from_str(s: &str) -> Result<Self, EnvIdError> {
        if s == "native" {
            return Ok(EnvId::Native);
        }
        let known = match s.split_once(':') {
            Some(("wsl", distro)) if !distro.is_empty() => Some(EnvId::Wsl(distro.to_owned())),
            Some(("ssh", key)) => ServerKey::new(key).map(EnvId::Ssh),
            _ => None,
        };
        known.ok_or_else(|| EnvIdError(s.to_owned()))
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

/// What a folder project lacks to be a git project. It becomes one by itself when it is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    /// It is in no repository.
    Repository,
    /// It is a repository, on a machine without git.
    Git,
    /// It is a repository, and the git there is too old.
    NewerGit,
    /// What a newer build sends.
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

/// The icon and colour the user gave a worktree or a tab; without them it looks as it does by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Style {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    /// A swatch name or `#rrggbb`.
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
    /// Kept in `marks.json`, not with the record; clients read it from [`Worktree`].
    #[serde(skip)]
    pub style: Style,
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
    /// Only for a folder project; absent for one that stays a folder (a repository added with `--folder`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<WaitsFor>,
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
    /// The lines of the files against the last commit, line endings not counted; absent where not counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<LineCount>,
}

/// Lines added and removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineCount {
    pub added: u32,
    pub removed: u32,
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
    #[serde(flatten)]
    pub style: Style,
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

    /// The branch (or short commit of a detached HEAD) to show dim beside [`Worktree::display_name`], absent where that
    /// name already says it: also where it is the branch made fit for a folder, as `worktree create` does.
    pub fn branch_beside(&self) -> Option<&str> {
        let short = |commit: &String| commit.get(..SHORT_COMMIT).map_or(commit.len(), str::len);
        let head = match (&self.branch, &self.detached) {
            (Some(branch), _) => branch.as_str(),
            (None, Some(commit)) => &commit[..short(commit)],
            (None, None) => return None,
        };
        let name = self.display_name();
        let folder = |windows| slug(head, windows).is_ok_and(|folder| folder == name);
        (name != head && !folder(false) && !folder(true)).then_some(head)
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

/// `stopped{reason}` of an agent tab whose harness its core does not support, told in place of the record's state, which
/// stays as it was.
pub const HARNESS_UNSUPPORTED: &str = "harness_unsupported";
/// `stopped{reason}` of an agent tab that would come back with more access than it had.
pub const RESTRICTION_LOST: &str = "restriction_lost";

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
    /// The key of the harness whose program `app` names. Filled only in the [`StatusView`] the core sends, never
    /// stored: clients show the harness from it and keep no `app` table of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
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
    /// The program asked something before its first turn, and none has begun since. Stored only: no [`StatusView`] has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_first: bool,
}

impl AgentStatus {
    /// How the latest turn ended, seen or not, while nothing came after it. `idle` alone does not end it: a program that
    /// never reports `done` says so instead, and one that comes back in its tab says that it runs.
    pub fn result(&self) -> Option<Completion> {
        match (self.word?, self.last_reason) {
            (Word::Done, _) => Some(Completion::Done),
            (Word::Error, _) => Some(Completion::Error),
            (Word::Idle, Some(Reason::Done | Reason::Error)) => self.completion,
            _ => None,
        }
    }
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

/// The session a harness's own session hook or extension reported (D41, User decisions 2026-12-19). A shell tab has the
/// one of the agent the user typed into it, while that runs: lost, it comes back as a login shell that runs this
/// session's resume argv. An agent tab: [`TerminalRec::typed_agent`]. Every field is validated again (harness table key, session id, path)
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
    /// The options it was typed with that come back with it, as typed: those its harness lists as safe to repeat.
    /// Filtered again before anything is launched. Kept in `tabs.json` and
    /// `marks.json`, not with the record.
    #[serde(skip)]
    pub options: Vec<String>,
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

/// What a core knows of a terminal's input and the next one cannot see.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputLeft {
    /// The user had a line typed there and not entered: messages are kept out of it.
    pub unfinished: bool,
    /// The agent there took a turn.
    pub worked: bool,
    /// It showed its composer: where none is, something else reads.
    pub composer: bool,
    /// The text in its composer is a command's.
    pub typed_for: bool,
    /// A command's message was not taken yet: the next one would join it.
    pub pending: bool,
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
    /// The pid and start time (Linux clock ticks after boot, Windows FILETIME ticks) of the first process of the
    /// terminal's last run: the Unix duplicate guard, and the run whose OSC 7577 record may resume.
    #[serde(default)]
    pub pid_start: Option<(u32, u64)>,
    /// What the core that handed the terminal over knew of its input. `None` when none said so: it crashed, or was one that
    /// did not know. Kept in `tabs.json`, not with the record.
    #[serde(skip)]
    pub input_left: Option<InputLeft>,
    #[serde(default)]
    pub retry: Option<Retry>,
    /// A Codex resume without a captured id (`resume --last`, D40): its session is the latest in its directory, a
    /// guess the UI and `agent list` label.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session_ambiguous: bool,
    /// A shell tab's hand-typed agent with a known session, set when its reports name it and cleared when it ends
    /// (D41). An agent terminal has one once its agent shows another session than the one it was started with (`/clear`,
    /// `/resume`): the one it comes back with, whose id `kind` has too. `None` for every other terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed_agent: Option<TypedAgent>,
    /// `agent spawn --quiet`: a finished turn of this terminal's agent raises no notification.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    /// The user marked the result unread while its tab was the app's visible one: looking at it does not mark it
    /// seen until the tab has been left (`agent.mark_unread`, D39). The mark itself is `status.seen_gen`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unread_hold: bool,
    /// The user pinned its tab: it stands on top of the app's list of agents. Kept in `marks.json`, not with the record.
    #[serde(skip)]
    pub pinned: bool,
    /// The same as development builds before alpha 8 kept it, with the record, which alpha 7 refuses: read once.
    #[serde(default, rename = "pinned", skip_serializing_if = "std::ops::Not::not")]
    pub pinned_here: bool,
    /// Kept in `marks.json`, not with the record.
    #[serde(skip)]
    pub style: Style,
    /// What the user calls the program the tab was opened for ([`TerminalNew::program`](crate::msg::TerminalNew::program)). Kept
    /// in `marks.json`.
    #[serde(skip)]
    pub program: Option<String>,
    /// Those of the user's own variables that move a harness's folder, as its program was started with them: its agent finds
    /// its conversation by them, whatever they are now. Empty where none was set, `None` where nobody knows. Kept in
    /// `marks.json`.
    #[serde(skip)]
    pub folders: Option<Named>,
}

/// Model change events (`upsert` / `remove` of kind `project` or `worktree`).
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[path = "model_tests.rs"]
mod tests;
