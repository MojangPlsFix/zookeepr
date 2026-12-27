//! What the sidebar asks of a core, and what comes back (`files.*`, `changes.*`).

use serde_json::Value;
use zookeepr_proto::files::{
    Against, Bases, CHANGES_BASES, CHANGES_DIFF, CHANGES_LIST, CHANGES_STAGE, ChangeId, Changes, ChangesBases,
    ChangesDiff, ChangesList, ChangesStage, FILES_FIND, FILES_LIST, FILES_READ, FileContent, FileDiff, FileEntries,
    FilesFind, FilesList, FilesRead, FoundFiles, Part,
};

/// What two states are compared, and how.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    pub against: Against,
    /// Leave out what differs only in spacing.
    pub ignore_spacing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// The folder, empty for the worktree's root.
    List(String),
    Read(String),
    Find(String),
    Changes(Comparison),
    Diff {
        of: Comparison,
        files: Vec<ChangeId>,
        /// Unchanged lines around a change.
        context: u32,
    },
    Bases,
    Stage {
        paths: Vec<String>,
        stage: bool,
        /// Of the one file in `paths` these lines alone.
        part: Option<Part>,
    },
}

/// A question about `worktree` (its id). `serial` tells an answer to an older question of the same kind apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub worktree: String,
    pub serial: u64,
    pub call: Call,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    List(FileEntries),
    Read(FileContent),
    Find(FoundFiles),
    Changes(Changes),
    Diff(Vec<FileDiff>),
    Bases(Bases),
    Staged,
}

fn json(params: impl serde::Serialize) -> Value {
    serde_json::to_value(params).unwrap_or(Value::Null)
}

fn read<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|err| format!("the core's answer: {err}"))
}

impl Ask {
    pub fn method(&self) -> &'static str {
        match self.call {
            Call::List(_) => FILES_LIST,
            Call::Read(_) => FILES_READ,
            Call::Find(_) => FILES_FIND,
            Call::Changes(_) => CHANGES_LIST,
            Call::Diff { .. } => CHANGES_DIFF,
            Call::Bases => CHANGES_BASES,
            Call::Stage { .. } => CHANGES_STAGE,
        }
    }

    pub fn params(&self) -> Value {
        let worktree = self.worktree.clone();
        match self.call.clone() {
            Call::List(dir) => json(FilesList { worktree, dir }),
            Call::Read(path) => json(FilesRead { worktree, path }),
            Call::Find(text) => json(FilesFind { worktree, text }),
            Call::Changes(of) => json(ChangesList {
                worktree,
                against: of.against,
                ignore_spacing: of.ignore_spacing,
            }),
            Call::Diff { of, files, context } => json(ChangesDiff {
                worktree,
                against: of.against,
                ignore_spacing: of.ignore_spacing,
                files,
                context: Some(context),
            }),
            Call::Bases => json(ChangesBases { worktree }),
            Call::Stage { paths, stage, part } => json(ChangesStage {
                worktree,
                paths,
                stage,
                part,
            }),
        }
    }

    /// The core's `value` as the answer to this question.
    pub fn answer(&self, value: Value) -> Result<Answer, String> {
        Ok(match self.call {
            Call::List(_) => Answer::List(read(value)?),
            Call::Read(_) => Answer::Read(read(value)?),
            Call::Find(_) => Answer::Find(read(value)?),
            Call::Changes(_) => Answer::Changes(read(value)?),
            Call::Diff { .. } => Answer::Diff(read(value)?),
            Call::Bases => Answer::Bases(read(value)?),
            Call::Stage { .. } => Answer::Staged,
        })
    }
}
