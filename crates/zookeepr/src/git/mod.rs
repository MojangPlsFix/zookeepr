//! Git integration (PLAN "Git command table", D32). `porcelain` holds the pure output parsers; `resolve` decides
//! project resolution (G2, G8), `list` turns listings and statuses into model facts (G3), `refresh` and `script`
//! decide the status refresh and its triggers, `sys` runs it; `find` finds a repository where there is no git, `search` the git itself; `run` retries mutations that met an index lock; `view` is git as `files.*` and `changes.*` ask it.

pub mod find;
pub mod list;
pub mod porcelain;
pub mod refresh;
pub mod resolve;
pub mod run;
pub mod script;
pub mod search;
mod sys;
pub mod view;

pub use sys::{Callback, First, Mode, Refresher, Runner};
