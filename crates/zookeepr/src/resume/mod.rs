//! Auto-resume (M3.A8, M3.A9; D41, PLAN §Persistence and auto-resume): which lost terminals come back and how
//! ([`plan`]), when each launch happens ([`sched`]: shells first, then agents gated `max_parallel_agents` at a
//! time, backoff retries) and how a resume attempt's end is classified ([`retry`]). Pure deciding code; the daemon
//! side is `ipc::resumer`.

pub mod osc7577;
pub mod pid;
pub mod plan;
pub mod program;
pub mod retry;
pub mod returns;
pub mod sched;
