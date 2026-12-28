//! Journeys (testing/E2E.md §2.7, §2.11): a test declared with [`zk_journey!`](crate::zk_journey) runs its steps
//! through [`Journey::step`], each tagged with the AC ids it exercises. Steps, CLI runs and process starts/exits
//! land on one monotonic axis in `timeline.jsonl`; on failure (or with `ZOOKEEPR_TEST_KEEP_ARTIFACTS=1`) the
//! journey writes `timeline.jsonl` and `summary.md` into `target/e2e-artifacts/<binary>/<test>/<seed>/`, next to
//! what each instance collected there. The seed (so the directory) is the same for every run of a test, so a failed
//! run's directory is moved aside to `<seed>-failed-<n>` when the test runs again (`just e2e --repeat`), not erased.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;

use serde_json::{Value, json};

use crate::{Must, seed, workspace_target};

/// A journey's registration: what `#[zk_journey]` declares (E2E.md §2.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    /// `E2E-03`.
    pub id: &'static str,
    pub milestone: &'static str,
    /// Comma list of `linux`, `windows`, or exactly one of `wsl` (a real distro from the Windows side, WSL1 or WSL2:
    /// CI's WSL1 `e2e-wsl`) and `wsl2` (needs WSL2: the local `just win-e2e-wsl2`; the test name contains `_wsl2`).
    pub platforms: &'static str,
    /// `fast` or `full`; a `full` journey's test name ends in `_full` so `just e2e --tier fast` can leave it out.
    pub tier: &'static str,
    /// The test function's name.
    pub test: &'static str,
}

impl Meta {
    /// Checks the naming rules: `E2E-<nn>` → `e2e_<nn>_…`, a known tier (`full` ↔ `_full`) and platform list
    /// (`wsl2` ↔ `_wsl2` in the name).
    pub fn validate(&self) -> Result<(), String> {
        let nn = self
            .id
            .strip_prefix("E2E-")
            .filter(|nn| nn.len() == 2 && nn.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| format!("journey id {:?} is not E2E-<nn>", self.id))?;
        let prefix = format!("e2e_{nn}_");
        if !self.test.starts_with(&prefix) || self.test.len() == prefix.len() {
            return Err(format!(
                "journey {} must be named {prefix}<what>, not {}",
                self.id, self.test
            ));
        }
        match (self.tier, self.test.ends_with("_full")) {
            ("fast", false) | ("full", true) => {}
            ("fast" | "full", _) => {
                return Err(format!(
                    "{}: tier {} and the `_full` suffix disagree",
                    self.test, self.tier
                ));
            }
            (other, _) => return Err(format!("{}: tier {other:?} is not fast|full", self.test)),
        }
        let platforms: Vec<&str> = self.platforms.split(',').map(str::trim).collect();
        if platforms
            .iter()
            .any(|p| !matches!(*p, "linux" | "windows" | "wsl" | "wsl2"))
        {
            return Err(format!(
                "{}: platforms {:?} must be linux|windows|wsl|wsl2",
                self.test, self.platforms
            ));
        }
        let wsl = platforms.iter().filter(|p| p.starts_with("wsl")).count();
        if wsl > 0 && platforms.len() > 1 {
            return Err(format!(
                "{}: a WSL test names only `wsl` or only `wsl2`, not {:?}",
                self.test, self.platforms
            ));
        }
        if platforms.contains(&"wsl2") != self.test.contains("_wsl2") {
            return Err(format!(
                "{}: platform `wsl2` and `_wsl2` in the name go together",
                self.test
            ));
        }
        Ok(())
    }

    /// Whether the journey runs on `os` (`std::env::consts::OS`); a WSL journey runs from the Windows side.
    pub fn runs_on(&self, os: &str) -> bool {
        self.platforms
            .split(',')
            .map(str::trim)
            .any(|p| p == os || (os == "windows" && p.starts_with("wsl")))
    }
}

/// Declares a journey test:
///
/// ```ignore
/// zk_journey! {
///     id = "E2E-03", milestone = "M1", platforms = "linux,windows", tier = "fast",
///     fn e2e_03_close_reopen(j) { j.step("close", &["AC-TRAY-01"], || {}); }
/// }
/// ```
///
/// The test is compiled only where the caller's `cfg` allows; it never skips at runtime.
#[macro_export]
macro_rules! zk_journey {
    (
        id = $id:literal, milestone = $ms:literal, platforms = $pl:literal, tier = $tier:literal,
        fn $name:ident($j:ident) $body:block
    ) => {
        #[test]
        fn $name() {
            $crate::journey::Journey::run(
                $crate::journey::Meta {
                    id: $id,
                    milestone: $ms,
                    platforms: $pl,
                    tier: $tier,
                    test: stringify!($name),
                },
                |$j: &mut $crate::journey::Journey| $body,
            );
        }
    };
}

static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Milliseconds on the process's monotonic axis (shared by every timeline of this test process).
pub fn now_ms() -> u64 {
    u64::try_from(ORIGIN.elapsed().as_millis()).unwrap_or(u64::MAX)
}

thread_local! {
    static TIMELINE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// One timeline line: `{"t_ms":…, "kind":…, …fields}`.
pub fn timeline_line(t_ms: u64, kind: &str, fields: Value) -> String {
    let mut line = format!("{{\"t_ms\":{t_ms},\"kind\":{}", json!(kind));
    if let Value::Object(fields) = fields {
        for (key, value) in fields {
            line.push_str(&format!(",{}:{value}", json!(key)));
        }
    }
    line.push('}');
    line
}

/// Records an event on the running journey's timeline (no-op outside a journey or off its thread).
pub fn record(kind: &str, fields: Value) {
    TIMELINE.with(|t| {
        if let Some(lines) = t.borrow_mut().as_mut() {
            lines.push(timeline_line(now_ms(), kind, fields));
        }
    });
}

/// `ZOOKEEPR_TEST_KEEP_ARTIFACTS=1`.
pub fn keep_artifacts() -> bool {
    keep_from(std::env::var("ZOOKEEPR_TEST_KEEP_ARTIFACTS").ok().as_deref())
}

/// [`keep_artifacts`] over an explicit variable value.
pub fn keep_from(var: Option<&str>) -> bool {
    var == Some("1")
}

/// The test binary's name without cargo's `-<hash>` suffix.
pub fn binary_name(exe: &Path) -> String {
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("unknown");
    match stem.rsplit_once('-') {
        Some((name, hash)) if !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()) => name.to_owned(),
        _ => stem.to_owned(),
    }
}

/// `target/e2e-artifacts/<binary>/<test>/<seed>/`.
pub fn artifacts_dir(test: &str, seed: u64) -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    workspace_target()
        .join("e2e-artifacts")
        .join(binary_name(&exe))
        // A test in a module: Windows takes no colon in a file's name.
        .join(test.replace("::", "."))
        .join(seed.to_string())
}

/// Clears the previous run's artefacts in `dir`; a failed run's are kept beside it, in the first free
/// `<dir>-failed-<n>`, so a later passing run of the same test and seed does not erase the evidence.
fn clear_previous(dir: &Path) {
    let failed = std::fs::read_to_string(dir.join("summary.md")).is_ok_and(|s| s.contains("- result: FAILED"));
    if !failed {
        let _ = std::fs::remove_dir_all(dir);
        return;
    }
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("run");
    let aside = (1..)
        .map(|n| dir.with_file_name(format!("{name}-failed-{n}")))
        .find(|p| !p.exists())
        .must("a free name");
    if let Err(err) = std::fs::rename(dir, &aside) {
        eprintln!("zookeepr-testkit: cannot keep the failed run {}: {err}", dir.display());
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The text of a panic payload.
pub fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_else(|| "non-string panic".to_owned())
}

/// The running journey.
pub struct Journey {
    meta: Meta,
    seed: u64,
    dir: PathBuf,
    /// The step running now (left set when it panics).
    step: Option<(String, Vec<String>)>,
    acs: BTreeSet<String>,
    /// Instances made so far (their artefact directories are numbered).
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    instances: usize,
}

/// What `summary.md` reports.
pub struct Summary<'a> {
    pub meta: &'a Meta,
    pub seed: u64,
    pub step: Option<&'a (String, Vec<String>)>,
    pub failure: Option<&'a str>,
    /// `(instance dir name, last lines of its core.log)`.
    pub logs: Vec<(String, String)>,
    /// `(instance dir name, leak-check result)`.
    pub leaks: Vec<(String, String)>,
}

impl Summary<'_> {
    pub fn render(&self) -> String {
        let mut out = format!("# {} · {}\n\n", self.meta.id, self.meta.test);
        let _ = writeln!(
            out,
            "- result: {}",
            if self.failure.is_some() { "FAILED" } else { "passed" }
        );
        match self.step {
            Some((name, acs)) => {
                let _ = writeln!(out, "- failing step: {name} ({})", acs.join(", "));
            }
            None if self.failure.is_some() => {
                let _ = writeln!(out, "- failing step: none (setup or cleanup)");
            }
            None => {}
        }
        let _ = writeln!(out, "- seed: {}", self.seed);
        let _ = writeln!(out, "- reproduce: `just e2e {} --seed {}`", self.meta.id, self.seed);
        if let Some(failure) = self.failure {
            let _ = writeln!(out, "\n## Failure\n\n```\n{failure}\n```");
        }
        for (name, leak) in &self.leaks {
            let _ = writeln!(out, "\n## Leak check ({name})\n\n```\n{}\n```", leak.trim_end());
        }
        for (name, log) in &self.logs {
            let _ = writeln!(
                out,
                "\n## core.log ({name}, last 50 lines)\n\n```\n{}\n```",
                log.trim_end()
            );
        }
        out
    }
}

/// The last `n` lines of `text`.
pub fn tail_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

impl Journey {
    /// Runs `body` as the journey `meta`; panics (after writing artefacts) when it fails.
    pub fn run(meta: Meta, body: impl FnOnce(&mut Journey)) {
        meta.validate().must("journey declaration");
        assert!(
            meta.runs_on(std::env::consts::OS),
            "{} does not list {}: compile it out with cfg instead of running it",
            meta.test,
            std::env::consts::OS
        );
        let seed = seed(meta.test);
        let dir = artifacts_dir(meta.test, seed);
        clear_previous(&dir);
        let mut journey = Journey {
            meta,
            seed,
            dir,
            step: None,
            acs: BTreeSet::new(),
            instances: 0,
        };
        TIMELINE.with(|t| *t.borrow_mut() = Some(Vec::new()));
        record("journey", json!({"id": meta.id, "test": meta.test, "seed": seed}));
        let outcome = catch_unwind(AssertUnwindSafe(|| body(&mut journey)));
        let lines = TIMELINE.with(|t| t.borrow_mut().take()).unwrap_or_default();
        let failure = outcome.as_ref().err().map(|p| panic_text(p.as_ref()));
        if failure.is_some() || keep_artifacts() {
            journey.write_artifacts(&lines, failure.as_deref());
        }
        if let Err(payload) = outcome {
            eprintln!("artefacts: {}", journey.dir.display());
            resume_unwind(payload);
        }
    }

    fn write_artifacts(&self, timeline: &[String], failure: Option<&str>) {
        std::fs::create_dir_all(&self.dir).must(format!("create {}", self.dir.display()));
        let mut text = timeline.join("\n");
        text.push('\n');
        std::fs::write(self.dir.join("timeline.jsonl"), text).must("write timeline.jsonl");
        let (mut logs, mut leaks) = (Vec::new(), Vec::new());
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Ok(log) = std::fs::read_to_string(entry.path().join("core.log")) {
                logs.push((name.clone(), tail_lines(&log, 50)));
            }
            if let Ok(leak) = std::fs::read_to_string(entry.path().join("leak-check.txt")) {
                leaks.push((name, leak));
            }
        }
        logs.sort();
        leaks.sort();
        let summary = Summary {
            meta: &self.meta,
            seed: self.seed,
            step: self.step.as_ref(),
            failure,
            logs,
            leaks,
        };
        std::fs::write(self.dir.join("summary.md"), summary.render()).must("write summary.md");
    }

    pub fn meta(&self) -> &Meta {
        &self.meta
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Where this journey's artefacts go.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The union of the steps' AC ids so far.
    pub fn acs(&self) -> Vec<&str> {
        self.acs.iter().map(String::as_str).collect()
    }

    /// Runs one step tagged with `acs`.
    pub fn step<R>(&mut self, name: &str, acs: &[&str], f: impl FnOnce() -> R) -> R {
        let acs: Vec<String> = acs.iter().map(|a| (*a).to_owned()).collect();
        self.acs.extend(acs.iter().cloned());
        record("step", json!({"step": name, "acs": acs, "phase": "start"}));
        self.step = Some((name.to_owned(), acs));
        let value = f();
        self.step = None;
        record("step", json!({"step": name, "phase": "end"}));
        value
    }

    /// The artefact directory of the next instance (`instance-1`, `instance-2`, …).
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    fn next_instance_dir(&mut self) -> PathBuf {
        self.instances += 1;
        self.dir.join(format!("instance-{}", self.instances))
    }

    /// A fresh instance whose artefacts land in this journey's directory.
    #[cfg(any(target_os = "linux", windows))]
    pub fn instance(
        &mut self,
        configure: impl FnOnce(crate::InstanceBuilder) -> crate::InstanceBuilder,
    ) -> crate::Instance {
        let dir = self.next_instance_dir();
        let builder = crate::Instance::builder().test_name(self.meta.test).artifacts_to(dir);
        configure(builder).build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(id: &'static str, test: &'static str, tier: &'static str, platforms: &'static str) -> Meta {
        Meta {
            id,
            milestone: "M1",
            platforms,
            tier,
            test,
        }
    }

    #[test]
    fn validate_naming_rules() {
        assert_eq!(
            meta("E2E-03", "e2e_03_close", "fast", "linux, windows").validate(),
            Ok(())
        );
        assert_eq!(meta("E2E-04", "e2e_04_loop_full", "full", "linux").validate(), Ok(()));
        assert_eq!(meta("E2E-22", "e2e_22_stop_full", "full", "wsl").validate(), Ok(()));
        assert_eq!(
            meta("E2E-22", "e2e_22_shutdown_wsl2_full", "full", "wsl2").validate(),
            Ok(())
        );
        for (m, needle) in [
            (meta("E2E-3", "e2e_3_x", "fast", "linux"), "is not E2E-<nn>"),
            (meta("E2E-0a", "e2e_0a_x", "fast", "linux"), "is not E2E-<nn>"),
            (meta("X-03", "e2e_03_x", "fast", "linux"), "is not E2E-<nn>"),
            (
                meta("E2E-03", "e2e_04_x", "fast", "linux"),
                "must be named e2e_03_<what>",
            ),
            (meta("E2E-03", "e2e_03_", "fast", "linux"), "must be named"),
            (meta("E2E-03", "e2e_03_x_full", "fast", "linux"), "disagree"),
            (meta("E2E-03", "e2e_03_x", "full", "linux"), "disagree"),
            (meta("E2E-03", "e2e_03_x", "slow", "linux"), "is not fast|full"),
            (
                meta("E2E-03", "e2e_03_x", "fast", "linux,mac"),
                "linux|windows|wsl|wsl2",
            ),
            (
                meta("E2E-03", "e2e_03_x", "fast", "linux,wsl"),
                "names only `wsl` or only `wsl2`",
            ),
            (meta("E2E-22", "e2e_22_x_full", "full", "wsl,wsl2"), "names only"),
            (meta("E2E-22", "e2e_22_x_full", "full", "wsl2"), "go together"),
            (meta("E2E-22", "e2e_22_x_wsl2_full", "full", "wsl"), "go together"),
        ] {
            let err = m.validate().unwrap_err();
            assert!(err.contains(needle), "{err}");
        }
    }

    #[test]
    fn runs_on_lists() {
        let m = meta("E2E-03", "e2e_03_x", "fast", "linux, windows");
        assert!(m.runs_on("linux") && m.runs_on("windows"));
        assert!(!m.runs_on("wsl") && !m.runs_on("macos"));
        for p in ["wsl", "wsl2"] {
            let w = meta("E2E-20", "e2e_20_x_full", "full", p);
            assert!(w.runs_on("windows") && !w.runs_on("linux"), "{p}");
        }
    }

    #[test]
    fn binary_names_drop_the_hash() {
        assert_eq!(
            binary_name(Path::new("/t/deps/e2e_journeys-0a1b2c3d4e5f6789")),
            "e2e_journeys"
        );
        assert_eq!(binary_name(Path::new("/t/deps/zk-emit")), "zk-emit");
        assert_eq!(binary_name(Path::new("/t/deps/plain")), "plain");
        assert_eq!(binary_name(Path::new("/t/deps/a-")), "a-");
        assert_eq!(binary_name(Path::new("")), "unknown");
    }

    #[test]
    fn timeline_lines_and_tails() {
        assert_eq!(
            timeline_line(5, "step", json!({"step":"a"})),
            r#"{"t_ms":5,"kind":"step","step":"a"}"#
        );
        assert_eq!(timeline_line(1, "x", Value::Null), r#"{"t_ms":1,"kind":"x"}"#);
        assert_eq!(tail_lines("a\nb\nc\n", 2), "b\nc");
        assert_eq!(tail_lines("a", 5), "a");
        assert_eq!(tail_lines("", 5), "");
        assert!(now_ms() <= now_ms());
    }

    #[test]
    fn panic_payload_text() {
        assert_eq!(panic_text(&"s"), "s");
        assert_eq!(panic_text(&String::from("t")), "t");
        assert_eq!(panic_text(&5), "non-string panic");
    }

    #[test]
    fn summary_names_step_seed_and_reproduce() {
        let m = meta("E2E-04", "e2e_04_crash", "fast", "linux");
        let step = (
            "kill -9".to_owned(),
            vec!["AC-PERSIST-13".to_owned(), "AC-CORE-06".to_owned()],
        );
        let text = Summary {
            meta: &m,
            seed: 9137,
            step: Some(&step),
            failure: Some("boom"),
            logs: vec![("instance-1".to_owned(), "l1\nl2".to_owned())],
            leaks: vec![("instance-1".to_owned(), "leaked processes: 1\n".to_owned())],
        }
        .render();
        assert!(text.starts_with("# E2E-04 · e2e_04_crash\n"));
        assert!(text.contains("- result: FAILED\n"));
        assert!(text.contains("- failing step: kill -9 (AC-PERSIST-13, AC-CORE-06)\n"));
        assert!(text.contains("- seed: 9137\n"));
        assert!(text.contains("`just e2e E2E-04 --seed 9137`"));
        assert!(text.contains("```\nboom\n```"));
        assert!(text.contains("## core.log (instance-1, last 50 lines)\n\n```\nl1\nl2\n```"));
        assert!(text.contains("## Leak check (instance-1)\n\n```\nleaked processes: 1\n```"));
        let setup = Summary {
            meta: &m,
            seed: 1,
            step: None,
            failure: Some("x"),
            logs: vec![],
            leaks: vec![],
        }
        .render();
        assert!(setup.contains("failing step: none (setup or cleanup)"));
        let passed = Summary {
            meta: &m,
            seed: 1,
            step: None,
            failure: None,
            logs: vec![],
            leaks: vec![],
        }
        .render();
        assert!(passed.contains("- result: passed") && !passed.contains("failing step"));
    }

    #[test]
    fn keep_and_clock_and_dirs() {
        assert!(keep_from(Some("1")));
        assert!(!keep_from(Some("0")) && !keep_from(None));
        let var = std::env::var("ZOOKEEPR_TEST_KEEP_ARTIFACTS").ok();
        assert_eq!(keep_artifacts(), keep_from(var.as_deref()));
        assert_eq!(keep_artifacts(), var.as_deref() == Some("1"));
        let before = now_ms();
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert!(now_ms() >= before + 3);
        let dir = artifacts_dir("e2e_03_x", 42);
        assert!(
            dir.ends_with("e2e-artifacts/zookeepr_testkit/e2e_03_x/42"),
            "{}",
            dir.display()
        );
        let mut j = Journey {
            meta: meta("E2E-03", "e2e_03_x", "fast", "linux"),
            seed: 1,
            dir: PathBuf::from("/a"),
            step: None,
            acs: BTreeSet::new(),
            instances: 0,
        };
        assert_eq!(j.next_instance_dir(), PathBuf::from("/a/instance-1"));
        assert_eq!(j.next_instance_dir(), PathBuf::from("/a/instance-2"));
    }

    #[test]
    fn run_passes_the_seed_and_writes_artefacts_only_on_failure() {
        let ok = Meta {
            id: "E2E-99",
            milestone: "M1",
            platforms: "linux,windows",
            tier: "fast",
            test: "e2e_99_kit_selftest_ok",
        };
        let mut seen = None;
        Journey::run(ok, |j| {
            seen = Some((j.seed(), j.meta().id, j.dir().to_path_buf()));
            j.step("a", &["AC-X"], || ());
        });
        let (seed_seen, id, dir) = seen.expect("the body ran");
        assert_eq!((seed_seen, id), (seed("e2e_99_kit_selftest_ok"), "E2E-99"));
        assert_eq!(dir.exists(), keep_artifacts());

        let bad = Meta {
            test: "e2e_99_kit_selftest_fail",
            ..ok
        };
        let _ = std::fs::remove_dir_all(artifacts_dir(bad.test, 0).parent().unwrap());
        let err = catch_unwind(|| Journey::run(bad, |j| j.step("breaks", &["AC-Y"], || panic!("boom")))).unwrap_err();
        assert_eq!(panic_text(err.as_ref()), "boom");
        let dir = artifacts_dir(bad.test, seed(bad.test));
        let summary = std::fs::read_to_string(dir.join("summary.md")).unwrap();
        assert!(summary.contains("- failing step: breaks (AC-Y)"), "{summary}");
        let timeline = std::fs::read_to_string(dir.join("timeline.jsonl")).unwrap();
        assert!(timeline.lines().count() >= 2 && timeline.contains("\"step\":\"breaks\""));
        // The next run of the same test (same seed, same directory) passes: the failed run's artefacts stay.
        Journey::run(bad, |j| j.step("passes", &["AC-Y"], || ()));
        let kept = dir.with_file_name(format!("{}-failed-1", seed(bad.test)));
        let summary = std::fs::read_to_string(kept.join("summary.md")).unwrap();
        assert!(summary.contains("- failing step: breaks (AC-Y)"), "{summary}");
        assert_eq!(dir.exists(), keep_artifacts(), "the passing run's own directory");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        let _ = std::fs::remove_dir_all(artifacts_dir(ok.test, 0).parent().unwrap());
    }

    #[test]
    fn steps_record_on_the_timeline_and_collect_acs() {
        TIMELINE.with(|t| *t.borrow_mut() = Some(Vec::new()));
        let mut j = Journey {
            meta: meta("E2E-03", "e2e_03_x", "fast", "linux"),
            seed: 1,
            dir: PathBuf::new(),
            step: None,
            acs: BTreeSet::new(),
            instances: 0,
        };
        assert_eq!(j.step("one", &["AC-B", "AC-A"], || 7), 7);
        j.step("two", &["AC-A"], || ());
        assert_eq!(j.acs(), vec!["AC-A", "AC-B"]);
        assert!(j.step.is_none());
        let failed = catch_unwind(AssertUnwindSafe(|| j.step("bad", &["AC-C"], || panic!("x"))));
        assert!(failed.is_err());
        assert_eq!(j.step.as_ref().map(|s| s.0.as_str()), Some("bad"));
        record("cli", json!({"argv":["a"]}));
        let lines = TIMELINE.with(|t| t.borrow_mut().take()).unwrap();
        let kinds: Vec<Value> = lines.iter().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(kinds.len(), 6);
        assert_eq!(kinds[0]["step"], "one");
        assert_eq!(kinds[0]["phase"], "start");
        assert_eq!(kinds[0]["acs"], json!(["AC-B", "AC-A"]));
        assert_eq!(kinds[1]["phase"], "end");
        assert_eq!(kinds[4]["step"], "bad");
        assert_eq!(kinds[5]["kind"], "cli");
        // Outside a journey, recording is a no-op.
        record("cli", json!({}));
        assert!(TIMELINE.with(|t| t.borrow().is_none()));
    }
}
