//! Usage (M4; PLAN §Usage, D48–D51): the readings an environment's daemon gathers on that environment's
//! credentials, token-free. The providers' own readers and the scheduler plug into [`provider::UsageProvider`] and
//! [`shell::Usage`].
//!
//! Pure parts: [`time`] (timestamp and countdown helpers), [`merge`] (how readings combine and go stale),
//! [`statusline`] (the Claude post to a reading), [`manual`] (the manual reload decision), [`state`] (the held
//! readings and backoff), [`store`] (the `usage.json` shape and its debounce), [`http`] (the transport contract and
//! limits), [`creds`] (the credential watch and auth hold) and [`scheduler`] (what to fetch and when). IO: [`shell`],
//! `scheduler_sys` (the scheduler thread), `http_sys`, `creds_sys`.

pub(crate) mod b64;
pub mod claude;
pub mod codex;
pub mod copilot;
mod copilot_sys;
pub mod cred_fs;
mod cred_fs_sys;
pub mod creds;
mod creds_sys;
#[cfg(feature = "test-hooks")]
pub mod fixture_sys;
pub mod http;
pub(crate) mod http_sys;
pub mod inject;
mod inject_sys;
pub mod manual;
pub mod merge;
pub mod provider;
pub mod reporter;
pub mod reporter_sys;
pub mod scheduler;
pub mod shell;
pub mod state;
pub mod statusline;
pub mod store;
pub mod time;
pub mod wire;

pub use copilot_sys::provider as copilot_provider;
pub use cred_fs_sys::StdFs;
pub use creds_sys::{fingerprinter, signature_of};
pub use http_sys::UreqTransport;
pub use inject_sys::settings as claude_settings;
pub use shell::{Committer, Host, Usage, open_file};
