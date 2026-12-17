//! `terminal.update`'s wire name and params (M1.T9, M3.U4); [`super::on_msg`] decodes it into a `TermOp`.

use serde::Serialize;
use zookeepr_proto::ids::TerminalId;

/// `terminal.update` [`TerminalUpdate`] → `{}`: moves and/or renames a tab; both persist (debounced).
pub const TERMINAL_UPDATE: &str = "terminal.update";

/// `terminal.update` params: `order` is the tab's new index among its worktree's tabs (clamped); `title` is the
/// user's name for the tab, and an empty one clears it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct TerminalUpdate {
    pub id: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `true`: the agent's latest result was seen (D39).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<bool>,
}
