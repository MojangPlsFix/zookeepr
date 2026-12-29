//! The sidebar "Files and changes" and the page of its tab (DECISIONS "Files and changes in a sidebar"): [`hub`] holds
//! what is known of the current worktree's files, [`list`] draws the sidebar, [`page`] a file or the changes.

mod ansi;
pub mod changes_rows;
pub mod code;
pub mod hub;
pub mod list;
pub mod look;
pub mod page;
mod pictures;
mod rows;
mod tick;

pub use rows::{DraggedFile, Ghost, ahead_behind, counts, plain};
