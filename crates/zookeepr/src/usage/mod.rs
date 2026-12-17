//! Usage (M4; PLAN §Usage, D48–D51): the readings an environment's daemon gathers on that environment's
//! credentials, token-free. This module holds everything but the providers' own readers, the HTTP layer and the
//! scheduler, which plug into [`provider::UsageProvider`] and [`shell::Usage`] later.
//!
//! Pure parts: [`time`] (timestamp and countdown helpers), [`merge`] (how readings combine and go stale),
//! [`statusline`] (the Claude post to a reading), [`manual`] (the manual reload decision), [`state`] (the held
//! readings and backoff) and [`store`] (the `usage.json` shape and its debounce). IO shell: [`shell`].

pub mod manual;
pub mod merge;
pub mod provider;
pub mod shell;
pub mod state;
pub mod statusline;
pub mod store;
pub mod time;

pub use shell::{Committer, Host, Usage};
