//! Cloning a repository as a project (user, 2026-12-28; `project.clone`): where it goes ([`target`]), how far git is
//! ([`progress`]), what its failure means ([`failure`]) and the note that lets the next core clean up ([`journal`]) are pure;
//! [`sys`] makes, moves and deletes the files. The clones of a running core are in `ipc::clones`.
//!
//! Git writes to a folder of the clone's own, which becomes the target only once git is done. So nothing half looks whole,
//! and what is deleted after a failure is never a folder that was there before.

pub mod failure;
pub mod git;
pub mod journal;
pub mod progress;
pub mod sys;
pub mod target;
