//! Workspace record types shared by daemon, CLI and app (PLAN §Projects & worktrees › Data model, D31, D37).
//!
//! Records follow the `workspace.json` shapes: unknown keys are ignored and missing optional keys default, so
//! additions stay compatible within a proto.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::{ProjectId, WorktreeId};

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
}

/// `{"nf": "<name or U+XXXX>"}` or `{"image": "<path>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Nf(String),
    Image(EnvPath),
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
    pub order: u32,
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

/// A worktree on the wire. A folder project's single pseudo-worktree is `is_main` with no git facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    pub id: WorktreeId,
    pub project: ProjectId,
    pub path: EnvPath,
    pub is_main: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TermKind {
    Shell,
    Agent { harness: String, session_id: String },
    Command { argv: Vec<String> },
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Permission,
    Question,
    Auth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Completion {
    Done,
    Error,
    IdleAfterWorking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Done,
    Error,
    Interrupted,
    Blocked,
    Exited,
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
}

/// Model change events (`upsert` / `remove`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ProjectEvent {
    /// Boxed: a project view is an order of magnitude larger than a removal.
    Upsert {
        project: Box<ProjectView>,
    },
    Remove {
        id: ProjectId,
    },
}

#[cfg(test)]
mod tests {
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
        assert_eq!(EnvPath("/a b".into()).to_string(), "/a b");
        assert_eq!(EnvPath("/a".into()).as_str(), "/a");
    }
}
