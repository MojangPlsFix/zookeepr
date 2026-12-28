//! Git mutations (G11 add, G14 remove, G15 branch delete; PLAN "Git command table"): an index-lock collision with
//! another git (an agent's, say) is retried exactly once after 500 ms, then reported as it is. Read-only commands
//! never pass through here, so they are never retried (AC-GIT-13). Pure over the injected [`GitIo`].

use std::time::Duration;

use crate::exec::{ExecError, ExecOutput, ExecRequest};

/// The delay before the one retry of a mutation that met another git's `index.lock`.
pub const INDEX_LOCK_RETRY: Duration = Duration::from_millis(500);

/// What a git flow does to the world: run one command and wait for it, and pause.
pub trait GitIo {
    fn run(&mut self, req: ExecRequest) -> Result<ExecOutput, ExecError>;
    fn pause(&mut self, wait: Duration);
}

/// Whether `out` failed because another git held the index lock.
#[must_use]
pub fn index_locked(out: &ExecOutput) -> bool {
    out.code != Some(0) && out.stderr.contains("index.lock': File exists")
}

/// Runs mutation `req`; an index-lock failure is retried once after [`INDEX_LOCK_RETRY`].
pub fn mutation(io: &mut impl GitIo, req: ExecRequest) -> Result<ExecOutput, ExecError> {
    let first = io.run(req.clone())?;
    if !index_locked(&first) {
        return Ok(first);
    }
    io.pause(INDEX_LOCK_RETRY);
    io.run(req)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::git::resolve;

    /// A scripted git: answers requests in order from `answers`, records each request with the virtual time it
    /// started at, and advances the virtual clock by each pause and by a timeout's full length.
    #[derive(Default)]
    pub(crate) struct Fake {
        pub answers: VecDeque<Result<ExecOutput, ExecError>>,
        pub calls: Vec<(Duration, Vec<String>)>,
        /// Each call's timeout.
        pub timeouts: Vec<Duration>,
        pub now: Duration,
    }

    pub(crate) fn out(code: i32, stdout: &str, stderr: &str) -> Result<ExecOutput, ExecError> {
        Ok(ExecOutput {
            code: Some(code),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            stdout_truncated: false,
            stderr_truncated: false,
            elapsed: Duration::ZERO,
            bytes: Vec::new(),
        })
    }

    impl Fake {
        pub(crate) fn new(answers: impl IntoIterator<Item = Result<ExecOutput, ExecError>>) -> Fake {
            Fake {
                answers: answers.into_iter().collect(),
                ..Fake::default()
            }
        }

        /// The git arguments of each call after `git -c core.longpaths=true -C <dir>`, space-joined.
        pub(crate) fn commands(&self) -> Vec<String> {
            self.calls.iter().map(|(_, argv)| argv[5..].join(" ")).collect()
        }
    }

    impl GitIo for Fake {
        fn run(&mut self, req: ExecRequest) -> Result<ExecOutput, ExecError> {
            self.calls.push((self.now, req.argv.clone()));
            self.timeouts.push(req.timeout);
            let answer = self
                .answers
                .pop_front()
                .unwrap_or_else(|| panic!("unexpected git {:?}", req.argv));
            if answer == Err(ExecError::Timeout) {
                self.now += req.timeout;
            }
            answer
        }

        fn pause(&mut self, wait: Duration) {
            self.now += wait;
        }
    }

    const LOCKED: &str = "fatal: Unable to create '/r/.git/index.lock': File exists.\n";

    fn add() -> ExecRequest {
        crate::git::script::git("/r", &["worktree", "add", "/w", "x"])
    }

    #[test]
    fn index_lock_retry_once() {
        // AC-GIT-13: the retry succeeds.
        let mut io = Fake::new([out(128, "", LOCKED), out(0, "", "")]);
        assert_eq!(mutation(&mut io, add()).unwrap().code, Some(0));
        assert_eq!(io.calls.len(), 2);
        assert_eq!(io.calls[1].0, INDEX_LOCK_RETRY, "retried after 500 ms");
        assert_eq!(io.calls[0].1, io.calls[1].1);

        // The retry fails again: reported as git_failed, stderr cut to 4 KiB.
        let long = format!("{LOCKED}{}", "x".repeat(8192));
        let mut io = Fake::new([out(128, "", &long), out(128, "", &long)]);
        let failed = mutation(&mut io, add()).unwrap();
        assert_eq!(io.calls.len(), 2, "exactly one retry");
        let err = resolve::exited("worktree add", &failed);
        assert_eq!(err.code, zookeepr_proto::error::ErrorCode::GitFailed);
        assert!(err.message.len() <= resolve::MAX_STDERR + 64, "{}", err.message.len());

        // Any other failure, and a success, run once.
        let mut io = Fake::new([out(128, "", "fatal: invalid reference: main\n")]);
        assert_eq!(mutation(&mut io, add()).unwrap().code, Some(128));
        assert_eq!(io.calls.len(), 1);
        let mut io = Fake::new([out(0, "", LOCKED)]);
        assert_eq!(mutation(&mut io, add()).unwrap().code, Some(0));
        assert_eq!(io.calls.len(), 1, "a success is never retried");
        let mut io = Fake::new([Err(ExecError::Timeout)]);
        assert_eq!(mutation(&mut io, add()), Err(ExecError::Timeout));
        assert_eq!(io.calls.len(), 1);
    }

    #[test]
    fn index_locked_needs_a_failure_and_the_lock_message() {
        assert!(index_locked(&out(128, "", LOCKED).unwrap()));
        assert!(!index_locked(&out(0, "", LOCKED).unwrap()));
        assert!(!index_locked(&out(128, LOCKED, "other").unwrap()));
    }
}
