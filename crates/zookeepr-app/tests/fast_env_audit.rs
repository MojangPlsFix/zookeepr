//! M1.U17 audit (D37): no UI path runs `wsl.exe` or touches a UNC path, so a stopped distro is never booted by the
//! app's views or view models. Static half of the audit: the sources under `src/ui/` and `src/vm/` (code lines,
//! outside test modules) contain no spawn of a process, no `wsl.exe` and no `\\wsl$` / `\\wsl.localhost` path,
//! and they never import the `wsl` module. The only code that does any of this is `src/wsl.rs` (discovery, which
//! lists but never boots, AC-WSL-20/25) and `src/conn/` (the connection manager that starts a distro after the
//! palette confirmation, [`zookeepr_app::vm::env_chooser::allows`]). The model half is
//! `vm::env_chooser::tests::stopped_distro_is_touched_only_by_cache_and_confirmed_start`.
//! AC-STATE-06, AC-WSL-21 (audit part).
//!
//! The same scan keeps the tests off the desktop of whoever runs them: a program is started, and the desktop asked for
//! something, only where a test can put a stand-in.

use std::path::{Path, PathBuf};

/// Rust sources under `dir`, recursively, in a stable order.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|e| e.unwrap_or_else(|e| panic!("dir entry: {e}")).path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// What the code of `source` mentions that a UI path must not: comments, string-free test modules and the
/// `#[cfg(test)]` tail are not code that ships.
const FORBIDDEN: [&str; 9] = [
    "wsl.exe",
    "wsl$",
    "wsl.localhost",
    "Command::new",
    "process::Command",
    "crate::wsl",
    "zookeepr_app::wsl",
    "CreateProcess",
    "ShellExecute",
];

/// The files that start a program, and why no test starts the user's through them.
const STARTS_PROGRAMS: [&str; 12] = [
    "apart.rs",           // this program again, which draws a file and ends
    "conn/launch.rs",     // the bridge a test names itself
    "dozen.rs",           // this program again
    "motion_sys.rs",      // reads a setting; not with `ui-test`
    "open_path.rs",       // given to the app by `ui/window.rs` ([`DESKTOP`])
    "run_sys.rs",         // asks systemd whether it stops
    "sound_sys/linux.rs", // given to the app by `ui/window.rs` ([`DESKTOP`])
    "ssh_deploy.rs",      // the `ssh` a test names itself
    "update_sys.rs",      // the installer of an installed app, which a test's is not
    "windows_setup.rs",   // given to the app by `ui/window.rs` ([`DESKTOP`])
    "wsl_deploy.rs",      // the `wsl.exe` a test names itself
    "wsl_sys.rs",         // asks for the distros' state
];

/// The real file manager, tray, notifications, sounds and setup of this PC as a server: only `ui/window.rs` hands them to the app.
const DESKTOP: [&str; 6] = [
    "open_path::desktop",
    "tray_sys::start(",
    "Toasts::platform(",
    "sound_sys::player(",
    "Taskbar::platform(",
    "windows_setup::here",
];

/// `(line number, line)` of every mention of `forbidden` in the shipped code of `source`.
fn violations(source: &str, forbidden: &[&str]) -> Vec<(usize, String)> {
    // A Windows checkout may have CRLF line ends; the test-tail marker must match either way.
    let shipped = [source.find("#[cfg(test)]\nmod "), source.find("#[cfg(test)]\r\nmod ")]
        .into_iter()
        .flatten()
        .min()
        .map_or(source, |end| &source[..end]);
    shipped
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let code = line.trim_start();
            !code.starts_with("//") && forbidden.iter().any(|f| code.contains(f))
        })
        .map(|(n, line)| (n + 1, line.trim().to_string()))
        .collect()
}

fn scan(dir: &str, forbidden: &[&str], except: &[&str]) -> (usize, Vec<String>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    for file in except {
        assert!(root.join(file).is_file(), "{file} is gone: take it off the list");
    }
    let offenders = files
        .iter()
        .filter(|path| !except.iter().any(|file| **path == root.join(file)))
        // `tests.rs` modules are test code.
        .filter(|path| path.file_name().is_none_or(|n| n != "tests.rs"))
        .flat_map(|path| {
            let source = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            violations(&source, forbidden)
                .into_iter()
                .map(move |(line, text)| format!("{}:{line}: {text}", path.display()))
        })
        .collect();
    (files.len(), offenders)
}

#[test]
fn ui_and_vm_sources_never_spawn_wsl_or_name_a_unc_path() {
    for dir in ["src/ui", "src/vm"] {
        let (files, offenders) = scan(dir, &FORBIDDEN, &[]);
        assert!(files > 0, "{dir} has no sources");
        assert!(
            offenders.is_empty(),
            "{dir}: a UI path could run wsl.exe or touch a UNC path (D37):\n{}",
            offenders.join("\n")
        );
    }
}

#[test]
fn a_test_can_stand_in_for_whatever_reaches_the_desktop() {
    let starts = ["Command::new", "CreateProcess", "ShellExecute"];
    for (dir, forbidden, except) in [
        ("src", &starts[..], &STARTS_PROGRAMS[..]),
        ("src/ui", &DESKTOP[..], &["window.rs"]),
    ] {
        let (_, offenders) = scan(dir, forbidden, except);
        assert!(
            offenders.is_empty(),
            "a UI test would do this on the desktop of whoever runs it. Give it to the app as `ui/file_manager.rs` is \
             given, and let the tests record it:\n{}",
            offenders.join("\n")
        );
    }
}

#[test]
fn the_scanner_sees_what_it_forbids() {
    let source = "\
//! wsl.exe is mentioned in a comment only.
fn ok() {}
fn boot() {
    let _ = std::process::Command::new(\"wsl.exe\");
    let _ = \"\\\\\\\\wsl$\\\\Arch\";
    let _ = \"//wsl.localhost/Arch\";
    use crate::wsl::Distro;
}
#[cfg(test)]
mod tests { fn t() { let _ = \"wsl.exe\"; } }
";
    let found: Vec<usize> = violations(source, &FORBIDDEN).into_iter().map(|(n, _)| n).collect();
    assert_eq!(found, [4, 5, 6, 7]);
    assert!(violations("fn f() { /* nothing */ }\n", &FORBIDDEN).is_empty());
    assert!(
        violations(
            "fn f() {}\r\n#[cfg(test)]\r\nmod tests { fn t() { let _ = \"wsl.exe\"; } }\r\n",
            &FORBIDDEN
        )
        .is_empty()
    );
}
