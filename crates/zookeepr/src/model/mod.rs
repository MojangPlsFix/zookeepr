//! Workspace model: plain-folder (M1.D11) and git (M2.D1) projects with their worktree records and the terminal
//! tab records they own, persisted in `workspace.json`.
//!
//! Deciding code is pure and separate from IO:
//! `path` (per-environment path normalisation and the dedupe key), `names` (display-name validation and
//! uniqueness), `workspace` (state plus project and terminal handlers returning `upsert`/`remove` events),
//! `worktrees` (worktree records, user order and the git listing sync, fed plain structs by M2.G2/G3),
//! `groups` (manual groups, aliases and icon/colour choices, M2.P8) and `migrate` (the `workspace.json` version
//! ladder). `service` sequences them over the filesystem and the [`crate::store`] writer.

mod beside;
pub mod closed;
mod groups;
pub mod marks_file;
mod migrate;
mod names;
mod path;
mod removed;
mod service;
pub mod tabs_file;
mod workspace;
mod worktrees;

pub use groups::{Choices, Look};
pub use names::{unique_name, validate_name};
pub use path::{PathStyle, base_name, dedupe_key, normalize, resolve};
pub use removed::{Comments, Undone};
pub(crate) use service::contains;
pub use service::{OpenError, Outcome, Service, random_ids};
pub use workspace::{AddOutcome, RemoveOutcome, VERSION, Workspace};
pub(crate) use worktrees::no_worktrees;
pub use worktrees::{Admitted, GitRoot, Head, Listed, SyncOutcome};
