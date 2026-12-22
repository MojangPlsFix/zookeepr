//! Tests that cannot run in an environment (testing/E2E.md §2.7). A test that needs a capability (`fish`,
//! `unprivileged`, …) this process lacks ends with `return skip_without(cap, why)`. `ZOOKEEPR_TEST_CAPS` lists what the
//! job or machine has, comma separated: skipping a listed capability fails the test, and so does any skip on GitHub
//! Actions when the job declares nothing. Without it (a developer machine) the skip is recorded and the test passes.
//! `just ci-lint` (rule `test-caps`) checks that every capability a test names is one some CI job has.
//!
//! std only: `fast_*` targets, which must not link the testkit, include this file by `#[path]`.

use std::io::Write as _;

/// Records that this test did not run for lack of `cap`: `skipped(cap) <test>: why` on stderr and in the file
/// `ZOOKEEPR_TEST_SKIP_LOG` (the `just` recipes print it after the run), or fails the test where the environment is
/// declared to have `cap`.
#[track_caller]
pub fn skip_without(cap: &str, why: &str) {
    let declared = std::env::var("ZOOKEEPR_TEST_CAPS").ok();
    let ci = std::env::var_os("GITHUB_ACTIONS").is_some();
    if let Some(refusal) = refusal(cap, declared.as_deref(), ci) {
        panic!("{refusal}: {why}");
    }
    let test = std::thread::current();
    let line = format!("skipped({cap}) {}: {why}\n", test.name().unwrap_or("?"));
    eprint!("{line}");
    if let Some(log) = std::env::var_os("ZOOKEEPR_TEST_SKIP_LOG")
        && let Ok(mut log) = std::fs::OpenOptions::new().append(true).create(true).open(log)
    {
        // One write per line: tests of one binary skip in parallel.
        let _ = log.write_all(line.as_bytes());
    }
}

/// Why skipping for lack of `cap` is a failure in this environment; `None` where the test may be skipped. `declared`
/// is `ZOOKEEPR_TEST_CAPS`, `ci` whether this is a GitHub Actions job.
pub fn refusal(cap: &str, declared: Option<&str>, ci: bool) -> Option<String> {
    match declared {
        Some(caps) if caps.split(',').any(|c| c.trim() == cap) => {
            Some(format!("ZOOKEEPR_TEST_CAPS declares `{cap}`, yet the test cannot run"))
        }
        Some(_) => None,
        None if ci => Some(format!(
            "this CI job declares no ZOOKEEPR_TEST_CAPS, so it cannot skip for `{cap}`"
        )),
        None => None,
    }
}
