//! What the terminal registry is asked for.

use zookeepr_proto::agent::{AgentList, AgentRestart, AgentSpawn, AgentWait};
use zookeepr_proto::closed::TerminalReopen;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Creator;
use zookeepr_proto::msg::{TerminalAttach, TerminalNew, TerminalRead, TerminalTarget};
use zookeepr_proto::picture::TerminalPicture;
use zookeepr_proto::terminal::{
    TerminalClose, TerminalLocate, TerminalPutFile, TerminalPutPart, TerminalScope, TerminalSend, TerminalSendKey,
    TerminalUpdate, TerminalWait,
};

/// A decoded `terminal.*` request for the terminal registry. Selectors (`terminal.new --worktree`,
/// `terminal.list`'s scope) resolve against the connection's `hello` caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermOp {
    New {
        params: TerminalNew,
        by: Creator,
        /// A worktree selector to start in, resolved against `caller`.
        worktree: Option<String>,
        caller: Caller,
    },
    List(TerminalScope, Caller),
    Detached,
    Read(TerminalRead),
    Kill(TerminalTarget),
    Close(TerminalClose),
    /// With the terminal it was sent from, when it was from one.
    Send(TerminalSend, Option<TerminalId>),
    SendKey(TerminalSendKey, Option<TerminalId>),
    LineEmpty(TerminalTarget),
    Clear(TerminalTarget),
    Locate(TerminalLocate),
    Wait(TerminalWait),
    PutFile(TerminalPutFile),
    PutPart(TerminalPutPart),
    Picture(TerminalPicture),
    /// `agent.spawn` by `by`; selectors resolve against `caller`.
    Spawn {
        params: AgentSpawn,
        by: Creator,
        caller: Caller,
    },
    /// `agent.list`; the scope's selectors resolve against `caller`.
    AgentList(AgentList, Caller),
    /// `agent.send`: `terminal.send` for agents.
    AgentSend(TerminalSend, Option<TerminalId>),
    /// `agent.output`: `terminal.read` for agents.
    AgentOutput(TerminalRead),
    /// `agent.wait --until turn-end`.
    AgentWait(AgentWait),
    /// `agent.mark_unread`.
    MarkUnread(TerminalTarget),
    Attach(TerminalAttach),
    /// `terminal.update`; its worktree resolves against `caller`.
    Update(TerminalUpdate, Caller),
    /// `terminal.resume`.
    Resume(TerminalTarget),
    /// `agent.restart`.
    Restart(AgentRestart),
    /// `terminal.closed`.
    Closed,
    /// `terminal.reopen`.
    Reopen(TerminalReopen),
    /// `core.resume_all`.
    ResumeAll,
    /// `core.linger`.
    Linger,
}
