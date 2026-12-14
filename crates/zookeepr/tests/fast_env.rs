#[cfg(unix)]
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(unix)]
use std::time::{Duration, Instant};

use zookeepr::env::probe::{self, MARKER};
#[cfg(unix)]
use zookeepr::env::sys;
use zookeepr::env::{GitFacts, Probe};

#[test]
fn marker_output_ignores_motd_junk() {
    let out = format!("Welcome!\nmotd $PATH\n{MARKER}/usr/bin:/bin{MARKER}\ntrailing\n");
    assert_eq!(probe::parse_marker_output(&out).as_deref(), Some("/usr/bin:/bin"));
    assert_eq!(probe::parse_marker_output("no marker"), None);
    assert_eq!(probe::parse_marker_output(&format!("{MARKER}/a")), None);
    assert_eq!(probe::parse_marker_output(&format!("{MARKER}{MARKER}")), None);
}

#[test]
fn path_script_contains_marker() {
    assert!(probe::path_script().contains(MARKER));
}

#[test]
fn wsl_conf_variants() {
    let p = probe::parse_wsl_conf_root;
    assert_eq!(p(""), "/mnt/");
    assert_eq!(p("[automount]\nenabled=true\n"), "/mnt/");
    assert_eq!(p("[automount]\nroot = /c/\n"), "/c/");
    assert_eq!(p("[automount]\nroot=/win\n"), "/win/");
    assert_eq!(p("[Automount]\nRoot = \"/x/\"\n"), "/x/");
    assert_eq!(p("[interop]\nroot=/no/\n[automount]\n# root=/c/\n"), "/mnt/");
    assert_eq!(p("[automount]\n; c\nroot=/m/ # note\n[boot]\nroot=/b/\n"), "/m/");
    assert_eq!(p("[automount]\nroot=\n"), "/mnt/");
}

#[test]
fn passwd_and_git_version() {
    let pw = "root:x:0:0:r:/root:/bin/bash\nme:x:1000:1000::/home/me:/usr/bin/zsh\nn:x:5:5::/:\n";
    assert_eq!(probe::parse_passwd_shell(pw, 1000).as_deref(), Some("/usr/bin/zsh"));
    assert_eq!(probe::parse_passwd_shell(pw, 0).as_deref(), Some("/bin/bash"));
    assert_eq!(probe::parse_passwd_shell(pw, 5), None);
    assert_eq!(probe::parse_passwd_shell(pw, 7), None);
    assert_eq!(
        probe::parse_git_version("git version 2.43.0\n").as_deref(),
        Some("2.43.0")
    );
    assert_eq!(probe::parse_git_version("hello"), None);
    assert_eq!(probe::parse_git_version("git version \n"), None);
}

#[cfg(unix)]
#[test]
fn run_bounded_times_out_and_returns_output() {
    let mut slow = Command::new("sh");
    slow.args(["-c", "sleep 5; echo late"]);
    let t = Instant::now();
    assert_eq!(sys::run_bounded(slow, Duration::from_millis(100)), None);
    assert!(t.elapsed() < Duration::from_secs(3));

    let mut fast = Command::new("sh");
    fast.args(["-c", "echo hi"]);
    assert_eq!(sys::run_bounded(fast, Duration::from_secs(5)).as_deref(), Some("hi\n"));
}

#[cfg(unix)]
#[test]
fn login_path_parses_through_noisy_shell() {
    let dir = std::env::temp_dir().join(format!("zk-env-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sh = dir.join("fakesh");
    std::fs::write(&sh, "#!/bin/sh\necho motd\nshift; shift\neval \"$1\"\necho bye\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let got = sys::login_path(&sh, Duration::from_secs(5));
    assert!(got.is_some_and(|p| !p.is_empty()));
    let hang = dir.join("hangsh");
    std::fs::write(&hang, "#!/bin/sh\nsleep 5\n").unwrap();
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(sys::login_path(&hang, Duration::from_millis(100)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn git_facts_are_lazy_and_computed_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let probe = Probe::from_parts(
        None,
        None,
        Some("/lp".into()),
        "/mnt/".into(),
        Box::new(move |lp| {
            assert_eq!(lp, Some("/lp"));
            c.fetch_add(1, Ordering::SeqCst);
            Some(GitFacts {
                path: "/usr/bin/git".into(),
                version: "2.0".into(),
            })
        }),
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(probe.git().map(|g| g.version.as_str()), Some("2.0"));
    assert_eq!(probe.git().map(|g| g.version.as_str()), Some("2.0"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn missing_git_is_cached_too() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let probe = Probe::from_parts(
        None,
        None,
        None,
        "/mnt/".into(),
        Box::new(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            None
        }),
    );
    assert!(probe.git().is_none());
    assert!(probe.git().is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn probe_debug_shows_facts() {
    let p = Probe::from_parts(
        Some("/h".into()),
        None,
        Some("/lp".into()),
        "/mnt/".into(),
        Box::new(|_| None),
    );
    let d = format!("{p:?}");
    assert!(d.contains("/h") && d.contains("/lp") && d.contains("/mnt/"));
}
