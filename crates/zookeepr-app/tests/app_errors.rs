//! The app's own kept errors (AC-ERR-01, 02, 05) through the real log, file and process ends: each child is one run of
//! an app that starts its log as `main` does.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr_app::errors::{self, Files};
use zookeepr_app::ui::window::StdUiFs;
use zookeepr_app::{applog, run_sys};
use zookeepr_proto::errors::ErrorsFile;

const PLANTED: [&str; 3] = ["acme-secret", "tok_9aF3kQ81LmZx77Pw20", "mira@example.com"];

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zk-app-errors-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp root");
        Self(dir)
    }

    fn files(&self) -> Files {
        Files::new(&self.0, || Box::new(StdUiFs))
    }

    fn read(&self) -> ErrorsFile {
        self.files().read()
    }

    /// One run of the app in this state dir, ending as `end` says, in login `session`.
    fn run(&self, end: &str, session: &str) {
        let status = self.command(end, session).status().expect("child");
        assert_eq!(status.code(), Some(if end == "close" { 0 } else { 9 }));
    }
}

impl TempRoot {
    /// [`TempRoot::run`], not started yet.
    fn command(&self, end: &str, session: &str) -> Command {
        let mut run = Command::new(std::env::current_exe().expect("exe"));
        run.args(["--exact", "one_run", "--nocapture", "--test-threads=1"])
            .env("ZK_ERRORS_STATE", &self.0)
            .env("ZK_ERRORS_END", end)
            .env("ZK_ERRORS_SESSION", session)
            .env_remove("ZOOKEEPR_LOG");
        run
    }
}

impl TempRoot {
    /// The last run was one of a program of the same version that was built a second before this one.
    fn built_before(&self) {
        let path = self.0.join("app-errors.json");
        let build = self.read().run.expect("the run that vanished").build;
        let (version, built) = build.split_once(' ').expect("a version and when it was built");
        let older = format!("{version} {}", built.parse::<u64>().expect("seconds") - 1);
        let text = std::fs::read_to_string(&path).expect("app-errors.json");
        std::fs::write(&path, text.replace(&build, &older)).expect("written");
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Child half: runs only when re-executed by [`TempRoot::run`].
#[test]
fn one_run() {
    let Some(state) = std::env::var_os("ZK_ERRORS_STATE") else {
        // not-a-skip: this is the re-executed child's half
        return;
    };
    let state = Path::new(&state);
    let before = Files::new(state, || Box::new(StdUiFs)).read().run;
    let keep = errors::start(state, Path::new("/config"), || Box::new(StdUiFs));
    applog::init(state, Some(keep)).expect("app.log");
    errors::begin_run(std::env::var("ZK_ERRORS_SESSION").expect("a session"));
    let files = Files::new(state, || Box::new(StdUiFs));
    zookeepr_testkit::wait_for("the run to be noted", zookeepr_testkit::PATIENCE, || {
        files.read().run.filter(|run| before.as_ref() != Some(run))
    });
    let end = std::env::var("ZK_ERRORS_END").expect("an end");
    if end == "panic" {
        let _ = std::panic::catch_unwind(|| panic!("no `{}` here", PLANTED[0]));
        std::process::exit(9);
    }
    if end == "vanish" {
        std::process::exit(9);
    }
    for _ in 0..3 {
        tracing::error!(
            err = format!("/srv/{}/x: denied for {} with {}", PLANTED[0], PLANTED[2], PLANTED[1]),
            detail = PLANTED[0],
            "an injected error"
        );
    }
    tracing::warn!("only a warning");
    errors::end_run();
}

/// AC-ERR-01, AC-ERR-02, AC-ERR-04: an error is in the log and, counted, in the file, which holds nothing planted.
#[test]
fn an_error_is_logged_and_kept_once() {
    let home = TempRoot::new();
    home.run("close", "s");
    let log = std::fs::read_to_string(home.0.join("app.log")).expect("app.log");
    assert_eq!(log.matches("an injected error").count(), 3, "{log}");
    home.run("close", "s");
    let kept = home.read();
    let [error] = &kept.errors[..] else {
        panic!("one error: {kept:?}");
    };
    assert_eq!(
        error.message,
        "an injected error: <path>: denied for <address> with <token>"
    );
    assert_eq!((error.count, error.shown, error.crash), (6, false, false));
    assert!(
        error.place.starts_with("crates/zookeepr-app/tests/app_errors.rs:"),
        "{}",
        error.place
    );
    assert_eq!(error.build, env!("CARGO_PKG_VERSION"));
    assert_eq!(kept.run, None, "both runs closed");
    for name in ["app-errors.json", "app-errors.json.bak"] {
        let text = std::fs::read_to_string(home.0.join(name)).expect(name);
        assert!(PLANTED.iter().all(|word| !text.contains(word)), "{name}: {text}");
    }
    home.files().clear().expect("cleared");
    assert_eq!(home.read().errors, []);
    assert!(!home.0.join("app-errors.json.bak").exists());
}

/// AC-ERR-08: what fails while systemd stops the computer or the login is in the log only.
#[cfg(target_os = "linux")]
#[test]
fn what_fails_at_a_shutdown_is_no_error() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempRoot::new();
    let bin = home.0.join("bin");
    std::fs::create_dir(&bin).expect("bin");
    let systemctl = bin.join("systemctl");
    std::fs::write(
        &systemctl,
        "#!/bin/sh\n[ \"$*\" = is-system-running ] && echo stopping\n",
    )
    .expect("systemctl");
    std::fs::set_permissions(&systemctl, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let status = home
        .command("close", "s")
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").expect("PATH")),
        )
        .status();
    assert!(status.expect("child").success());
    let log = std::fs::read_to_string(home.0.join("app.log")).expect("app.log");
    assert_eq!(log.matches("an injected error").count(), 3, "{log}");
    assert_eq!(home.read().errors, []);
}

/// AC-ERR-05: a run that vanished is told at the next start, once, but not when its login is over; a panic says itself
/// what happened.
#[test]
fn a_crash_of_the_last_run_is_told_once() {
    let home = TempRoot::new();
    let crashes = |home: &TempRoot| -> Vec<(String, u64)> {
        let errors = home.read().errors.into_iter().filter(|e| e.crash);
        errors.map(|e| (e.message, e.count)).collect()
    };
    home.run("vanish", "s");
    assert_eq!(crashes(&home), [], "nobody knows yet");
    home.run("close", "s");
    let ended = "zookeepr-app did not close normally the last time: it crashed or was ended".to_owned();
    assert_eq!(crashes(&home), [(ended.clone(), 1)]);
    home.run("close", "s");
    assert_eq!(crashes(&home), [(ended.clone(), 1)], "once");
    home.run("vanish", "before the logout");
    home.run("close", "after it");
    assert_eq!(crashes(&home), [(ended.clone(), 1)], "a logout is no crash");
    home.run("vanish", "s");
    home.built_before();
    home.run("close", "s");
    assert_eq!(crashes(&home), [(ended, 1)], "nor is a newer build of this version");
    home.run("panic", "s");
    home.run("close", "s");
    let found = crashes(&home);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[1].0.ends_with("panicked: no … here"), "{found:?}");
}

#[test]
fn the_session_has_a_name_that_stays() {
    let session = run_sys::session();
    assert!(!session.trim().is_empty());
    assert_eq!(run_sys::session(), session);
}
