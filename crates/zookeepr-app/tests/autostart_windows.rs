//! Daemons never register for autostart (AC-WSL-55 Windows half; D42, D12): after a daemon's autostart, a terminal
//! and `core stop`, no `HKCU\…\Run` value and no Task Scheduler task references `zookeepr.exe` or this instance; the
//! only login entry is the app's `zookeepr-app.exe --background`, and only while `app.start_at_login` is on. The
//! instance is isolated (`ZOOKEEPR_HOME`), so the app's entry is the `<h>/autostart/` stand-in (AC-PKG-19); the
//! real Run key and task list are only read.
//!
//! It drives `target/e2e/bin/` (`just e2e-build`), so it runs only with the `int-tests` feature (`just test-int`).
#![cfg(all(windows, feature = "int-tests"))]

use std::process::Command;

use zookeepr_app::ui::window::LoginStore;
use zookeepr_app::vm::autostart::{self, BACKGROUND_FLAG, Facts, Location, Os, RUN_KEY};
use zookeepr_testkit::Instance;
use zookeepr_testkit::instance::pwsh;

/// The output of `program args`, lower-cased. A query that failed showed nothing, so it fails the test.
fn query(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().expect(program);
    assert!(
        out.status.success(),
        "{program} {args:?}: {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_lowercase()
}

/// The `HKCU` Run key's values, lower-cased; empty while the account has no such key. `reg` exits 1 for a missing
/// key as for any other failure, so the key above it, which every account has, is queried: that proves the query
/// works, and it lists `Run` when there is one.
fn run_key() -> String {
    let (parent, name) = RUN_KEY.rsplit_once('\\').expect("a key below another");
    let run = format!(r"\{parent}\{name}").to_lowercase();
    let registered = query("reg", &["query", &format!(r"HKCU\{parent}")])
        .lines()
        .any(|line| line.trim_end().ends_with(&run));
    if !registered {
        return String::new();
    }
    query("reg", &["query", &format!(r"HKCU\{RUN_KEY}")])
}

#[test]
fn only_app_run_entry() {
    let inst = Instance::builder().build();
    inst.project();
    let pwsh = pwsh();
    let created = inst
        .cli()
        .args([
            "terminal",
            "new",
            "--",
            pwsh.to_str().expect("UTF-8"),
            "-NoProfile",
            "-Command",
            "exit 0",
        ])
        .run();
    created.assert_ok();
    inst.cli().args(["core", "stop"]).run().assert_ok();

    let root = inst.root().to_string_lossy().to_lowercase();
    let run = run_key();
    let tasks = query("schtasks", &["/query", "/fo", "csv", "/v"]);
    for (what, text) in [("HKCU Run", &run), ("Task Scheduler", &tasks)] {
        assert!(
            !text.contains(r"\zookeepr.exe"),
            "{what} references zookeepr.exe: {text}"
        );
        assert!(!text.contains(&root), "{what} references this instance: {text}");
    }

    let at = autostart::location(
        Os::Windows,
        &Facts {
            zookeepr_home: Some(inst.root()),
            ..Facts::default()
        },
    )
    .expect("location");
    let Location::File(file) = &at else {
        panic!("an isolated registration is a file, got {at:?}")
    };
    let app = inst.path("install").join("zookeepr-app.exe");
    let app = app.to_str().expect("UTF-8");
    assert!(!file.exists(), "nothing registered before the app asks");
    autostart::reconcile(&mut LoginStore, Os::Windows, &at, true, app).expect("on");
    let entry = std::fs::read_to_string(file).expect("the Run value stand-in");
    assert!(
        entry.contains(app) && entry.contains(BACKGROUND_FLAG),
        "the app's login entry: {entry}"
    );
    assert!(!entry.to_lowercase().contains(r"\zookeepr.exe"), "{entry}");
    autostart::reconcile(&mut LoginStore, Os::Windows, &at, false, app).expect("off");
    assert!(!file.exists(), "off removes the entry");
}
