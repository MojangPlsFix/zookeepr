//! What a bar over the terminal starts with: one sign for each thing it can tell, so that work that goes on never looks like
//! something that failed (ui-spec `[signs]`, DECISIONS "One look for one thing"). `ui/root/bar.rs` draws it.

/// The sign of a bar. One that only tells something has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// A connection was lost or refused: the plug.
    Lost,
    /// Something failed.
    Failed,
    /// Work goes on: the arc of a working agent.
    Works,
    /// An agent waits for the user: its "!".
    Waits,
}
