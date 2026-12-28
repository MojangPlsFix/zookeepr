//! Notes on the changes of a worktree (`changes.note*`): what is kept ([`book`]), where their lines are now
//! ([`place`]), the message of the user's drafts ([`message`]), all pure, and the file they stay in ([`Shelf`]).

pub mod book;
pub mod message;
pub mod place;
mod shelf;

pub use shelf::{FILE, Shelf, Waits};
