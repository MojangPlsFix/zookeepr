//! Workspace model: plain-folder projects, each with one implicit worktree that owns the terminal tab records,
//! persisted in `workspace.json` (M1.D11). M2.D1 extends it with git projects.
//!
//! Deciding code is pure and separate from IO:
//! `path` (per-environment path normalisation and the dedupe key), `names` (display-name validation and
//! uniqueness) and `workspace` (state plus command handlers returning `upsert`/`remove` events). `service`
//! sequences them over the filesystem and the [`crate::store`] writer.

mod names;
mod path;
mod service;
mod workspace;

pub use names::{unique_name, validate_name};
pub use path::{PathStyle, base_name, dedupe_key, normalize};
pub use service::{OpenError, Outcome, Service, random_ids};
pub use workspace::{AddOutcome, RemoveOutcome, VERSION, Workspace};
