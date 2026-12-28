//! Cloning a repository as a project (user, 2026-12-28): `project.clone_plan` says where an address would go,
//! `project.clone` clones and adds it, `project.clone_cancel` stops it, and the `core` event tells how far it is. The
//! address is read by [`crate::repo_address`], by the core too.

use serde::{Deserialize, Serialize};

use crate::error::ErrorBody;
use crate::ids::OpId;
use crate::model::EnvPath;

/// `project.clone` [`CloneStart`] → op id, then what `project.add` answers, with `cloned`. Also the `welcome.features` entry of
/// a core that takes the three methods.
pub const PROJECT_CLONE: &str = "project.clone";
/// `project.clone_plan` [`ClonePlan`] → [`ClonePlanned`]: nothing is cloned.
pub const PROJECT_CLONE_PLAN: &str = "project.clone_plan";
/// `project.clone_cancel` [`CloneCancel`] → [`CloneCancelled`].
pub const PROJECT_CLONE_CANCEL: &str = "project.clone_cancel";

/// `detail` of the error of a clone that was cancelled: nobody has to be told.
pub const CANCELLED: &str = "cancelled";

/// `detail` of the error of a clone whose folder is the reason: another folder may do, the address is fine.
pub const FOLDER: &str = "folder";

/// `project.clone_plan` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClonePlan {
    pub address: String,
    /// The folder the user chose: the repository goes into it. One that is not there is the repository's own.
    pub path: String,
}

/// `project.clone_plan` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClonePlanned {
    /// The repository's address, cut from what was typed.
    pub address: String,
    /// The repository's name.
    pub name: String,
    /// Where it would go: a folder that is not there or empty, or with `exists` the checkout that is there.
    pub path: EnvPath,
    /// A checkout of this very repository is at `path`: adding it is enough.
    #[serde(default)]
    pub exists: bool,
}

/// `project.clone` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneStart {
    pub address: String,
    /// The repository's folder, as [`ClonePlanned`] names it: not there yet, or empty.
    pub path: String,
    /// `path` is the folder around it, and the repository names its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub into: bool,
    #[serde(default)]
    pub focus: bool,
}

/// `project.clone_cancel` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneCancel {
    pub op: OpId,
}

/// `project.clone_cancel` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneCancelled {
    /// False when it had ended already.
    pub cancelled: bool,
}

/// What git does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloneStep {
    /// It connects, signs in, or waits for the server.
    #[default]
    Connecting,
    Receiving,
    /// "Resolving deltas".
    Unpacking,
    /// "Updating files".
    Writing,
    /// A step a newer core sends.
    #[serde(other)]
    Unknown,
}

/// A clone a window started, in the `core` event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneState {
    pub op: OpId,
    /// The folder's name.
    pub name: String,
    pub address: String,
    pub path: EnvPath,
    #[serde(default)]
    pub step: CloneStep,
    /// Git's percentage of this step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    /// It failed while no window was there to be told; only in the snapshot of `events.subscribe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}
