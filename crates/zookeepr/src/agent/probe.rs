//! Per-environment harness probes (M3.A5, D40): whether Codex takes `--no-daemon` (a shared Codex daemon would
//! take the first terminal's identity and die with it). `agents.codex_no_daemon = "auto"` asks `codex --help` once
//! per daemon (and update) and caches the answer; `true`/`false` force the flag and never run Codex.

use std::sync::{Mutex, PoisonError};

use zookeepr_proto::msg::AutoBool;

/// The flag the help text must list.
pub const NO_DAEMON: &str = "--no-daemon";

/// Whether a `codex --help` text lists `--no-daemon` as an option word (not as part of a longer flag).
pub fn lists_no_daemon(help: &str) -> bool {
    help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .any(|word| word == NO_DAEMON)
}

/// The cached `codex --help` answer of one environment.
#[derive(Debug, Default)]
pub struct CodexProbe {
    supported: Mutex<Option<bool>>,
}

impl CodexProbe {
    /// Whether to pass `--no-daemon` under `setting`. `help` runs `codex --help` (its stdout, `None` when it
    /// failed) and is called at most once until [`CodexProbe::forget`], also for concurrent callers; a failed run
    /// counts as "not supported".
    pub fn no_daemon(&self, setting: AutoBool, help: impl FnOnce() -> Option<String>) -> bool {
        match setting {
            AutoBool::Fixed(on) => on,
            AutoBool::Auto => *self
                .supported
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(|| help().is_some_and(|text| lists_no_daemon(&text))),
        }
    }

    /// The harness was updated: the next launch asks the new version.
    pub fn forget(&self) {
        *self.supported.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn help_text_lists_the_flag_only_as_a_whole_word() {
        assert!(lists_no_daemon(
            "Options:\n      --no-daemon  Run without the shared daemon\n"
        ));
        assert!(lists_no_daemon("[--no-daemon]"));
        assert!(!lists_no_daemon("Options:\n  --daemon\n"));
        assert!(!lists_no_daemon("--no-daemonize"));
        assert!(!lists_no_daemon("x--no-daemon"));
        assert!(!lists_no_daemon(""));
    }

    #[test]
    fn auto_runs_help_once_and_caches_the_answer() {
        let probe = CodexProbe::default();
        let runs = Cell::new(0);
        let help = |text: Option<&str>| {
            runs.set(runs.get() + 1);
            text.map(str::to_owned)
        };
        assert!(probe.no_daemon(AutoBool::Auto, || help(Some("  --no-daemon"))));
        assert!(probe.no_daemon(AutoBool::Auto, || help(None)));
        assert_eq!(runs.get(), 1);
        // An update may bring or drop the flag.
        probe.forget();
        assert!(!probe.no_daemon(AutoBool::Auto, || help(Some("  --model"))));
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn auto_without_the_flag_or_with_a_failed_run_omits_it() {
        let probe = CodexProbe::default();
        assert!(!probe.no_daemon(AutoBool::Auto, || Some("  --model".to_owned())));
        let failed = CodexProbe::default();
        assert!(!failed.no_daemon(AutoBool::Auto, || None));
    }

    #[test]
    fn fixed_settings_never_run_help() {
        let probe = CodexProbe::default();
        let run = || -> Option<String> { panic!("codex --help must not run") };
        assert!(probe.no_daemon(AutoBool::Fixed(true), run));
        assert!(!probe.no_daemon(AutoBool::Fixed(false), run));
        assert!(!probe.no_daemon(AutoBool::Auto, || None));
    }
}
